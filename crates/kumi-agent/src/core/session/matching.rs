//! Match rounds, accumulated usage, learned lessons and final knob search.
use super::*;
use crate::core::{
    evolve::{Evolution, NewSlot, TrialHow, EVOLVE},
    goal_mode::command_word,
    loop_run::{loop_setup_for, wants_loop, LoopRun, LOOP_BUDGET, LOOP_HINT},
    match_run::{starts_match, MatchBudget, MatchDecision, MatchRun, MatchState, MatchStop, KEEP_GOING, MATCH_BUDGET},
    playbook::{lesson_from, lesson_line, playbook_brief, PlaybookStore},
    search_memory::{trials_heard, SlotSearch},
    taste_log::kept_request,
    techniques::waiting_note,
};
use crate::kernel::agent::no_room;
use kumi_common::js::number::{round, to_string};
use kumi_listening::heard_settings::{SearchKind, SettingsHeard, SettingsMemory};
use std::collections::HashMap;

pub(super) struct LastLesson {
    pub id: String,
    pub judged: bool,
}
pub(super) fn add_usage(to: &mut Usage, from: Option<&Usage>) {
    if let Some(from) = from {
        to.input_tokens += from.input_tokens;
        to.output_tokens += from.output_tokens;
        to.cache_read_tokens += from.cache_read_tokens;
        to.cache_write_tokens += from.cache_write_tokens;
    }
}
impl Operation {
    /// Lets the operation run `ms` from now, never less than it was let already (a loop inside a goal keeps the goal's).
    pub(super) fn extend(&self, ms: u64) {
        let until = Instant::now() + Duration::from_millis(ms);
        if self.limit.get().is_some_and(|limit| limit >= until) {
            return;
        }
        self.limit.set(Some(until));
        self.changed.notify_one();
    }
}
/// An explicit /loop's run on the session, taken off again if the turn ends before the loop does (Live unreachable,
/// the turn superseded, the model's call failing): left there, it would take later rounds and look like a loop running.
struct LoopHold {
    session: Session,
    run: Rc<RefCell<LoopRun>>,
}
impl Drop for LoopHold {
    fn drop(&mut self) {
        if let Ok(mut s) = self.session.0.state.try_borrow_mut() {
            if s.looping.as_ref().is_some_and(|run| Rc::ptr_eq(run, &self.run)) {
                s.looping = None;
            }
        }
    }
}

impl Session {
    pub(super) fn playbook_serial<T: 'static>(
        &self,
        work: impl FnOnce(Rc<dyn PlaybookStore>) -> LocalBoxFuture<'static, Result<T, RuntimeError>> + 'static,
    ) -> LocalBoxFuture<'static, Option<T>> {
        let Some(store) = self.0.options.playbook.clone() else {
            return async { None }.boxed_local();
        };
        let previous = self.0.playbook_queue.borrow().clone();
        let (tx, rx) = oneshot::channel();
        *self.0.playbook_queue.borrow_mut() = async { rx.await.unwrap_or(Ok(())) }.boxed_local().shared();
        async move {
            let _ = previous.await;
            let result = work(store).await.ok();
            let _ = tx.send(Ok(()));
            result
        }
        .boxed_local()
    }
    fn learn_from(&self, run: &MatchRun, carried: bool) {
        let Some(mut lesson) = lesson_from(run, now() as f64) else {
            return;
        };
        // A forget may finish while a continuation is running. It must not
        // turn that continuation into a newly learned copy under a fresh ID.
        if carried {
            let mut state = self.0.state.borrow_mut();
            let Some(previous) = &state.last_lesson else {
                state.last_run = None;
                return;
            };
            lesson.id.clone_from(&previous.id);
        }
        self.0.state.borrow_mut().last_lesson = Some(LastLesson { id: lesson.id.clone(), judged: false });
        let this = self.clone();
        let work = self.playbook_serial(move |store| {
            async move {
                if carried {
                    // A different window may have forgotten it since this match started.
                    if !store.update_if_present(&lesson).await? {
                        let mut state = this.0.state.borrow_mut();
                        if state.last_lesson.as_ref().is_some_and(|l| l.id == lesson.id) {
                            state.last_lesson = None;
                            state.last_run = None;
                        }
                        return Ok(());
                    }
                } else {
                    store.put(&lesson).await?;
                }
                this.emit(SessionEvent::Lesson {
                    action: if carried { LessonAction::Updated } else { LessonAction::Learned },
                    id: lesson.id.clone(),
                    line: lesson_line(&lesson),
                });
                Ok(())
            }
            .boxed_local()
        });
        tokio::task::spawn_local(work);
    }
    fn judge_lesson(&self, input: &str) {
        let id = {
            let mut s = self.0.state.borrow_mut();
            let Some(l) = s.last_lesson.as_mut().filter(|l| !l.judged) else {
                return;
            };
            l.judged = true;
            l.id.clone()
        };
        let Some(reaction) = crate::core::playbook::lesson_reaction(input) else { return };
        let work = self.playbook_serial(move |store| async move { store.react(&id, reaction).await }.boxed_local());
        tokio::task::spawn_local(work);
    }
    // Reconfirm the open document after a long analysis without advancing the
    // session or moving this answer into another conversation.
    async fn same_study_target(&self, op: &Operation, held: &Held, project: &str) -> bool {
        let Some(integration) = self.0.state.borrow().integration.clone() else { return false };
        let hints = ObserveHints { read_only: true, ..Default::default() };
        let Ok(snapshot) = integration.observe(op.signal.clone(), Some(hints)).await else { return false };
        self.current(op) && held.key == snapshot.key && self.study_project(&snapshot) == Some(project)
    }
    pub(super) async fn ask(
        &self,
        op: &Rc<Operation>,
        text: &str,
        observation: &str,
        said: Option<Rc<RefCell<String>>>,
        pictures: Vec<Picture>,
        note: &str,
    ) -> Result<TurnResult, RuntimeError> {
        let held = self.0.state.borrow().kernel.clone().ok_or_else(|| RuntimeError::plain("Operation cancelled"))?;
        let current = self.clone();
        let progress = op.clone();
        // Hold only this step's words. At a tool call they're progress, so show them then.
        // At the end they're the report, so save and verify it before showing it.
        let report = (op.request == Request::Study && held.study_project.is_some()).then(|| Rc::new(RefCell::new(String::new())));
        let pending = report.clone();
        let corrections = Rc::new(RefCell::new(Vec::new()));
        let delivered = corrections.clone();
        let emit = Rc::new(move |event: KernelEvent| {
            if current.current(&progress) {
                if let (Some(said), KernelEvent::Text { text }) = (&said, &event) {
                    said.borrow_mut().push_str(text);
                }
                progress.progress(Some(&event));
                if let KernelEvent::Steer { text } = &event {
                    delivered.borrow_mut().push(text.clone());
                }
                if let Some(pending) = &pending {
                    match &event {
                        KernelEvent::Text { text } => {
                            pending.borrow_mut().push_str(text);
                            return Ok(());
                        }
                        KernelEvent::ToolInput { .. } | KernelEvent::ToolStart { .. } | KernelEvent::Steer { .. } => {
                            let text = pending.take();
                            if !text.is_empty() {
                                current.emit(KernelEvent::Text { text }.into());
                            }
                        }
                        _ => {}
                    }
                }
                current.emit(event.into());
            }
            Ok(())
        });
        // Kumi's own note goes after the observation: it isn't the producer's words, and it goes when the observation does.
        // Reports of background jobs that ended since the last turn go with it.
        let (reports, shown, taken) = self.take_job_reports();
        let mut pictures = pictures;
        pictures.extend(shown);
        let input = format!("{text}{OBSERVATION_MARKER}\n{observation}\n</current_observation_untrusted>{note}{reports}");
        let source = self.decision_source(op).await;
        self.assert_current(op)?;
        let result = if let Some(source) = source {
            held.value.run_with_decisions(&input, pictures, op.signal.clone(), emit, source).await
        } else if pictures.is_empty() {
            held.value.run(&input, op.signal.clone(), emit).await
        } else {
            held.value.run_with(&input, pictures, op.signal.clone(), emit).await
        };
        let complete = matches!(&result, Ok(turn) if turn.stop_reason == StopReason::Completed)
            && !held.value.last_answer_truncated()
            && !op.signal.is_cancelled();
        let corrections = corrections.take();
        if let Some(log) = &self.0.options.log {
            let messages = held.value.last_turn();
            log.messages(&messages);
            if self.0.options.studies.is_some() {
                log.answer_end(messages.len(), corrections.len(), complete);
            }
        }
        if let Some(report) = report.filter(|_| self.current(op)) {
            let text = report.take();
            if let (Some(store), Some(project), Some(permission), Some(original)) =
                (&self.0.options.studies, held.study_project.as_deref(), &op.study, &op.input)
            {
                if permission.withdrawn() {
                    self.notice("Kumi didn't save a study because you asked it not to.");
                } else if complete && !self.same_study_target(op, &held, project).await {
                    self.notice("Kumi couldn't confirm the same project was still open. No study was saved.");
                } else if complete {
                    // Keep the original request and delivered corrections, never the augmented model prompt.
                    let words = study::requests(std::iter::once(original.as_str()).chain(corrections.iter().map(String::as_str)));
                    let grant = Some((permission.clone(), op.signal.clone()));
                    if let Err(why) = self.keep_study(store, project, &words, &text, false, grant).await {
                        self.notice(format!("Project study · {why}"));
                    }
                } else {
                    self.notice("Kumi didn't save a study because the answer didn't finish.");
                }
            }
            if !text.is_empty() {
                self.emit(KernelEvent::Text { text }.into());
            }
        }
        // A turn that didn't settle may not have kept them: the next one hears them again.
        if !matches!(&result, Ok(turn) if turn.stop_reason != StopReason::Cancelled) {
            self.return_job_reports(&taken);
        }
        result
    }
    pub(super) async fn submit_turn(
        &self,
        op: Rc<Operation>,
        text: String,
        pinned: Option<PinnedNode>,
        pictures: Vec<Picture>,
        references: Vec<Reference>,
    ) -> Result<Option<TurnResult>, RuntimeError> {
        // A /loop that matches a sound to a reference is the knob search: candidates built once, then knob settings
        // tried by the hundred, the model coming back for structural leaps. /loop on its own picks a paused one up.
        let inspecting = op.request.read_only();
        if inspecting {
            let save = if op.request == Request::Study { "Study requested." } else { "No study will be saved." };
            self.notice(format!("Read-only request. Kumi won’t change the project, play it or capture audio. {save}"));
        }
        let searching = self.0.state.borrow().integration.as_ref().is_some_and(|i| i.has_goal());
        if let Some(request) =
            text.strip_prefix("/loop").filter(|rest| !inspecting && (rest.is_empty() || rest.starts_with(char::is_whitespace))).map(trim)
        {
            // A DAW Kumi only reads has no loop, bare or with words: its rounds change the DAW between judgings.
            if self.reads_only() {
                let app = self.0.options.profile.words.app;
                self.notice(&format!("Kumi can't change {app} yet, so a loop of changes can't run there."));
                return Ok(None);
            }
            let word = command_word(request);
            if request.is_empty() || matches!(word.as_str(), "resume" | "carry on" | "continue") {
                if searching && self.goal_paused_here().await {
                    return self.run_goal(op, None).await;
                }
                self.notice("Nothing to pick up here. Say what to reach: /loop and the goal, such as /loop master this to -9 LUFS with the vocal cutting through.");
                return Ok(None);
            }
            // Its control words are never a request: nothing is running now (Esc or /loop stop stops a running loop).
            if matches!(word.as_str(), "stop" | "end" | "cancel" | "pause") {
                if word != "pause" && searching && self.stop_goal_inner().await? {
                    return Ok(None);
                }
                self.notice(if word == "pause" { "There's no loop running to pause." } else { "There's no loop to stop." });
                return Ok(None);
            }
            // A request the judge measures (mastering, the mix) runs in judged rounds, even with a reference in it.
            if searching && starts_match(request) && !wants_loop(request) {
                return self.run_goal(op, Some(request.to_owned())).await;
            }
        }
        // The loop: an explicit /loop, or a request that calls for it (the model judging a change starts one too). An
        // explicit one is there from the start, so /loop stop finds it even while Live is still being read.
        let explicit = text
            .strip_prefix("/loop")
            .filter(|rest| !inspecting && (rest.is_empty() || rest.starts_with(char::is_whitespace)))
            .map(|rest| trim(rest).to_owned());
        let judged_loop = explicit.as_deref().is_some_and(wants_loop);
        let matched = self.0.options.matching && starts_match(&text) && !judged_loop;
        let looping =
            explicit.as_ref().filter(|_| !matched).map(|request| Rc::new(RefCell::new(LoopRun::new(request.clone(), LOOP_BUDGET))));
        {
            let mut s = self.0.state.borrow_mut();
            s.turn_steers = s.steers;
            if let Some(run) = &looping {
                run.borrow_mut().steers = s.steers;
                s.looping = Some(run.clone());
            }
        }
        let _hold = looping.as_ref().map(|run| LoopHold { session: self.clone(), run: run.clone() });
        // What the message names with `@`: the project's things are checked as the look reads the project, the
        // library's are read here.
        let (mut in_project, mut in_library) = (vec![], vec![]);
        for reference in references {
            match reference {
                Reference::Daw { node } => in_project.push(node),
                reference => in_library.push(reference),
            }
        }
        let mut snapshot = self.observe_naming(&op, pinned, in_project, false).await?;
        if !in_library.is_empty() {
            let named = self.library_references(&in_library).await;
            snapshot.context = with_references(&snapshot.context, named);
        }
        // The report and reader share the same observations until this turn ends.
        let _study_pass = self.study_pass(&op, &snapshot).await;
        self.assert_current(&op)?;
        let study_project = self.study_project(&snapshot);
        let keep_report = op.request == Request::Study && study_project.is_some();
        if let (Some(studies), Some(project)) = (&self.0.options.studies, study_project) {
            match studies.brief(project, &text, snapshot.saved_at).await {
                Ok(brief) => snapshot.context.push_str(&brief),
                Err(why) => self.notice(format!("Kumi couldn't read the last study. {why}")),
            }
        } else if op.request == Request::Study {
            self.notice("Kumi can only keep a study for a saved, open project. This answer won't be saved as a study.");
        }
        self.assert_current(&op)?;
        let note = match &self.0.learned {
            Some(l) => {
                // An explicit /loop is work toward a goal: nobody is asked to keep a technique from it.
                l.drafts.turn_started(&text, op.foreground.get() && explicit.is_none());
                l.drafts.waiting().map(|name| waiting_note(&name)).unwrap_or_default()
            }
            None => String::new(),
        };
        let budget = self.0.options.match_budget.unwrap_or(MATCH_BUDGET);
        let carried =
            self.0.options.matching && !starts_match(&text) && KEEP_GOING.is_match(&text) && self.0.state.borrow().last_run.is_some();
        if !carried {
            self.judge_lesson(if op.foreground.get() { &text } else { "" });
        }
        // A DAW Kumi only reads gets no judged rounds: they change the DAW between judgings.
        let reads_only = self.reads_only() || inspecting;
        let run = if !self.0.options.matching || reads_only {
            None
        } else if matched {
            Some(Rc::new(RefCell::new(MatchRun::new(&text, budget).in_daw(self.0.options.profile))))
        } else if carried {
            let previous = self.0.state.borrow().last_run.clone().unwrap();
            {
                let run = MatchRun::carry_on(&previous.borrow(), budget, Rc::new(now));
                Some(Rc::new(RefCell::new(run)))
            }
        } else {
            None
        };
        let looping = looping.filter(|_| run.is_none());
        // A request the judge can measure gets a hint to work in judged rounds; the model decides, and its own judge
        // call starts the loop.
        let note =
            if run.is_none() && explicit.is_none() && !reads_only && wants_loop(&text) { format!("{note}{LOOP_HINT}") } else { note };
        // A conversation carried on in another Set says so once, with the first request there.
        let moved = self.0.state.borrow_mut().next_note.take().unwrap_or_default();
        // The session's palette, each turn: what's in it, and how far Kumi may look past it.
        let palette = match self.0.palettes.clone() {
            Some(palettes) => palettes.brief().await,
            None => String::new(),
        };
        self.assert_current(&op)?;
        let report = if op.request == Request::Study {
            let storage = if keep_report {
                "Kumi will save your complete final written report in project memory and tell the producer whether it succeeded. Do not claim it is already saved or split it into short notes."
            } else {
                "No persistent project study can be saved right now. Do not claim one was kept."
            };
            format!("\n[Kumi] Study the open project in the scope requested. Inspect read_study with source=open or saved when indicated in the observation. Give a self-contained report with a short overview first, then detailed sections with evidence. Trace routing independently of groups, including muted sources, sidechains and external paths. Inspect nested devices, exposed plug-in settings, control events and automation, including clips without notes. Distinguish saved state, current readings, producer intent and inference. Name what is unverified. {storage}")
        } else if op.request == Request::ReadOnly {
            "\n[Kumi] This is a read-only request. No new study will be saved. If asked to keep the report, explain that /study keep saves the conversation and /study starts a new saved report.".into()
        } else {
            String::new()
        };
        let note = format!("{note}{moved}{palette}{report}");
        {
            let mut s = self.0.state.borrow_mut();
            if run.is_none() {
                s.last_run = None;
            }
            s.matching = run.clone();
            s.looping = looping;
            s.judge_start = None;
            s.turn_request = Some(explicit.clone().unwrap_or_else(|| text.clone()));
        }
        // What the producer asked (an explicit /loop's request, not Kumi's words around it). A match run goes on by
        // itself: its words aren't a reaction.
        if let Some(taste) = &self.0.taste {
            taste.turn_started(explicit.as_deref().unwrap_or(&text), op.foreground.get() && run.is_none());
        }
        let text = match &explicit {
            Some(request) => loop_setup_for(&self.0.options.profile, request),
            None => text,
        };
        let brief = if run.is_some() && !carried {
            playbook_brief(&self.playbook_serial(|s| async move { s.list().await }.boxed_local()).await.unwrap_or_default(), &text, 5)
        } else {
            String::new()
        };
        self.assert_current(&op)?;
        op.phase.set(Phase::Inference);
        let prompt = if brief.is_empty() { text } else { format!("{text}\n\n{brief}") };
        let showing = !pictures.is_empty();
        let result = match self.ask(&op, &prompt, &snapshot.context, None, pictures, &note).await {
            // A request the model has no room for was never sent: its words go back where the producer wrote them.
            Err(RuntimeError::Kumi(error)) if no_room(&error) => {
                if let Some(text) = op.input.clone() {
                    self.emit(SessionEvent::Resend { text });
                }
                return Err(error.into());
            }
            // A model that can't see pictures refuses the request: say so, and what to do.
            Err(RuntimeError::Kumi(error)) if showing && error.kind == FailureKind::Request => {
                return Err(KumiError {
                    message: format!(
                        "{} The model may not take pictures: choose another with /model, or send this without the picture.",
                        error.message
                    ),
                    ..error
                }
                .into())
            }
            result => result?,
        };
        let Some(run) = run else {
            let looping = self.0.state.borrow().looping.clone();
            let Some(looping) = looping else {
                return Ok(Some(result));
            };
            let result = self.run_loop(&op, &looping, result).await;
            self.0.state.borrow_mut().looping = None;
            return result.map(Some);
        };
        let result = self.run_match(&op, &run, result, budget).await;
        {
            let mut s = self.0.state.borrow_mut();
            s.matching = None;
            s.last_run = Some(run.clone());
        }
        if !carried {
            self.0.state.borrow_mut().last_lesson = None;
        }
        if matches!(&result, Ok(turn) if turn.stop_reason == StopReason::Completed) && !op.signal.is_cancelled() {
            self.learn_from(&run.borrow(), carried);
        } else {
            self.0.state.borrow_mut().last_run = None;
        }
        result.map(Some)
    }
    async fn run_match(
        &self,
        op: &Rc<Operation>,
        run: &Rc<RefCell<MatchRun>>,
        first: TurnResult,
        budget: MatchBudget,
    ) -> Result<TurnResult, RuntimeError> {
        op.extend((budget.ms + 5 * 60_000).max(0) as u64);
        let mut result = first;
        let mut usage = result.usage.clone().unwrap_or_default();
        self.emit(run.borrow().status(MatchState::Running, None).into());
        while result.stop_reason == StopReason::Completed && !op.signal.is_cancelled() {
            let integration = self.0.state.borrow().integration.clone();
            if run.borrow().needs_audition() {
                if let Some(i) = integration.filter(|i| i.has_audition()) {
                    self.emit(SessionEvent::Doing { text: "Listening to where it's got to".into() });
                    let request = run.borrow().last.as_ref().and_then(|l| l.request.clone()).unwrap();
                    let _ = i.audition(&request, op.signal.clone()).await;
                    self.assert_current(op)?;
                }
            }
            let mut decision = run.borrow_mut().decide();
            if matches!(decision, MatchDecision::Stop { stop: MatchStop::Plateau | MatchStop::Budget, .. }) && run.borrow().polishes() {
                let tuned = self.polish(op, run).await?;
                self.assert_current(op)?;
                if let (Some(tuned), MatchDecision::Stop { stop, wrap_up }) = (tuned, &mut decision) {
                    *wrap_up = Some(format!(
                        "{tuned} {}",
                        run.borrow().wrap_up(if *stop == MatchStop::Plateau {
                            "Refining and new ideas both stopped gaining."
                        } else {
                            "That's the run's budget spent."
                        })
                    ));
                }
            }
            self.emit(run.borrow().status(MatchState::Running, None).into());
            let (text, stop) = match decision {
                MatchDecision::Next { next } => (Some(next), None),
                MatchDecision::Stop { stop, wrap_up } => (wrap_up, Some(stop)),
            };
            let Some(text) = text.filter(|s| !s.is_empty()) else {
                self.emit(run.borrow().status(MatchState::Done, stop).into());
                break;
            };
            let snapshot = self.observe(op, None, true).await?;
            self.assert_current(op)?;
            op.phase.set(Phase::Inference);
            result = self.ask(op, &text, &snapshot.context, None, vec![], "").await?;
            add_usage(&mut usage, result.usage.as_ref());
            if stop.is_some() {
                self.emit(run.borrow().status(MatchState::Done, stop).into());
                break;
            }
        }
        result.usage = Some(usage);
        Ok(result)
    }
    async fn polish(&self, op: &Rc<Operation>, run: &Rc<RefCell<MatchRun>>) -> Result<Option<String>, RuntimeError> {
        let (request, candidate, label, ms) = {
            let mut run = run.borrow_mut();
            run.polished = true;
            (
                run.last.as_ref().and_then(|l| l.request.clone()),
                run.best_candidate.clone(),
                run.best.as_ref().map(|b| b.label.clone()),
                run.polish_ms(),
            )
        };
        let integration = self.0.state.borrow().integration.clone().filter(|i| i.has_goal());
        let (Some(i), Some(mut request), Some(mut candidate), Some(label)) =
            (integration, request.filter(|r| r.reference.is_some()), candidate, label)
        else {
            return Ok(None);
        };
        op.extend(ms + 10 * 60_000);
        // Stopped, the polish still settles and closes its rig (a settle may take two minutes): the answer waits for
        // that, as a goal's passes do, so the next one doesn't run beside it.
        op.linger.set(op.linger.get().max(180_000));
        let start_event = KernelEvent::ToolStart { id: String::new(), name: String::new() };
        let end_event = KernelEvent::ToolEnd { id: String::new(), name: String::new(), is_error: false, elapsed_ms: 0 };
        op.progress(Some(&start_event));
        self.emit(SessionEvent::Doing { text: format!("Tuning {label}'s knobs") });
        candidate.label = Some(label.clone());
        request.candidates = vec![candidate];
        let result = async {
            let rig = match i.goal(&request, op.signal.clone()).await {
                Ok(Ok(rig)) => rig,
                other => {
                    let why = match other {
                        Ok(Err(s)) => s,
                        Err(e) => e.message(),
                        _ => unreachable!(),
                    };
                    self.notice(format!("Kumi's knob search couldn't tune {label}: {why}"));
                    return Ok(None);
                }
            };

            let mut evolution = self.evolution();
            // The search, remembered as it's heard (its settings on each of the winner's devices), starting from what
            // worked on them before.
            let target = json!({"kind": "reference", "reference": request.reference, "request": kept_request(&run.borrow().request)});
            let mut searches = HashMap::new();
            let mut names = vec![];
            for slot in rig.slots() {
                searches.insert(slot.name.clone(), SlotSearch::new(&slot.name, &slot.knobs, slot.devices.clone()));
                names.push(slot.name.clone());
                evolution.add(NewSlot { name: slot.name, label: slot.label, chain: slot.chain, knobs: slot.knobs, score: None, heard: None });
            }
            for name in names {
                self.suggest_remembered(&mut evolution, &mut searches, &name, &target).await;
            }
            let winner = evolution.slots.first().cloned().ok_or_else(|| RuntimeError::plain("Empty goal rig"))?;

            let knobs = winner.knobs;
            let start = winner.elite;
            let mut from = None;
            let mut to = None;
            let mut kept = None;

            let trial = |knobs, values, fresh| GenerationTrial { slot: winner.name.clone(), knobs, values, fresh };

            let search: Result<(), RuntimeError> = async {
                let first = [trial(knobs.clone(), start.clone(), None)];
                let heard = rig.generation(&first, op.signal.clone(), Some(GenerationOptions { screen: Some(false) })).await?;
                self.remember_trials(SearchKind::Match, &searches, &first, &heard, &target, None, &[]);
                from = heard.scores.get(&winner.name).copied();

                let Some(score) = from else {
                    return Ok(());
                };
                let began = Instant::now();
                let mut silent = 0;

                while began.elapsed().as_millis() < ms as u128 && !op.signal.is_cancelled() {
                    let trials = evolution.propose();
                    let requests = generation_trials(&evolution, &trials);
                    let remembered = remembered_slots(&trials);

                    let result = rig.generation(&requests, op.signal.clone(), Some(GenerationOptions { screen: Some(rig.screens()) })).await?;

                    evolution.scored(&trials, &result.scores);
                    self.remember_trials(SearchKind::Match, &searches, &requests, &result, &target, Some(evolution.generation), &remembered);
                    for (name, keys) in &result.frozen {
                        evolution.freeze(name, keys);
                    }
                    op.progress(Some(&start_event));
                    op.progress(Some(&end_event));
                    self.emit(SessionEvent::Doing { text: format!("Tuning {label}'s knobs · {} settings heard", evolution.rendered) });

                    silent = if result.scores.is_empty() { silent + 1 } else { 0 };
                    if silent >= 3 || evolution.stalled_for() >= 12 {
                        break;
                    }
                }
                if let Some(best) = evolution.leader() {
                    let moved = best
                        .knobs
                        .iter()
                        .enumerate()
                        .any(|(i, k)| knobs.iter().position(|old| knob_key(old) == knob_key(k)).is_none_or(|at| best.elite[i] != start[at]));

                    if moved {
                        let last = [trial(best.knobs.clone(), best.elite.clone(), Some(true))];
                        let heard = rig.generation(&last, op.signal.clone(), Some(GenerationOptions { screen: Some(false) })).await?;
                        self.remember_trials(SearchKind::Match, &searches, &last, &heard, &target, None, &[]);
                        to = heard.scores.get(&winner.name).copied();
                    }
                    if to.is_some_and(|to| to >= score + 1.) {
                        kept = Some((best.knobs.clone(), best.elite.clone()));
                    }
                }
                Ok(())
            }
            .await;

            // A score alone cannot establish that the winner was kept. Even
            // restoring the original settings requires a confirmed stop.
            let mut notes = match rig.close_for_writes(self.0.options.profile.vocab.render_leftovers).await {
                Ok(notes) => notes,
                Err(error) => {
                    self.searches_ended(&searches, false);
                    return Err(error);
                }
            };

            let (final_knobs, final_values) = kept.as_ref().map(|(k, v)| (k.as_slice(), v.as_slice())).unwrap_or((&knobs, &start));

            let cleanup = abort::timeout(120_000);
            let settled = rig.settle(&winner.name, final_knobs, final_values, cleanup.clone()).await;
            let confirmed = matches!(settled, Ok(None));
            self.searches_ended(&searches, kept.is_some() && confirmed);
            if let Some(reason) = settled? {
                notes.push(format!("Kumi couldn't confirm the final settings on “{}”. {reason}", winner.name));
            }
            notes.extend(rig.put_back(cleanup).await);
            if let Err(error) = search {
                // (what the rig has to say goes nowhere else then)
                if !notes.is_empty() {
                    self.notice(notes.join(" "));
                }
                return Err(error);
            }
            let Some(from) = from else {
                if !notes.is_empty() {
                    self.notice(notes.join(" "));
                }
                return Ok(None);
            };

            let heard = format!("Kumi's knob search then tried {} settings of {label} (on “{}”)", evolution.rendered, winner.name);

            let notes = if notes.is_empty() { String::new() } else { format!(" {}", notes.join(" ")) };

            if !confirmed {
                return Ok(Some(format!("[Kumi] {heard}.{notes}")));
            }
            let Some((kept_knobs, kept_values)) = kept else {
                return Ok(Some(format!(
                    "[Kumi] {heard}: none beat it at full length ({}%), so its settings are as you left them.{notes}",
                    to_string(round(from))
                )));
            };

            run.borrow_mut().tuned(format!("{label}, tuned"), round(to.unwrap()));

            let changed: Vec<_> = kept_knobs
                .iter()
                .zip(&kept_values)
                .filter_map(|(knob, value)| {
                    let was = *start.get(knobs.iter().position(|k| knob_key(k) == knob_key(knob))?)?;

                    if (value - was).abs() < 1e-6 * (knob.max - knob.min).max(1.) {
                        return None;
                    }
                    let device = knob
                        .device
                        .split_once(':')
                        .filter(|(prefix, _)| !prefix.is_empty() && prefix.bytes().all(|b| b.is_ascii_digit()))
                        .map(|(_, rest)| rest)
                        .unwrap_or(&knob.device);

                    Some(format!("{device} {} {} → {}", knob.name, round3(was), round3(*value)))
                })
                .collect();

            Ok(Some(format!("[Kumi] {heard}: {}% → {}% at full length, kept on the track (and {} ends its chain for safety). The knobs it moved: {}{}. Use these values if you rebuild it elsewhere.{notes}", to_string(round(from)), to_string(round(to.unwrap())), self.0.options.profile.vocab.safety_limiter, changed.iter().take(30).cloned().collect::<Vec<_>>().join("; "), if changed.len()>30 {
         format!("; and {} more",changed.len()-30)
        } else {
         String::new()
        })))
        }.await;

        op.progress(Some(&end_event));
        result
    }
    pub(super) fn evolution(&self) -> Evolution {
        let random = self.0.options.goal_random.clone();
        Evolution::new(move || random.as_ref().map(|r| r()).unwrap_or_else(rand::random::<f64>), EVOLVE)
    }
    /// A generation's trials, remembered: each scored trial's setting on each device of its slot, which generation heard
    /// it (none for a listen outside the generations), and, for the slots in `remembered`, the remembered setting tried.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn remember_trials(
        &self,
        kind: SearchKind,
        searches: &HashMap<String, SlotSearch>,
        trials: &[GenerationTrial],
        generation: &Generation,
        target: &Value,
        heard_in: Option<u32>,
        remembered: &[String],
    ) {
        if let Some(memory) = &self.0.search_memory {
            for heard in trials_heard(kind, searches, trials, generation, target, heard_in, remembered) {
                memory.heard(heard);
            }
        }
    }
    /// A new slot starts from what worked on its devices before: the best a past goal or match run heard there (toward
    /// the same reference as `target`'s, when one did), tried once the slot's own start is heard (it's kept only if it
    /// scores better).
    pub(super) async fn suggest_remembered(
        &self,
        evolution: &mut Evolution,
        searches: &mut HashMap<String, SlotSearch>,
        slot: &str,
        target: &Value,
    ) {
        let Some(memory) = self.0.search_memory.clone() else { return };
        let Some((knobs, elite)) = evolution.slots.iter().find(|s| s.name == slot).map(|s| (s.knobs.clone(), s.elite.clone())) else {
            return;
        };
        let Some(search) = searches.get(slot) else { return };
        if let Some((values, from)) = memory.suggestion(search, &target["reference"], &knobs, &elite).await {
            evolution.suggest(slot, values);
            if let Some(search) = searches.get_mut(slot) {
                search.suggested = from;
            }
        }
    }
    /// The slots' searches ended: each one's best is marked when it was `kept` on the slot.
    pub(super) fn searches_ended(&self, searches: &HashMap<String, SlotSearch>, kept: bool) {
        if let Some(memory) = &self.0.search_memory {
            for search in searches.values() {
                memory.heard(SettingsHeard::Ended { run: search.run.clone(), kept });
            }
        }
    }
}
/// The slots whose trial this generation is the remembered setting their search suggested.
pub(super) fn remembered_slots(trials: &[crate::core::evolve::Trial]) -> Vec<String> {
    trials.iter().filter(|trial| trial.how == TrialHow::Remembered).map(|trial| trial.slot.clone()).collect()
}
pub(super) fn knob_key(knob: &crate::core::evolve::Knob) -> String {
    format!("{}|{}", knob.device, knob.name)
}
pub(super) fn generation_trials(e: &Evolution, trials: &[crate::core::evolve::Trial]) -> Vec<GenerationTrial> {
    trials
        .iter()
        .map(|t| GenerationTrial {
            slot: t.slot.clone(),
            knobs: e.slots.iter().find(|s| s.name == t.slot).unwrap().knobs.clone(),
            values: t.values.clone(),
            fresh: (t.how == TrialHow::Recheck).then_some(true),
        })
        .collect()
}
fn round3(n: f64) -> String {
    to_string(format!("{n:.2e}").parse().unwrap_or(n))
}
