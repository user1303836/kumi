//! Session behavior.
#[path = "../support/library.rs"]
mod fixture;
#[path = "../support/models.rs"]
mod models;
use async_trait::async_trait;
use futures::{future::LocalBoxFuture, FutureExt};
use kumi_agent::{
    core::{
        contracts::*,
        conversations::create_conversation_store,
        references::{Candidate, CandidateKind},
        session::*,
    },
    kernel::budget::{transcript_of, OBSERVATION_MARKER},
};
use kumi_common::abort::Signal;
use kumi_types::contracts::*;
use kumi_types::errors::{FailureKind, KumiError, RuntimeError};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
use tokio::sync::{oneshot, Notify};

type Run = Rc<dyn Fn(String, Signal, KernelEmit) -> LocalBoxFuture<'static, Result<TurnResult, RuntimeError>>>;
fn complete() -> TurnResult {
    TurnResult { stop_reason: StopReason::Completed, usage: None }
}
fn cancelled() -> TurnResult {
    TurnResult { stop_reason: StopReason::Cancelled, usage: Some(Usage { input_tokens: 4., output_tokens: 3., ..Default::default() }) }
}
async fn delay(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}
async fn settle() {
    for _ in 0..12 {
        tokio::task::yield_now().await;
    }
}
#[derive(Default)]
struct Record {
    /// Steers the integration heard of: a judged run's changes from then on may be the producer's.
    live_steered: Cell<usize>,
    calls: RefCell<Vec<String>>,
    created: RefCell<Vec<KernelOptions>>,
    closes: Cell<usize>,
    integration_closes: Cell<usize>,
    observations: Cell<usize>,
    stops: Cell<usize>,
    stop_works: Cell<bool>,
    listeners: RefCell<Vec<ConnectionListener>>,
    refresh_error: Cell<bool>,
    audition: RefCell<Option<Rc<dyn Fn(&AuditionRequest)>>>,
    goal_rig: RefCell<Option<Rc<dyn GoalRig>>>,
    goal_requests: RefCell<Vec<AuditionRequest>>,
    /// Setting up a goal's search waits until the goal is stopped.
    goal_holds: Cell<bool>,
    /// Reading the Set waits until the operation is stopped.
    observe_holds: Cell<bool>,
    audio_resolved: RefCell<Vec<String>>,
    /// The producer's messages the kernel took while it answered.
    steered: RefCell<Vec<String>>,
    /// A stopped tool call still putting Live back: settling waits for this, when it's set.
    putting_back: RefCell<Option<Rc<Notify>>>,
    /// How often the session waited for its integration to settle.
    settled: Cell<usize>,
    /// The integration comes wrapped in a fallback, as the app has it.
    wrapped: Cell<bool>,
    /// The conversations the integration heard the turns belong to, in order.
    conversations: RefCell<Vec<String>>,
    /// The places whose Set the producer asked to open, in order.
    opened: RefCell<Vec<String>>,
    /// The model the kernels say they are.
    origin: RefCell<Option<String>>,
    /// The integration leaves what the DAW and a place in it are called to the default.
    plain_words: Cell<bool>,
    /// The integration can't open places (REAPER's and Renoise's).
    cant_open: Cell<bool>,
    /// What each look was told besides its signal, in order.
    hints: RefCell<Vec<Option<ObserveHints>>>,
    /// What `@` offers from the project, and how often it was asked.
    offered: RefCell<Vec<Candidate>>,
    offers: Cell<usize>,
    /// The changes Kumi made, for their undo.
    made: RefCell<Vec<ChangeRecord>>,
    /// The changes the integration was asked to undo, in order, and those it can't (the producer moved them since).
    undone: RefCell<Vec<String>>,
    kept: RefCell<Vec<String>>,
    /// What hears of a change undone, as the app's callback from the integration: the session and the screen.
    on_change: RefCell<Option<Rc<dyn Fn(ChangeRecord)>>>,
}
struct TestKernel {
    record: Rc<Record>,
    history: RefCell<Vec<Value>>,
    run: Option<Run>,
}
#[async_trait(?Send)]
impl Kernel for TestKernel {
    async fn run(&self, input: &str, signal: Signal, emit: KernelEmit) -> Result<TurnResult, RuntimeError> {
        self.record.calls.borrow_mut().push(input.into());
        self.history.borrow_mut().push(json!({"role":"user","content":input.split(OBSERVATION_MARKER).next().unwrap()}));
        if let Some(run) = &self.run {
            run(input.into(), signal, emit).await
        } else {
            emit(KernelEvent::Text { text: "answer".into() })?;
            Ok(complete())
        }
    }
    async fn run_with(&self, input: &str, pictures: Vec<Picture>, signal: Signal, emit: KernelEmit) -> Result<TurnResult, RuntimeError> {
        let names: Vec<_> = pictures.iter().map(|p| format!("{} {} {}", p.name, p.media_type, p.data.len())).collect();
        self.record.calls.borrow_mut().push(format!("pictures: {}", names.join(", ")));
        self.run(input, signal, emit).await
    }
    async fn close(&self) {
        self.record.closes.set(self.record.closes.get() + 1);
    }
    fn has_checkpoint(&self) -> bool {
        true
    }
    fn checkpoint(&self) -> Result<KernelCheckpoint, RuntimeError> {
        Ok(KernelCheckpoint {
            version: 1,
            messages: self.history.borrow().clone(),
            origin: self.record.origin.borrow().clone(),
            tools: None,
        })
    }
    /// A turn settles the request it ran.
    fn last_turn(&self) -> Vec<Value> {
        self.history.borrow().last().cloned().into_iter().collect()
    }
    fn has_transcript(&self) -> bool {
        true
    }
    fn transcript(&self) -> Vec<TranscriptLine> {
        transcript_of(&self.history.borrow())
    }
    fn has_steer(&self) -> bool {
        true
    }
    fn steer(&self, text: &str) -> bool {
        self.record.steered.borrow_mut().push(text.into());
        // Into the conversation as one of the producer's lines, as the agent's kernel puts it.
        self.history.borrow_mut().push(json!({"role":"user","content":text}));
        true
    }
    fn has_aside(&self) -> bool {
        true
    }
    async fn aside(&self, _: &str, _: Signal, _: OnText) -> Result<String, RuntimeError> {
        use kumi_ai::timing;
        drop(timing::model_call("openai/a-side-question"));
        timing::sent(500_000);
        Ok("aside".into())
    }
}
struct TestIntegration {
    record: Rc<Record>,
    observation: Rc<RefCell<Observation>>,
    listener: ConnectionListener,
}
#[async_trait(?Send)]
impl Integration for TestIntegration {
    async fn settled(&self) {
        let putting_back = self.record.putting_back.borrow().clone();
        if let Some(putting_back) = putting_back {
            putting_back.notified().await;
        }
        self.record.settled.set(self.record.settled.get() + 1);
    }
    fn has_audio_file(&self) -> bool {
        true
    }
    async fn audio_file(&self, named: &str, _: Signal) -> Result<Option<String>, RuntimeError> {
        self.record.audio_resolved.borrow_mut().push(named.into());
        Ok(None)
    }
    async fn start(&self, _: Signal) -> Result<(), RuntimeError> {
        (self.listener)(ConnectionState::Connecting, None);
        (self.listener)(ConnectionState::Connected, None);
        Ok(())
    }
    async fn observe(&self, signal: Signal, hints: Option<ObserveHints>) -> Result<Observation, RuntimeError> {
        self.record.observations.set(self.record.observations.get() + 1);
        self.record.hints.borrow_mut().push(hints);
        if self.record.observe_holds.get() {
            signal.cancelled().await;
            return Err(RuntimeError::Aborted);
        }
        if self.record.refresh_error.get() {
            return Err(RuntimeError::plain("secret-token-must-not-escape"));
        }
        Ok(self.observation.borrow().clone())
    }
    async fn reference_candidates(&self, _: Signal) -> Result<Vec<Candidate>, RuntimeError> {
        self.record.offers.set(self.record.offers.get() + 1);
        Ok(self.record.offered.borrow().clone())
    }
    fn steered(&self) {
        self.record.live_steered.set(self.record.live_steered.get() + 1);
    }
    fn conversation(&self, id: &str) {
        self.record.conversations.borrow_mut().push(id.into());
    }
    fn words(&self) -> (&'static str, &'static str) {
        if self.record.plain_words.get() {
            DAW_WORDS
        } else {
            ("Live", "Set")
        }
    }
    fn has_open_place(&self) -> bool {
        !self.record.cant_open.get()
    }
    async fn open_place(&self, place: &str, _: Signal) -> Result<Result<(), String>, RuntimeError> {
        self.record.opened.borrow_mut().push(place.into());
        Ok(Ok(()))
    }
    async fn close(&self) -> Result<(), RuntimeError> {
        self.record.integration_closes.set(self.record.integration_closes.get() + 1);
        Ok(())
    }
    fn has_audition(&self) -> bool {
        self.record.audition.borrow().is_some()
    }
    async fn audition(&self, request: &AuditionRequest, _: Signal) -> Result<Result<AuditionResult, String>, RuntimeError> {
        if let Some(callback) = self.record.audition.borrow().clone() {
            callback(request);
        }
        Ok(Ok(AuditionResult { takes: vec![], seconds: 1., notes: vec![], best: None, reference: None }))
    }
    fn has_goal(&self) -> bool {
        self.record.goal_rig.borrow().is_some()
    }
    async fn goal(&self, request: &AuditionRequest, signal: Signal) -> Result<Result<Rc<dyn GoalRig>, String>, RuntimeError> {
        self.record.goal_requests.borrow_mut().push(request.clone());
        if self.record.goal_holds.get() {
            signal.cancelled().await;
            return Err(RuntimeError::Aborted);
        }
        Ok(self.record.goal_rig.borrow().clone().ok_or_else(|| "no rig".into()))
    }
    fn has_undo(&self) -> bool {
        true
    }
    /// A change Kumi made, undone as asked, and told as the DAW's integration tells it; one the producer moved since
    /// is kept, and says why.
    async fn undo(&self, id: Option<&str>, _: Signal) -> Result<ChangeRecord, RuntimeError> {
        let id = id.unwrap_or("last").to_string();
        self.record.undone.borrow_mut().push(id.clone());
        let made = self.record.made.borrow().iter().rev().find(|change| change.id == id).cloned();
        let mut change = made.ok_or_else(|| RuntimeError::plain("Kumi made no such change."))?;
        if self.record.kept.borrow().contains(&id) {
            change.state = ChangeState::Kept;
            change.note = Some("You changed it since Kumi set it, so Kumi left it.".into());
        } else {
            change.state = ChangeState::Undone;
        }
        let told = self.record.on_change.borrow().clone();
        if let Some(told) = told {
            told(change.clone());
        }
        Ok(change)
    }
    fn has_stop_live(&self) -> bool {
        true
    }
    async fn stop_live(&self, _: Signal) -> Result<bool, RuntimeError> {
        self.record.stops.set(self.record.stops.get() + 1);
        Ok(self.record.stop_works.get())
    }
}
struct Harness {
    session: Session,
    record: Rc<Record>,
    events: Rc<RefCell<Vec<SessionEvent>>>,
    observation: Rc<RefCell<Observation>>,
}
fn harness(run: Option<Run>, config: impl FnOnce(&mut SessionOptions)) -> Harness {
    let record = Rc::new(Record::default());
    record.stop_works.set(true);
    let observation = Rc::new(RefCell::new(Observation {
        key: "epoch:1".into(),
        revision: None,
        label: "Fixture Set".into(),
        context: "fresh fixture context".into(),
        instructions: "fixture instructions".into(),
        tools: vec![],
        project: None,
        set: None,
        tracks: None,
        saved_at: None,
        identity: None,
        native_epoch: None,
    }));
    let events = Rc::new(RefCell::new(vec![]));
    let out = events.clone();
    let r = record.clone();
    let factory: KernelFactory = Rc::new(move |options| {
        r.created.borrow_mut().push(options.clone());
        let record = r.clone();
        let run = run.clone();
        async move {
            Ok(Rc::new(TestKernel { record, history: RefCell::new(options.checkpoint.map(|c| c.messages).unwrap_or_default()), run })
                as Rc<dyn Kernel>)
        }
        .boxed_local()
    });
    let r = record.clone();
    let obs = observation.clone();
    let integration: IntegrationFactory = Box::new(move |listener| {
        r.listeners.borrow_mut().push(listener.clone());
        let bare = Rc::new(TestIntegration { record: r.clone(), observation: obs.clone(), listener });
        if r.wrapped.get() {
            kumi_agent::with_fallback(bare, Rc::new(|| panic!("no fallback")), Rc::new(|_| {})) as Rc<dyn Integration>
        } else {
            bare
        }
    });
    let mut options = SessionOptions::new(factory, integration, Rc::new(move |e| out.borrow_mut().push(e)));
    options.timeout_ms = Some(5000);
    options.cancel_grace_ms = Some(10);
    // Long enough for a slow disk to finish the saves close waits for; a test of a stuck close sets its own.
    options.close_timeout_ms = Some(2000);
    options.missing_after_ms = Some(30);
    config(&mut options);
    Harness { session: create_session(options).unwrap(), record, events, observation }
}
impl Harness {
    fn connection(&self, state: ConnectionState, cause: Option<DisconnectCause>) {
        let listener = self.record.listeners.borrow().last().unwrap().clone();
        listener(state, cause);
    }
    fn error(&self, text: &str) -> bool {
        self.events.borrow().iter().any(|e| matches!(e, SessionEvent::Error{message,..} if message.contains(text)))
    }
    fn notice(&self, text: &str) -> bool {
        self.events.borrow().iter().any(|e| matches!(e, SessionEvent::Notice{message} if message.contains(text)))
    }
    fn words(&self, index: usize) -> Option<Vec<String>> {
        self.record.created.borrow()[index]
            .checkpoint
            .as_ref()
            .map(|c| c.messages.iter().map(|m| m["content"].as_str().unwrap().to_owned()).collect())
    }
}
macro_rules! local_test { ($name:ident,$body:block) => { #[tokio::test(flavor="current_thread")] async fn $name() { tokio::task::LocalSet::new().run_until(async $body).await; } }; }
// On tokio's paused clock: time moves only to the next timer, once nothing else can run, so a busy machine's delays
// can't eat into a test's margins (blocking work holds the clock still too).
macro_rules! paused_test { ($name:ident,$body:block) => { #[tokio::test(flavor="current_thread",start_paused=true)] async fn $name() { tokio::task::LocalSet::new().run_until(async $body).await; } }; }
fn hang_once() -> Run {
    let n = Rc::new(Cell::new(0));
    Rc::new(move |_, _, _| {
        let hang = n.get() == 0;
        n.set(n.get() + 1);
        async move {
            if hang {
                futures::future::pending::<()>().await;
            }
            Ok(complete())
        }
        .boxed_local()
    })
}
fn spawned(session: &Session, text: &str) -> tokio::task::JoinHandle<Result<(), RuntimeError>> {
    let session = session.clone();
    let text = text.to_owned();
    tokio::task::spawn_local(async move { session.submit(&text, None).await })
}

local_test!(fresh_context_events_concurrency_and_stop_live, {
    let gate = Rc::new(Notify::new());
    let hold = gate.clone();
    let h = harness(
        Some(Rc::new(move |_, _, emit| {
            let gate = hold.clone();
            async move {
                emit(KernelEvent::Text { text: "hello".into() })?;
                emit(KernelEvent::ToolStart { id: "t1".into(), name: "read_fixture".into() })?;
                emit(KernelEvent::ToolEnd { id: "t1".into(), name: "read_fixture".into(), elapsed_ms: 3, is_error: false })?;
                gate.notified().await;
                Ok(TurnResult { usage: Some(Usage { input_tokens: 5., output_tokens: 2., ..Default::default() }), ..complete() })
            }
            .boxed_local()
        })),
        |_| {},
    );
    h.session.start().await.unwrap();
    let running = spawned(&h.session, "question");
    settle().await;
    assert!(h.session.submit("second", None).await.unwrap_err().to_string().contains("busy"));
    assert_eq!(h.session.status().state, TurnState::Running);
    assert!(h.record.calls.borrow()[0].contains("fresh fixture context"));
    assert!(h.session.stop_live().await.unwrap());
    assert_eq!(h.record.stops.get(), 1);
    assert_eq!(h.session.status().state, TurnState::Running);
    gate.notify_one();
    running.await.unwrap().unwrap();
    assert_eq!(h.record.observations.get(), 2);
    assert_eq!(h.events.borrow().iter().filter(|e| matches!(e, SessionEvent::Kernel(KernelEvent::Text { .. }))).count(), 1);
    assert!(h
        .events
        .borrow()
        .iter()
        .any(|e| matches!(e,SessionEvent::TurnComplete{result,..} if result.usage.as_ref().is_some_and(|u|u.input_tokens==5.))));
    h.record.stop_works.set(false);
    assert!(!h.session.stop_live().await.unwrap());
    assert_eq!(h.events.borrow().iter().filter(|e| matches!(e, SessionEvent::Action(_))).count(), 1);
    assert_eq!(h.session.status().state, TurnState::Idle);
    h.session.close().await.unwrap();
});
local_test!(uncooperative_cancel_fences_late_events_and_recovers, {
    let emit = Rc::new(RefCell::new(None::<KernelEmit>));
    let old = emit.clone();
    let gate = Rc::new(Notify::new());
    let hold = gate.clone();
    let calls = Rc::new(Cell::new(0));
    let h = harness(
        Some(Rc::new(move |_, _, out| {
            let first = calls.get() == 0;
            calls.set(calls.get() + 1);
            let hold = hold.clone();
            if first {
                *old.borrow_mut() = Some(out.clone());
            }
            async move {
                if first {
                    hold.notified().await;
                } else {
                    out(KernelEvent::Text { text: "fresh".into() })?;
                }
                Ok(complete())
            }
            .boxed_local()
        })),
        |_| {},
    );
    h.session.start().await.unwrap();
    h.session.cancel().await.unwrap();
    let running = spawned(&h.session, "cancel me");
    settle().await;
    h.session.cancel().await.unwrap();
    running.await.unwrap().unwrap();
    h.session.submit("next", None).await.unwrap();
    emit.borrow().as_ref().unwrap()(KernelEvent::Text { text: "stale".into() }).unwrap();
    gate.notify_one();
    settle().await;
    assert_eq!(h.record.created.borrow().len(), 2);
    assert!(h.notice("Cancelled work was discarded"));
    assert_eq!(
        h.events
            .borrow()
            .iter()
            .filter_map(|e| match e {
                SessionEvent::Kernel(KernelEvent::Text { text }) => Some(text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        ["fresh"]
    );
    h.session.close().await.unwrap();
});
local_test!(cooperative_cancel_keeps_kernel_usage_and_finished_steps, {
    let n = Rc::new(Cell::new(0));
    let h = harness(
        Some(Rc::new(move |_, signal, _| {
            let first = n.get() == 0;
            n.set(n.get() + 1);
            async move {
                if first {
                    signal.cancelled().await;
                    Ok(cancelled())
                } else {
                    Ok(complete())
                }
            }
            .boxed_local()
        })),
        |_| {},
    );
    h.session.start().await.unwrap();
    let running = spawned(&h.session, "cancel");
    settle().await;
    h.session.cancel().await.unwrap();
    running.await.unwrap().unwrap();
    h.session.submit("followup", None).await.unwrap();
    assert_eq!(h.record.created.borrow().len(), 1);
    assert_eq!(h.record.closes.get(), 0);
    assert!(h.events.borrow().iter().any(|e|matches!(e,SessionEvent::TurnComplete{result,..}if result.stop_reason==StopReason::Cancelled&&result.usage.as_ref().is_some_and(|u|u.input_tokens==4.))));
    h.session.close().await.unwrap();
    assert_eq!(h.session.status().connection, ConnectionState::Disconnected);
});
local_test!(a_stopped_answer_ends_once_its_tool_calls_have_put_live_back, {
    for wrapped in [false, true] {
        a_stopped_answer_waits_for_its_put_back(wrapped).await;
    }
});
/// As the session has its integration bare, and as the app has it, in a fallback.
async fn a_stopped_answer_waits_for_its_put_back(wrapped: bool) {
    let h = harness(
        Some(Rc::new(|_, signal, _| {
            async move {
                signal.cancelled().await;
                Ok(cancelled())
            }
            .boxed_local()
        })),
        |_| {},
    );
    h.record.wrapped.set(wrapped);
    // A judge call is still taking its round back in Live when Esc comes.
    let putting_back = Rc::new(Notify::new());
    *h.record.putting_back.borrow_mut() = Some(putting_back.clone());
    h.session.start().await.unwrap();
    let running = spawned(&h.session, "master it");
    settle().await;
    let session = h.session.clone();
    let cancelling = tokio::task::spawn_local(async move { session.cancel().await });
    // Well past the grace, the answer is still stopping, so the next one can't start beside it.
    delay(60).await;
    let ended = |events: &Rc<RefCell<Vec<SessionEvent>>>| events.borrow().iter().any(|e| matches!(e, SessionEvent::TurnComplete { .. }));
    assert!(!running.is_finished() && !cancelling.is_finished() && !ended(&h.events));
    putting_back.notify_one();
    running.await.unwrap().unwrap();
    cancelling.await.unwrap().unwrap();
    assert!(ended(&h.events), "wrapped: {wrapped}");
    assert_eq!(h.record.settled.get(), 1);
}
local_test!(uncooperative_timeout_is_bounded_and_quarantines_kernel, {
    let h = harness(Some(hang_once()), |o| o.timeout_ms = Some(15));
    h.session.start().await.unwrap();
    h.session.submit("timeout", None).await.unwrap();
    assert!(h.error("without progress"));
    h.session.submit("recovered", None).await.unwrap();
    assert_eq!(h.record.created.borrow().len(), 2);
    h.session.close().await.unwrap();
});
// The quiet timer (40 ms) runs from the turn's start, so on the real clock a loaded runner's late start could use it up
// before the first progress came (#357). On the paused clock the gaps are exact: progress every 15 ms keeps it going,
// tool work three times as long as the timer doesn't count, and a turn with no progress stops at 40 ms.
paused_test!(progress_refreshes_quiet_timer_and_tool_work_suspends_it, {
    for tool in [false, true] {
        let h = harness(
            Some(Rc::new(move |_, _, emit| {
                async move {
                    if tool {
                        emit(KernelEvent::ToolStart { id: "t1".into(), name: "make_changes".into() })?;
                        delay(120).await;
                        emit(KernelEvent::ToolEnd { id: "t1".into(), name: "make_changes".into(), elapsed_ms: 120, is_error: false })?;
                    } else {
                        for _ in 0..8 {
                            delay(15).await;
                            emit(KernelEvent::Text { text: ".".into() })?;
                        }
                    }
                    Ok(complete())
                }
                .boxed_local()
            })),
            |o| o.idle_timeout_ms = Some(40),
        );
        h.session.start().await.unwrap();
        h.session.submit("work", None).await.unwrap();
        assert!(!h.error(""), "{:?}", h.events.borrow());
        h.session.close().await.unwrap();
    }
    let h = harness(
        Some(Rc::new(|_, signal, _| {
            async move {
                signal.cancelled().await;
                Ok(cancelled())
            }
            .boxed_local()
        })),
        |o| o.idle_timeout_ms = Some(40),
    );
    h.session.start().await.unwrap();
    h.session.submit("think", None).await.unwrap();
    assert!(h.error("Kumi stopped after 1 second without progress."));
    assert_eq!(h.record.created.borrow().len(), 1);
    h.session.close().await.unwrap();
});
local_test!(busy_turn_still_stops_at_hard_limit, {
    let h = harness(
        Some(Rc::new(|_, signal, emit| {
            async move {
                loop {
                    tokio::select! {_=signal.cancelled()=>break,_=delay(5)=>{emit(KernelEvent::Text{text:".".into()})?;}}
                }
                Ok(cancelled())
            }
            .boxed_local()
        })),
        |o| {
            o.idle_timeout_ms = Some(1000);
            o.turn_limit_ms = Some(60);
        },
    );
    h.session.start().await.unwrap();
    h.session.submit("forever", None).await.unwrap();
    assert!(h.error("this answer had run for"));
    h.session.close().await.unwrap();
});
local_test!(a_message_up_to_256_kib_is_sent_and_a_longer_one_is_told_its_size, {
    let h = harness(None, |_| {});
    h.session.start().await.unwrap();
    // 2,048 lines of 128 bytes: the most one message takes.
    let most = format!("{}{}", format!("{}\n", "x".repeat(127)).repeat(2047), "x".repeat(128));
    assert_eq!(most.len(), 256 * 1024);
    h.session.submit(&most, None).await.unwrap();
    assert!(h.record.calls.borrow()[0].contains(&most));
    let over = format!("{most}x");
    let refused = h.session.submit(&over, None).await.unwrap_err().to_string();
    assert!(refused.contains("This message is 257 KB, and one message takes up to 256 KB: send part of it."), "{refused}");
    // Its words go back in the box, to send part of.
    assert!(h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Resend { text } if *text == over)));
    assert!(h.session.submit(" \n", None).await.unwrap_err().to_string().contains("Enter a nonempty prompt"));
    assert_eq!(h.record.calls.borrow().len(), 1);
    h.session.close().await.unwrap();
});
local_test!(a_message_the_model_has_no_room_for_goes_back_in_the_box_without_the_pictures_advice, {
    const REFUSED: &str = "test/small has room for about 17 KB at once, and this message comes to 20 KB with what Kumi reads of your Set: send part of it, or choose a model with more room with /model.";
    let run: Run = Rc::new(|_, _, _| async { Err(KumiError::new(FailureKind::Request, REFUSED).into()) }.boxed_local());
    let h = harness(Some(run), |_| {});
    h.session.start().await.unwrap();
    h.session.submit("what's wrong in this log", None).await.unwrap();
    assert!(h.error(REFUSED));
    assert!(h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Resend { text } if text == "what's wrong in this log")));
    // With a picture it's still the room, not the picture, that's said.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("synth.png");
    std::fs::write(&path, vec![7u8; 1500]).unwrap();
    let picture =
        Attachment { path: path.to_string_lossy().into_owned(), name: "synth.png".into(), media_type: "image/png".into(), bytes: 1500 };
    h.session.submit_with("make this", None, vec![picture]).await.unwrap();
    assert!(!h.error("may not take pictures"));
    assert!(h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Resend { text } if text.starts_with("make this"))));
    h.session.close().await.unwrap();
});
local_test!(refresh_failure_never_calls_inference_or_exposes_private_errors, {
    use std::sync::{Arc, Mutex};
    struct Host(Mutex<Value>);
    #[async_trait]
    impl kumi::desktop::DeviceHost for Host {
        fn context(&self, project: Value) {
            *self.0.lock().unwrap() = project;
        }
        async fn invoke(&self, _: Value) -> Result<Value, String> {
            panic!("A device edit without a revision must never reach the host")
        }
    }
    let host = Arc::new(Host(Mutex::new(Value::Null)));
    let h = harness(None, |o| o.device = Some(host.clone()));
    h.observation.borrow_mut().identity = Some(ProjectIdentity {
        daw: kumi_types::daw::DawId::Ableton,
        id: None,
        name: "Fixture Set".into(),
        file: Some("private.als".into()),
        saved_at: None,
        open_identity: Some("private-open-identity".into()),
    });
    h.session.start().await.unwrap();
    let unsaved = host.0.lock().unwrap().clone();
    assert_eq!(unsaved["saved"], false);
    assert!(unsaved["openId"].is_string());
    assert_eq!(unsaved["id"], unsaved["openId"]);
    assert!(!unsaved.to_string().contains("private"));
    // First save changes the durable ID, but this is still the same open project.
    project(&h, SET_A);
    h.observation.borrow_mut().identity.as_mut().unwrap().id = Some(SET_A.into());
    h.session.refresh().await.unwrap();
    let current = host.0.lock().unwrap().clone();
    assert_eq!(current["id"], SET_A);
    assert_eq!(current["saved"], true);
    assert_eq!(current["openId"], unsaved["openId"]);
    assert!(!current.to_string().contains("private.als"));
    // Opening the same file twice must not grant its other tab the same live identity.
    h.observation.borrow_mut().identity.as_mut().unwrap().open_identity = Some("other-tab".into());
    h.session.refresh().await.unwrap();
    assert_ne!(host.0.lock().unwrap()["openId"], current["openId"]);
    let device = h.record.created.borrow()[0].tools.iter().find(|tool| tool.name() == "desktop_device").unwrap().clone();
    let edit = json!({"action":"transpose","args":{"semitones":2}});
    assert!(device.execute(edit.as_object().unwrap().clone(), Signal::new()).await.unwrap().is_error);
    h.record.refresh_error.set(true);
    h.session.submit("current state?", None).await.unwrap();
    assert!(host.0.lock().unwrap().is_null());
    assert!(h.record.calls.borrow().is_empty());
    assert!(h.error("Context refresh failed"));
    assert!(!format!("{:?}", h.events.borrow()).contains("secret-token"));
    // The same desktop session can inspect a project without granting a device edit.
    h.record.refresh_error.set(false);
    let has_device = || h.record.created.borrow().last().unwrap().tools.iter().any(|tool| tool.name() == "desktop_device");
    h.session.submit("/readonly describe these chords", None).await.unwrap();
    assert!(!has_device());
    h.session.submit("Transpose these chords up a tone", None).await.unwrap();
    assert!(has_device());
    h.session.close().await.unwrap();
});
local_test!(set_identity_resets_but_label_and_tools_keep_context, {
    let h = harness(None, |_| {});
    h.session.start().await.unwrap();
    h.session.submit("one", None).await.unwrap();
    h.observation.borrow_mut().label = "Renamed Set".into();
    h.session.refresh().await.unwrap();
    assert_eq!(h.session.status().observation.as_deref(), Some("Renamed Set"));
    assert_eq!(h.record.created.borrow().len(), 1);
    h.observation.borrow_mut().revision = Some("2".into());
    h.session.submit("two", None).await.unwrap();
    assert_eq!(h.words(1).unwrap(), ["one"]);
    assert!(!h.notice("fresh conversation"));
    h.observation.borrow_mut().key = "epoch:2".into();
    h.session.submit("three", None).await.unwrap();
    assert!(h.words(2).is_none());
    assert!(h.notice("open Set changed"));
    h.session.close().await.unwrap();
});
local_test!(model_reconfiguration_waits_for_running_answer_and_keeps_history, {
    let n = Rc::new(Cell::new(0));
    let gate = Rc::new(Notify::new());
    let hold = gate.clone();
    let h = harness(
        Some(Rc::new(move |_, _, _| {
            n.set(n.get() + 1);
            let wait = n.get() == 2;
            let hold = hold.clone();
            async move {
                if wait {
                    hold.notified().await;
                }
                Ok(complete())
            }
            .boxed_local()
        })),
        |_| {},
    );
    h.session.start().await.unwrap();
    h.session.submit("one", None).await.unwrap();
    let running = spawned(&h.session, "two");
    settle().await;
    h.session.reconfigure().await.unwrap();
    assert_eq!(h.record.created.borrow().len(), 1);
    gate.notify_one();
    running.await.unwrap().unwrap();
    h.session.submit("three", None).await.unwrap();
    assert_eq!(h.words(1).unwrap(), ["one", "two"]);
    h.session.close().await.unwrap();
});
local_test!(actionable_errors_keep_kind_and_provider, {
    let h = harness(
        Some(Rc::new(|_, _, _| {
            async { Err(KumiError::with_provider(FailureKind::Auth, "Not signed in to Anthropic.", "anthropic").into()) }.boxed_local()
        })),
        |_| {},
    );
    h.session.start().await.unwrap();
    h.session.submit("hello", None).await.unwrap();
    assert!(h.events.borrow().iter().any(|e|matches!(e,SessionEvent::Error{message,kind:Some(FailureKind::Auth),provider:Some(provider)}if message=="Not signed in to Anthropic."&&provider=="anthropic")));
    h.session.close().await.unwrap();
});
local_test!(disconnect_cancels_invalidates_and_offers_resend_once, {
    let h = harness(Some(hang_once()), |_| {});
    h.session.start().await.unwrap();
    let running = spawned(&h.session, "live");
    settle().await;
    h.connection(ConnectionState::Disconnected, Some(DisconnectCause::Live));
    running.await.unwrap().unwrap();
    assert_eq!(h.session.status().observation, None);
    assert!(h.notice("Live closed"));
    // The note comes missing_after_ms (30) after the drop; a busy runner's timer fires later than that.
    for _ in 0..1000 {
        if h.notice("Is it open") {
            break;
        }
        delay(2).await;
    }
    assert!(h.notice("Is it open"));
    h.connection(ConnectionState::Connected, None);
    settle().await;
    assert!(h.events.borrow().iter().any(|e| matches!(e,SessionEvent::Resend{text}if text=="live")));
    h.session.submit("music theory", None).await.unwrap();
    h.connection(ConnectionState::Disconnected, Some(DisconnectCause::Bridge));
    h.connection(ConnectionState::Connected, None);
    settle().await;
    assert!(h.notice("link to Live dropped"));
    assert_eq!(h.events.borrow().iter().filter(|e| matches!(e, SessionEvent::Resend { .. })).count(), 1);
    h.session.close().await.unwrap();
});
local_test!(idle_disconnect_reobserves_without_replacing_kernel, {
    let h = harness(None, |_| {});
    h.session.start().await.unwrap();
    h.session.submit("first", None).await.unwrap();
    h.connection(ConnectionState::Disconnected, None);
    let before = h.record.observations.get();
    h.connection(ConnectionState::Connected, None);
    settle().await;
    assert_eq!(h.record.observations.get(), before + 1);
    assert_eq!(h.record.created.borrow().len(), 1);
    assert!(h.notice("Live is back."));
    h.session.close().await.unwrap();
});
local_test!(new_conversation_keeps_bridge_and_resets_configured_limit, {
    let h = harness(None, |o| o.max_turns = Some(1));
    h.session.start().await.unwrap();
    h.session.submit("one", None).await.unwrap();
    assert!(h.session.submit("two", None).await.unwrap_err().to_string().contains("limit"));
    h.session.new_conversation().await.unwrap();
    assert_eq!(h.record.integration_closes.get(), 0);
    assert_eq!(h.record.closes.get(), 1);
    assert_eq!(h.session.status().turns, 0);
    h.session.submit("two", None).await.unwrap();
    h.session.close().await.unwrap();
});
local_test!(the_integration_hears_which_conversation_the_turns_belong_to, {
    // What it keeps for a conversation (the devices it made) is that one's: a new conversation is another.
    for wrapped in [false, true] {
        let h = harness(None, |_| {});
        h.record.wrapped.set(wrapped);
        h.session.start().await.unwrap();
        h.session.submit("one", None).await.unwrap();
        let first = h.record.created.borrow()[0].conversation.clone().unwrap();
        assert_eq!(h.record.conversations.borrow().last(), Some(&first), "wrapped: {wrapped}");
        h.session.new_conversation().await.unwrap();
        h.session.submit("two", None).await.unwrap();
        let second = h.record.created.borrow().last().unwrap().conversation.clone().unwrap();
        assert_ne!(first, second);
        assert_eq!(h.record.conversations.borrow().last(), Some(&second), "wrapped: {wrapped}");
        h.session.close().await.unwrap();
    }
});
local_test!(default_session_has_no_turn_limit_and_validates_prompts, {
    let h = harness(None, |_| {});
    assert!(h.session.submit("x", None).await.is_err());
    h.session.start().await.unwrap();
    assert!(h.session.submit(" \u{feff}", None).await.is_err());
    assert!(h.session.submit(&"x".repeat(256 * 1024 + 1), None).await.is_err());
    for n in 0..30 {
        h.session.submit(&n.to_string(), None).await.unwrap();
    }
    assert_eq!(h.session.status().turns, 30);
    h.session.close().await.unwrap();
    assert!(h.session.submit("x", None).await.is_err());
});
local_test!(startup_failure_cleans_integration_and_late_kernel_is_closed, {
    let h = harness(None, |o| o.kernel_factory = Rc::new(|_| async { Err(RuntimeError::plain("private startup failure")) }.boxed_local()));
    assert!(h.session.start().await.is_err());
    assert_eq!(h.record.integration_closes.get(), 1);
    assert!(!format!("{:?}", h.events.borrow()).contains("private"));
    h.session.close().await.unwrap();
    let (tx, rx) = oneshot::channel::<Rc<dyn Kernel>>();
    let held = Rc::new(RefCell::new(Some(rx)));
    let h = harness(None, |o| {
        o.kernel_factory = Rc::new(move |_| {
            let rx = held.borrow_mut().take().unwrap();
            async move { Ok(rx.await.unwrap()) }.boxed_local()
        })
    });
    let s = h.session.clone();
    let starting = tokio::task::spawn_local(async move { s.start().await });
    settle().await;
    h.session.close().await.unwrap();
    let kernel = Rc::new(TestKernel { record: h.record.clone(), history: RefCell::new(vec![]), run: None });
    assert!(tx.send(kernel).is_ok());
    let _ = starting.await;
    settle().await;
    assert_eq!(h.record.closes.get(), 1);
    assert_eq!(h.session.status().state, TurnState::Closed);
});
local_test!(a_first_start_stopped_before_it_finished_finishes_once_live_is_there, {
    async fn started(h: &Harness) -> bool {
        for _ in 0..500 {
            match h.session.submit("hello", None).await {
                Ok(()) => return true,
                Err(error) if error.message().contains("busy") => delay(2).await,
                Err(_) => return false,
            }
        }
        false
    }
    // Live drops while the first start reads the Set, then comes back.
    let h = harness(None, |_| {});
    h.record.observe_holds.set(true);
    let s = h.session.clone();
    let starting = tokio::task::spawn_local(async move { s.start().await });
    for _ in 0..500 {
        if h.record.observations.get() > 0 {
            break;
        }
        delay(1).await;
    }
    let first = h.record.listeners.borrow()[0].clone();
    first(ConnectionState::Disconnected, Some(DisconnectCause::Live));
    let _ = starting.await.unwrap();
    h.record.observe_holds.set(false);
    first(ConnectionState::Connected, None);
    assert!(started(&h).await, "the session started once Live was back");
    h.session.close().await.unwrap();
    // The first start's wait runs out before Live is there; then Live connects.
    let h = harness(None, |o| o.timeout_ms = Some(30));
    h.record.observe_holds.set(true);
    let _ = h.session.start().await;
    h.record.observe_holds.set(false);
    let first = h.record.listeners.borrow()[0].clone();
    first(ConnectionState::Connected, None);
    assert!(started(&h).await, "the session started once Live connected");
    h.session.close().await.unwrap();
});
local_test!(reconnect_carries_same_set_but_other_saved_set_starts_fresh, {
    let h = harness(None, |_| {});
    h.observation.borrow_mut().project = Some(ProjectRef { id: "p1".into(), name: "Set A".into() });
    h.session.start().await.unwrap();
    h.session.submit("one", None).await.unwrap();
    h.session.reconnect().await.unwrap();
    assert_eq!(h.words(1).unwrap(), ["one"]);
    assert_eq!(h.record.integration_closes.get(), 1);
    // A closed integration's late callback cannot change the new connection.
    let old = h.record.listeners.borrow()[0].clone();
    old(ConnectionState::Disconnected, None);
    assert_eq!(h.session.status().connection, ConnectionState::Connected);
    h.observation.borrow_mut().project = Some(ProjectRef { id: "p2".into(), name: "Set B".into() });
    h.session.reconnect().await.unwrap();
    assert!(h.words(2).is_none());
    h.session.close().await.unwrap();
});

local_test!(added_files_go_with_the_words_and_pictures_to_the_model, {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, bytes: usize| {
        let path = dir.path().join(name);
        std::fs::write(&path, vec![7u8; bytes]).unwrap();
        path
    };
    let attach = |path: &std::path::Path, media_type: &str| Attachment {
        path: path.to_string_lossy().into_owned(),
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
        media_type: media_type.into(),
        bytes: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
    };
    let (picture, reference) = (file("synth.png", 1500), file("reference.wav", 3 * 1024 * 1024 + 1));
    let h = harness(None, |_| {});
    h.observation.borrow_mut().set = Some("tab-one".into());
    h.session.start().await.unwrap();
    // Cancel as soon as submit starts, before a file read can resume on this task.
    let mut preparing = Box::pin(h.session.submit_with("stop this", None, vec![attach(&picture, "image/png")]));
    assert!(futures::poll!(preparing.as_mut()).is_pending());
    assert!(h.session.submit("overtake", None).await.unwrap_err().message().contains("busy"));
    h.session.cancel().await.unwrap();
    preparing.await.unwrap();
    assert!(h.record.calls.borrow().is_empty());
    // No connection event yet. The fresh observation detects a different tab even with the
    // same conversation key. The files cannot reach its model.
    let mut switched = Box::pin(h.session.submit_with("for tab one", None, vec![attach(&picture, "image/png")]));
    assert!(futures::poll!(switched.as_mut()).is_pending());
    h.observation.borrow_mut().set = Some("tab-two".into());
    switched.await.unwrap();
    assert!(h.record.calls.borrow().is_empty());
    assert!(h.error("open project changed"));
    h.session.submit_with("make this", None, vec![attach(&picture, "image/png"), attach(&reference, "audio/wav")]).await.unwrap();
    {
        let calls = h.record.calls.borrow();
        assert_eq!(calls[0], "pictures: synth.png image/png 1500");
        let said = format!(
            "make this\n\n[The producer added: synth.png (image/png, 2 KB) at {}; reference.wav (audio/wav, 3.0 MB) at {}]",
            picture.display(),
            reference.display()
        );
        assert!(calls[1].starts_with(&format!("{said}{OBSERVATION_MARKER}")), "{}", calls[1]);
    }
    // What can't go is refused before anything is sent, with what to do instead.
    let missing = dir.path().join("gone.png");
    let cases = [
        (attach(&missing, "image/png"), "gone.png isn't there any more; add it again."),
        (attach(&file("scan.tiff", 10), "image/tiff"), "The model sees PNG, JPEG, GIF and WebP pictures; save scan.tiff as one of those"),
        (attach(&file("huge.png", 4 * 1024 * 1024), "image/png"), "huge.png is 4.0 MB; the model takes pictures up to 3.75 MB."),
        (attach(dir.path(), "application/octet-stream"), "is a folder; add the files in it instead."),
    ];
    for (attachment, refusal) in cases {
        let error = h.session.submit_with("make this", None, vec![attachment]).await.unwrap_err();
        assert!(error.message().contains(refusal), "{}", error.message());
    }
    let big = |name: &str| attach(&file(name, 3 * 1024 * 1024), "image/png");
    let error = h.session.submit_with("make this", None, (0..7).map(|i| big(&format!("shot{i}.png"))).collect()).await.unwrap_err();
    assert!(error.message().contains("one message takes up to 20 MB of them"), "{}", error.message());
    let many = vec![attach(&reference, "audio/wav"); 11];
    assert!(h.session.submit_with("make this", None, many).await.unwrap_err().message().contains("at most 10 files"));
    // A notified switch cancels the reservation before any turn or fresh look can start.
    let turns = h.session.status().turns;
    let mut switched = Box::pin(h.session.submit_with("for tab two", None, vec![attach(&picture, "image/png")]));
    assert!(futures::poll!(switched.as_mut()).is_pending());
    h.connection(ConnectionState::Disconnected, Some(DisconnectCause::Set));
    switched.await.unwrap();
    assert_eq!(h.session.status().turns, turns);
    assert_eq!(h.record.calls.borrow().len(), 2);
    h.session.close().await.unwrap();
});
async fn saved(store: &dyn ConversationStore, place: &str, turns: u32) -> CurrentConversation {
    // Up to 2 s: a busy Windows runner writes slowly, and close waits for the save only so long.
    for _ in 0..1000 {
        if let Some(kept) = store.current(place).await.unwrap() {
            if kept.conversation.turns == Some(turns) {
                return kept;
            }
        }
        delay(2).await;
    }
    panic!("conversation was not saved");
}
// What every request carries stays small: with every one of the session's own tools on, those it sends with each
// request (not deferred behind find_tools) stay few and short. Live's side has its own ceiling (live_integration.rs).
local_test!(with_every_session_tool_on_only_a_few_go_with_every_request, {
    use kumi_agent::core::memory::{create_memory_store, MemoryStoreOptions};
    use kumi_agent::core::session::VideoDirectories;
    use kumi_agent::core::techniques::create_technique_store;
    use kumi_library::{create_library, sources::SourceOptions, LibraryOptions};
    let dir = tempfile::tempdir().unwrap();
    let text = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let library = create_library(LibraryOptions {
        daws: kumi::daw::registry::libraries(),
        dir: text("library"),
        find_sets: Some(false),
        fork: Some(false),
        sources: Some(SourceOptions { home: Some(text("home")), ..Default::default() }),
        ..Default::default()
    });
    let h = harness(None, |o| {
        o.memory = Some(create_memory_store(MemoryStoreOptions {
            projects_dir: dir.path().join("projects"),
            producer_file: dir.path().join("producer.json"),
        }));
        o.listen = true;
        o.web = true;
        o.recipes = Some(kumi_agent::create_recipe_store(dir.path().join("recipes")));
        o.watch = Some(VideoDirectories { videos_dir: text("videos"), tools_dir: text("tools") });
        o.techniques = Some(create_technique_store(dir.path().join("techniques.json")));
        o.gaps = Some(text("gaps.jsonl"));
        o.conversations = Some(create_conversation_store(dir.path()));
        o.library = Some(library.clone());
        o.jobs = Some(JobsOptions {
            worker_factory: Rc::new(|_| async { Err(RuntimeError::plain("no workers here")) }.boxed_local()),
            max: 3,
            store: None,
        });
    });
    h.session.start().await.unwrap();
    let tools = h.record.created.borrow()[0].tools.clone();
    let sent: Vec<&str> = tools.iter().filter(|tool| !tool.deferred()).map(|tool| tool.name()).collect();
    let bytes: usize = tools
        .iter()
        .filter(|tool| !tool.deferred())
        .map(|tool| tool.description().len() + serde_json::to_string(&tool.input_schema()).unwrap().len())
        .sum();
    // start_job and jobs go with every request on purpose: the model has to know it can start a job (and see the ones
    // running) without searching for it first. That's two more, and their 2 KB.
    assert_eq!(
        sent,
        ["remember", "listen", "watch_video", "search_web", "read_web", "find_sounds", "note_gap", "start_job", "jobs"],
        "a tool that goes with every request is a choice"
    );
    assert!(bytes <= 17 * 1024, "{bytes} bytes");
    let deferred: Vec<&str> = tools.iter().filter(|tool| tool.deferred()).map(|tool| tool.name()).collect();
    for name in [
        "forget",
        "save_recipe",
        "run_recipe",
        "forget_recipe",
        "search_conversations",
        "technique",
        "find_presets",
        "my_sets",
        "live_manual",
        "vst3",
    ] {
        assert!(deferred.contains(&name), "{name} waits behind find_tools: {deferred:?}");
    }
    // The checker in front of every deferred tool takes what the tool's own schema allows.
    for tool in tools.iter().filter(|tool| tool.deferred()) {
        let schema = Value::Object(tool.input_schema());
        let example = kumi_agent::kernel::schema::example(&schema).unwrap_or_else(|| panic!("no example for {}", tool.name()));
        assert_eq!(kumi_agent::kernel::schema::problem(&schema, &example), None, "{} {example}", tool.name());
    }
    h.session.close().await.unwrap();
});
// A DAW Kumi only reads (SoundCraft's, while it has no change kinds; its provider says so): nothing in the session builds
// or changes anything. No recipe or technique tools, nor their guidance; a gap is the producer's to make, and so is any
// change a job's report calls for; a request the judge could measure gets no judged rounds; /goal, /loop and a recipe run
// say why they can't; the menu leaves those out; and listen says the DAW's own words, though it's connected.
local_test!(a_daw_kumi_only_reads_hears_nothing_of_making_changes, {
    use kumi_agent::core::techniques::create_technique_store;
    let dir = tempfile::tempdir().unwrap();
    let h = harness(None, |o| {
        o.profile = kumi_types::daw::DawProfile::SOUNDCRAFT;
        o.reads_only = true;
        o.listen = true;
        o.recipes = Some(kumi_agent::create_recipe_store(dir.path().join("recipes")));
        o.techniques = Some(create_technique_store(dir.path().join("techniques.json")));
        o.gaps = Some(dir.path().join("gaps.jsonl").to_string_lossy().into_owned());
        o.jobs = Some(JobsOptions {
            worker_factory: Rc::new(|_| async { Err(RuntimeError::plain("no workers here")) }.boxed_local()),
            max: 3,
            store: None,
        });
    });
    let can = h.session.capabilities();
    assert!(can.reads_only && !can.recipes && !can.run_recipe && !can.techniques, "{can:?}");
    let fronts = kumi_agent::core::commands::Fronts::default();
    for left_out in ["/undo", "/loop", "/goal", "/recipes", "/recipe"] {
        let command = kumi_agent::core::commands::named(left_out).unwrap();
        assert!(!command.offered(&can, &fronts), "{left_out} is offered");
    }
    h.session.start().await.unwrap();
    let (listen, start_job, system) = {
        let created = h.record.created.borrow();
        let names: Vec<&str> = created[0].tools.iter().map(|tool| tool.name()).collect();
        for building in ["save_recipe", "run_recipe", "forget_recipe", "technique"] {
            assert!(!names.contains(&building), "{building}: {names:?}");
        }
        let tool = |name: &str| created[0].tools.iter().find(|tool| tool.name() == name).cloned().unwrap();
        (tool("listen"), tool("start_job"), created[0].instructions.clone())
    };
    for building in ["make_changes", "take the way round", "give it a technique", "make any change to the session yourself"] {
        assert!(!system.contains(building), "{building} in: {system}");
    }
    assert!(system.contains("Kumi reads SoundCraft but can't change it yet"), "{system}");
    assert!(system.contains("act on it only as far as the producer's request asks."), "the job guidance, ending there: {system}");
    assert!(!start_job.description().contains("only you change"), "{}", start_job.description());
    h.session.submit("fix the muddy low end", None).await.unwrap();
    let asked = h.record.calls.borrow().last().cloned().unwrap();
    assert!(!asked.contains("judged rounds"), "{asked}");
    let calls = h.record.calls.borrow().len();
    let loop_refused = || {
        let refusal = "Kumi can't change SoundCraft yet, so a loop of changes can't run there.";
        h.events.borrow().iter().filter(|e| matches!(e, SessionEvent::Notice { message } if message == refusal)).count()
    };
    for (line, times) in [("/loop", 1), ("/loop master this to -9 LUFS", 2)] {
        h.session.submit(line, None).await.unwrap();
        assert_eq!(loop_refused(), times, "{line}");
    }
    assert!(!h.notice("Nothing to pick up here"), "a bare /loop invites none where none can run");
    h.session.goal(Some("make the chorus lift")).await.unwrap();
    assert!(h.notice("Kumi can't change SoundCraft yet, so it can't work toward a goal there."));
    assert_eq!(h.record.calls.borrow().len(), calls, "neither reached the model");
    let recipe = h.session.run_recipe("anything", serde_json::Map::new()).await.unwrap();
    assert!(recipe.is_error && recipe.text.contains("can't change SoundCraft yet"), "{}", recipe.text);
    let heard = listen.execute(json!({"mix": true}).as_object().unwrap().clone(), Signal::new()).await.unwrap();
    assert_eq!((heard.is_error, heard.text.as_str()), (true, "Kumi doesn't listen in SoundCraft yet."));
    h.session.close().await.unwrap();
});
fn project(h: &Harness, id: &str) {
    let mut o = h.observation.borrow_mut();
    o.key = id.into();
    o.project = Some(ProjectRef { id: id.into(), name: id.into() });
}
local_test!(queued_conversation_write_reports_failure_and_the_next_save_can_succeed, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    project(&h, SET_A);
    h.session.start().await.unwrap();
    let id = now(&h).await.id;
    // A directory where the file should be refuses a write even when running as root.
    let blocker = dir.path().join(SET_A).join("conversations").join(format!("{id}.json"));
    std::fs::create_dir_all(&blocker).unwrap();
    h.session.submit("remember this", None).await.unwrap();
    // Export waits for the queued save and can still use the in-memory conversation.
    assert!(h.session.conversation_to_export().await.is_some());
    assert!(h.notice("couldn't save the latest conversation"));
    assert!(!h.notice(&dir.path().to_string_lossy()));
    std::fs::remove_dir(&blocker).unwrap();
    h.session.submit("this too", None).await.unwrap();
    // Let the retry finish while notices still reach the user. Shutdown carries
    // forward the first error if it starts with a failed save still in the queue.
    assert!(h.session.conversation_to_export().await.is_some());
    assert_eq!(store.current(SET_A).await.unwrap().unwrap().conversation.turns, Some(2));
    h.session.close().await.unwrap();
});
local_test!(saved_conversation_restart_new_and_explicit_resume, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    let one = harness(None, |o| o.conversations = Some(store.clone()));
    project(&one, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    one.session.start().await.unwrap();
    one.session.submit("remember 42", None).await.unwrap();
    one.session.close().await.unwrap();
    let kept = saved(store.as_ref(), "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", 1).await;
    assert_eq!(kept.conversation.turns, Some(1));
    let two = harness(None, |o| o.conversations = Some(store.clone()));
    project(&two, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    two.session.start().await.unwrap();
    assert_eq!(two.words(0).unwrap(), ["remember 42"]);
    assert!(two.events.borrow().iter().any(|e| matches!(e,SessionEvent::Resumed{lines,..}if lines[0].text=="remember 42")));
    two.session.new_conversation().await.unwrap();
    assert_eq!(two.record.integration_closes.get(), 0);
    assert!(two.words(1).is_none());
    assert!(two.notice("The last one is kept"));
    two.session.submit("a new idea", None).await.unwrap();
    // The kept conversation already has a turn, so waiting for one says nothing about the new one:
    // wait until both are listed (up to 2 s; a busy Windows runner writes slowly).
    let mut listed = vec![];
    for _ in 0..1000 {
        listed = two.session.conversations().await.unwrap();
        if listed.len() == 2 {
            break;
        }
        delay(2).await;
    }
    assert_eq!(listed.len(), 2);
    let original = listed.iter().find(|r| r.first == "remember 42").unwrap();
    assert!(two.session.resume_conversation(&original.id).await.unwrap());
    assert_eq!(two.words(2).unwrap(), ["remember 42"]);
    assert!(two.events.borrow().iter().any(|e| matches!(e, SessionEvent::Resumed { chosen: Some(true), .. })));
    two.session.close().await.unwrap();
    let mut current = None;
    for _ in 0..1000 {
        current = store.current("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").await.unwrap().map(|kept| kept.id);
        if current.as_deref() == Some(original.id.as_str()) {
            break;
        }
        delay(2).await;
    }
    assert_eq!(current.as_deref(), Some(original.id.as_str()));
});
local_test!(unsaved_conversation_moves_with_first_save, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    h.session.start().await.unwrap();
    h.session.submit("sketch a progression", None).await.unwrap();
    saved(store.as_ref(), "unsaved", 1).await;
    h.observation.borrow_mut().project = Some(ProjectRef { id: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(), name: "Sketch".into() });
    h.session.submit("now add drums", None).await.unwrap();
    h.session.close().await.unwrap();
    assert!(store.list("unsaved").await.unwrap().is_empty());
    let kept = store.current("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb").await.unwrap().unwrap();
    assert_eq!(
        kept.conversation.checkpoint.messages.iter().map(|v| v["content"].as_str().unwrap()).collect::<Vec<_>>(),
        ["sketch a progression", "now add drums"]
    );
});
local_test!(a_conversations_log_follows_its_requests_answers_and_saves_and_moves_with_it, {
    use kumi_agent::core::session_log::{LogLine, SessionLog};
    const SET: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    let redact: Rc<dyn Fn(&str) -> String> = Rc::new(|text: &str| text.replace("sk-live-0123456789abcdef", "[redacted]"));
    let log = SessionLog::new(dir.path(), kumi_types::place::Places::LIVE, redact);
    let h = harness(None, |o| {
        o.conversations = Some(store.clone());
        o.on_event = SessionLog::tee(&log, o.on_event.clone());
        o.log = Some(log.clone());
    });
    h.session.start().await.unwrap();
    h.session.submit("sketch a progression with sk-live-0123456789abcdef", None).await.unwrap();
    saved(store.as_ref(), "unsaved", 1).await;
    // The Set is saved: the conversation goes to its place, and its log with it.
    h.observation.borrow_mut().project = Some(ProjectRef { id: SET.into(), name: "Sketch".into() });
    h.session.submit("now add drums", None).await.unwrap();
    h.session.close().await.unwrap();
    let id = store.current(SET).await.unwrap().unwrap().id;
    assert!(!dir.path().join("unsaved").join("conversations").join(format!("{id}.jsonl")).exists());
    let read = store.log(SET, &id).await.expect("its log, beside it");
    assert_eq!((read.header.id.as_str(), read.header.before), (id.as_str(), 0));
    let requests: Vec<&str> = read
        .lines
        .iter()
        .filter_map(|line| match line {
            LogLine::Request(request) => Some(request.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(requests, ["sketch a progression with [redacted]", "now add drums"]);
    // Each answer's words as one event, its end, and what it settled; each save of the checkpoint; then the close.
    let events: Vec<Value> = read
        .lines
        .iter()
        .filter_map(|line| match line {
            LogLine::Event { event, .. } => Some(serde_json::to_value(event).unwrap()),
            _ => None,
        })
        .collect();
    assert_eq!(events.iter().filter(|event| **event == json!({"type":"text","text":"answer"})).count(), 2);
    assert_eq!(events.iter().filter(|event| event["type"] == "turn-complete").count(), 2);
    assert_eq!(events.last(), Some(&json!({"type":"state","state":"closed"})));
    let said: Vec<&Value> = read
        .lines
        .iter()
        .filter_map(|line| match line {
            LogLine::Message { message, .. } => Some(&message["content"]),
            _ => None,
        })
        .collect();
    assert_eq!(said, [&json!("sketch a progression with [redacted]"), &json!("now add drums")]);
    let saves: Vec<u32> = read
        .lines
        .iter()
        .filter_map(|line| match line {
            LogLine::Saved { turns, .. } => Some(*turns),
            _ => None,
        })
        .collect();
    assert_eq!(saves, [1, 2]);
    // Each request comes before its answer.
    let order: Vec<usize> = read
        .lines
        .iter()
        .enumerate()
        .filter(|(_, line)| matches!(line, LogLine::Request(_) | LogLine::Event { event: SessionEvent::TurnComplete { .. }, .. }))
        .map(|(n, _)| n)
        .collect();
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]) && order.len() == 4, "{order:?}");
    assert!(matches!(read.lines[order[0]], LogLine::Request(_)) && matches!(read.lines[order[2]], LogLine::Request(_)));
});
local_test!(a_steered_conversation_keeps_its_log_when_its_taken_up_again, {
    use kumi_agent::core::session_log::SessionLog;
    const SET: &str = "dddddddddddddddddddddddddddddddd";
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    let logged = |o: &mut SessionOptions| {
        let log = SessionLog::new(dir.path(), kumi_types::place::Places::LIVE, Rc::new(|text: &str| text.to_owned()));
        o.conversations = Some(store.clone());
        o.on_event = SessionLog::tee(&log, o.on_event.clone());
        o.log = Some(log);
    };
    // The producer steers the answer to their one request.
    let held = Rc::new(RefCell::new(None::<Session>));
    let active = held.clone();
    let run: Run = Rc::new(move |_, _, emit| {
        let session = active.borrow().clone().unwrap();
        async move {
            assert!(session.steer("and keep the sub mono"));
            emit(KernelEvent::Text { text: "Widened it, the sub mono.".into() })?;
            Ok(complete())
        }
        .boxed_local()
    });
    let one = harness(Some(run), logged);
    *held.borrow_mut() = Some(one.session.clone());
    project(&one, SET);
    one.session.start().await.unwrap();
    one.session.submit("make the bass wider", None).await.unwrap();
    one.session.close().await.unwrap();
    // Kept as two turns, one for each of the producer's lines, where its log saw one request.
    let kept = saved(store.as_ref(), SET, 2).await;
    let before = store.log(SET, &kept.id).await.expect("its log");
    // Taken up again as it was kept: its log goes on, all it held still in it.
    let two = harness(None, logged);
    project(&two, SET);
    two.session.start().await.unwrap();
    two.session.close().await.unwrap();
    let after = store.log(SET, &kept.id).await.expect("its log");
    assert_eq!(after.header, before.header);
    assert_eq!(after.lines[..before.lines.len()], before.lines[..]);
});
local_test!(a_conversation_taken_up_with_its_log_shows_its_requests_again_and_one_its_log_is_behind_its_words, {
    use kumi_agent::core::session_log::{LogLine, SessionLog};
    const SET: &str = "cccccccccccccccccccccccccccccccc";
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    let logged = |o: &mut SessionOptions| {
        let log = SessionLog::new(dir.path(), kumi_types::place::Places::LIVE, Rc::new(|text: &str| text.to_owned()));
        o.conversations = Some(store.clone());
        o.on_event = SessionLog::tee(&log, o.on_event.clone());
        o.log = Some(log);
    };
    let replayed = |h: &Harness| {
        h.events.borrow().iter().find_map(|event| match event {
            SessionEvent::Resumed { replay, lines, .. } => Some((replay.clone(), lines.len())),
            _ => None,
        })
    };
    let one = harness(None, logged);
    project(&one, SET);
    one.session.start().await.unwrap();
    one.session.submit("make the bass wider", None).await.unwrap();
    one.session.submit("and darker", None).await.unwrap();
    one.session.close().await.unwrap();
    saved(store.as_ref(), SET, 2).await;
    // Taken up again: both requests come back as they happened, each answer's words with them.
    let two = harness(None, logged);
    project(&two, SET);
    two.session.start().await.unwrap();
    let (replay, _) = replayed(&two).expect("taken up");
    let replay = replay.expect("its log, shown again");
    let asked: Vec<&str> = replay
        .lines
        .iter()
        .filter_map(|line| match line {
            LogLine::Request(request) => Some(request.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(asked, ["make the bass wider", "and darker"]);
    let answered = replay
        .lines
        .iter()
        .filter(|line| matches!(line, LogLine::Event { event: SessionEvent::Kernel(KernelEvent::Text { text }), .. } if text == "answer"))
        .count();
    assert_eq!((answered, replay.before), (2, 0));
    two.session.close().await.unwrap();
    // An earlier Kumi carried it on since, without the log: its words come back instead, as before there were logs.
    let mut kept = store.current(SET).await.unwrap().unwrap();
    kept.conversation.checkpoint.messages.push(json!({"role":"user","content":"and wider, from 1.24"}));
    kept.conversation.saved_at += 60_000;
    store.save(SET, &kept.id, &kept.conversation).await.unwrap();
    let three = harness(None, logged);
    project(&three, SET);
    three.session.start().await.unwrap();
    let (replay, lines) = replayed(&three).expect("taken up");
    assert!(replay.is_none() && lines == 3, "{replay:?}");
    three.session.close().await.unwrap();
});
local_test!(unreadable_kept_history_is_shown_and_retained, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store
        .save(
            "cccccccccccccccccccccccccccccccc",
            "old001",
            &SavedConversation {
                saved_at: 1,
                checkpoint: KernelCheckpoint {
                    version: 1,
                    messages: vec![json!({"role":"user","content":"from another model"}), json!({"role":"assistant","content":"sure"})],
                    origin: None,
                    tools: None,
                },
                changes: None,
                first: None,
                turns: None,
            },
        )
        .await
        .unwrap();
    let h = harness(None, |o| {
        o.conversations = Some(store.clone());
        let original = o.kernel_factory.clone();
        o.kernel_factory = Rc::new(move |options| {
            let original = original.clone();
            async move {
                if options.checkpoint.is_some() {
                    Err(RuntimeError::plain("Unsupported checkpoint version."))
                } else {
                    original(options).await
                }
            }
            .boxed_local()
        });
    });
    project(&h, "cccccccccccccccccccccccccccccccc");
    h.session.start().await.unwrap();
    assert!(h.events.borrow().iter().any(|e|matches!(e,SessionEvent::Resumed{unreadable:Some(true),lines,..}if lines.iter().map(|l|l.text.as_str()).collect::<Vec<_>>()==["from another model","sure"])));
    assert!(h.notice("couldn't continue that conversation"));
    assert_eq!(store.list("cccccccccccccccccccccccccccccccc").await.unwrap().len(), 1);
    h.session.close().await.unwrap();
});
fn change(id: &str, state: &str, at: i64) -> ChangeRecord {
    serde_json::from_value(
        json!({"id":id,"family":"tempo","title":"Tempo 120 → 124 BPM","state":state,"at":at,"clip":{"length":4,"notes":[]}}),
    )
    .unwrap()
}
local_test!(a_change_shown_again_can_be_undone_only_in_the_session_that_made_it, {
    use kumi_agent::core::session_log::{LogLine, SessionLog};
    const E: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    const F: &str = "ffffffffffffffffffffffffffffffff";
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    let logged = |o: &mut SessionOptions| {
        let log = SessionLog::new(dir.path(), kumi_types::place::Places::LIVE, Rc::new(|text: &str| text.to_owned()));
        o.conversations = Some(store.clone());
        o.on_event = SessionLog::tee(&log, o.on_event.clone());
        o.log = Some(log);
    };
    // The changes the last conversation taken up shows again.
    let replayed = |h: &Harness| -> Vec<ChangeRecord> {
        let events = h.events.borrow();
        let replay = events.iter().rev().find_map(|event| match event {
            SessionEvent::Resumed { replay: Some(replay), .. } => Some(replay.clone()),
            _ => None,
        });
        let lines = replay.expect("a conversation shown again").lines;
        lines
            .into_iter()
            .filter_map(|line| match line {
                LogLine::Event { event: SessionEvent::Change { change }, .. } => Some(change),
                _ => None,
            })
            .collect()
    };
    let log = SessionLog::new(dir.path(), kumi_types::place::Places::LIVE, Rc::new(|text: &str| text.to_owned()));
    let one = harness(None, |o| {
        o.conversations = Some(store.clone());
        o.on_event = SessionLog::tee(&log, o.on_event.clone());
        o.log = Some(log.clone());
    });
    project(&one, E);
    one.session.start().await.unwrap();
    // A change, as the app has one from the integration: the session watches it, and the screen is told (through the
    // log in front of it).
    one.session.watch(WatchEvent::Change(change("c1", "applied", 1)));
    log.event(&SessionEvent::Change { change: change("c1", "applied", 1) });
    one.session.submit("turn bass down", None).await.unwrap();
    saved(store.as_ref(), E, 1).await;
    project(&one, F);
    one.session.submit("hello F", None).await.unwrap();
    saved(store.as_ref(), F, 1).await;
    // Back to it in the session that made the change: its record still works, as HISTORY has it.
    project(&one, E);
    one.session.submit("back to E", None).await.unwrap();
    let again = replayed(&one);
    assert_eq!(again.iter().map(|c| (c.id.as_str(), c.state)).collect::<Vec<_>>(), [("c1", ChangeState::Applied)]);
    one.session.close().await.unwrap();
    // Taken up by a new session, it can't be undone, and says why.
    let two = harness(None, logged);
    project(&two, E);
    two.session.start().await.unwrap();
    let earlier = replayed(&two);
    assert_eq!(earlier.len(), 1, "{earlier:?}");
    assert_eq!(earlier[0].state, ChangeState::Expired);
    assert!(earlier[0].id.ends_with(":c1"), "{}", earlier[0].id);
    assert_eq!(earlier[0].note.as_deref(), Some("From an earlier session, so Kumi can't undo it now."));
    two.session.close().await.unwrap();
});
/// A session that keeps its conversations, with their logs, in `dir`, whose answer to each request makes the changes
/// `made` gives for its words. A change is told as the app tells one from the integration (the session watches it, and
/// the screen hears of it through the log in front of it), and so is an undo of one.
fn takes_back(
    dir: &std::path::Path,
    made: fn(&str) -> Vec<ChangeRecord>,
) -> (Harness, Rc<kumi_agent::core::conversations::FileConversationStore>) {
    use kumi_agent::core::session_log::SessionLog;
    let store = create_conversation_store(dir);
    let log = SessionLog::new(dir, kumi_types::place::Places::LIVE, Rc::new(|text: &str| text.to_owned()));
    let holder: Rc<RefCell<Option<Rc<dyn Fn(ChangeRecord)>>>> = Rc::default();
    let tell = holder.clone();
    let run: Run = Rc::new(move |input, _, emit| {
        let tell = tell.borrow().clone().unwrap();
        async move {
            for change in made(input.split(OBSERVATION_MARKER).next().unwrap()) {
                tell(change);
            }
            emit(KernelEvent::Text { text: "Done.".into() })?;
            Ok(complete())
        }
        .boxed_local()
    });
    let h = harness(Some(run), |o| {
        o.conversations = Some(store.clone());
        o.on_event = SessionLog::tee(&log, o.on_event.clone());
        o.log = Some(log.clone());
    });
    let (session, record) = (h.session.clone(), h.record.clone());
    let told: Rc<dyn Fn(ChangeRecord)> = Rc::new(move |change: ChangeRecord| {
        if change.state == ChangeState::Applied {
            record.made.borrow_mut().push(change.clone());
        }
        session.watch(WatchEvent::Change(change.clone()));
        log.event(&SessionEvent::Change { change });
    });
    *holder.borrow_mut() = Some(told.clone());
    *h.record.on_change.borrow_mut() = Some(told);
    (h, store)
}
fn asked_in(lines: &[kumi_agent::core::session_log::LogLine]) -> Vec<String> {
    lines
        .iter()
        .filter_map(|line| match line {
            kumi_agent::core::session_log::LogLine::Request(request) => Some(request.text.clone()),
            _ => None,
        })
        .collect()
}
local_test!(taking_requests_back_undoes_their_changes_newest_first_and_carries_on_from_before_them, {
    use kumi_agent::core::session_log::LogLine;
    const SET: &str = "abababababababababababababababab";
    let dir = tempfile::tempdir().unwrap();
    let (h, store) = takes_back(dir.path(), |asked| match asked {
        "make the bass wider" => vec![change("c1", "applied", 1)],
        "and darker" => vec![change("c2", "applied", 2), change("c3", "applied", 3)],
        _ => vec![],
    });
    project(&h, SET);
    h.session.start().await.unwrap();
    for asked in ["make the bass wider", "and darker", "and brighter"] {
        h.session.submit(asked, None).await.unwrap();
    }
    saved(store.as_ref(), SET, 3).await;
    // Newest first, each with its changes as HISTORY has them.
    let plan = h.session.take_back_plan().await.unwrap();
    let listed: Vec<(&str, usize)> = plan.iter().map(|asked| (asked.words.as_str(), asked.changes.len())).collect();
    assert_eq!(listed, [("and brighter", 0), ("and darker", 2), ("make the bass wider", 1)]);
    assert!(plan[1].changes.iter().all(|change| change.state == ChangeState::Applied));
    // Taken back to just before "and darker": its changes and every later request's, newest first.
    let taken = h.session.take_back(plan[1].at).await.unwrap();
    assert_eq!((taken.requests, taken.words.as_deref(), taken.failed.is_none()), (2, Some("and darker"), true));
    assert_eq!(taken.undone.iter().map(|change| change.id.as_str()).collect::<Vec<_>>(), ["c3", "c2"]);
    assert_eq!(*h.record.undone.borrow(), ["c3", "c2"]);
    // The screen is told, with the conversation as it now stands.
    let told = h.events.borrow().iter().rev().find_map(|event| match event {
        SessionEvent::TakenBack { requests, replay } => Some((*requests, replay.clone())),
        _ => None,
    });
    let (requests, replay) = told.expect("the screen is told");
    assert_eq!((requests, asked_in(&replay.expect("what stands").lines)), (2, vec!["make the bass wider".to_string()]));
    // The model carries on from before them: the next answer's kernel has the first request alone.
    h.session.submit("a bit wider still", None).await.unwrap();
    let last = h.record.created.borrow().len() - 1;
    assert_eq!(h.words(last).unwrap(), ["make the bass wider"]);
    h.session.close().await.unwrap();
    // What's kept is what stands; the log keeps what was taken back too, marked.
    let kept = saved(store.as_ref(), SET, 2).await;
    let words: Vec<&str> = kept.conversation.checkpoint.messages.iter().map(|message| message["content"].as_str().unwrap()).collect();
    assert_eq!(words, ["make the bass wider", "a bit wider still"]);
    let read = store.log(SET, &kept.id).await.expect("its log");
    assert_eq!(asked_in(&read.lines), ["make the bass wider", "and darker", "and brighter", "a bit wider still"]);
    assert!(read.lines.iter().any(|line| matches!(line, LogLine::TakenBack { to, .. } if *to == plan[1].at)));
});
local_test!(taking_requests_back_stops_at_the_first_undo_that_fails, {
    const SET: &str = "acacacacacacacacacacacacacacacac";
    let dir = tempfile::tempdir().unwrap();
    let (h, store) = takes_back(dir.path(), |asked| match asked {
        "make the bass wider" => vec![change("c1", "applied", 1)],
        "and darker" => vec![change("c2", "applied", 2)],
        _ => vec![],
    });
    project(&h, SET);
    h.session.start().await.unwrap();
    for asked in ["make the bass wider", "and darker"] {
        h.session.submit(asked, None).await.unwrap();
    }
    saved(store.as_ref(), SET, 2).await;
    // The producer moved what the first request changed since: Kumi can't undo that one.
    h.record.kept.borrow_mut().push("c1".into());
    let plan = h.session.take_back_plan().await.unwrap();
    let taken = h.session.take_back(plan[1].at).await.unwrap();
    // "and darker" went with its change; the first request stays, with the change Kumi couldn't undo, which says why.
    assert_eq!((taken.requests, taken.words.as_deref()), (1, Some("and darker")));
    assert_eq!(taken.undone.iter().map(|change| change.id.as_str()).collect::<Vec<_>>(), ["c2"]);
    let failed = taken.failed.expect("the undo that failed");
    assert_eq!((failed.id.as_str(), failed.state, failed.note.is_some()), ("c1", ChangeState::Kept, true));
    let left = h.session.take_back_plan().await.unwrap();
    assert_eq!(left.iter().map(|asked| asked.words.as_str()).collect::<Vec<_>>(), ["make the bass wider"]);
    // A request already taken back can't be again.
    let stale = h.session.take_back(plan[0].at).await.unwrap_err();
    assert!(stale.message().contains("isn't in this conversation any more"), "{}", stale.message());
    h.session.close().await.unwrap();
});
local_test!(a_change_from_an_earlier_session_stays_as_it_is_when_its_request_is_taken_back, {
    const SET: &str = "adadadadadadadadadadadadadadadad";
    let dir = tempfile::tempdir().unwrap();
    let (one, store) = takes_back(dir.path(), |asked| match asked {
        "make the bass wider" => vec![change("c1", "applied", 1)],
        _ => vec![],
    });
    project(&one, SET);
    one.session.start().await.unwrap();
    one.session.submit("make the bass wider", None).await.unwrap();
    one.session.close().await.unwrap();
    saved(store.as_ref(), SET, 1).await;
    // In the next session it's from an earlier one: listed as Kumi can't undo it, and nothing's asked of the DAW.
    let (two, _) = takes_back(dir.path(), |_| vec![]);
    project(&two, SET);
    two.session.start().await.unwrap();
    let plan = two.session.take_back_plan().await.unwrap();
    assert_eq!(plan[0].changes.iter().map(|change| change.state).collect::<Vec<_>>(), [ChangeState::Expired]);
    let taken = two.session.take_back(plan[0].at).await.unwrap();
    assert_eq!((taken.requests, taken.undone.len(), taken.failed.is_none()), (1, 0, true));
    assert!(two.record.undone.borrow().is_empty());
    two.session.close().await.unwrap();
});
local_test!(a_conversation_taken_back_to_nothing_isnt_kept_and_comes_back_as_what_came_after, {
    const SET: &str = "aeaeaeaeaeaeaeaeaeaeaeaeaeaeaeae";
    let dir = tempfile::tempdir().unwrap();
    let (one, store) = takes_back(dir.path(), |_| vec![]);
    project(&one, SET);
    one.session.start().await.unwrap();
    one.session.submit("make the bass wider", None).await.unwrap();
    saved(store.as_ref(), SET, 1).await;
    // Its only request taken back: nothing of it is kept, as a conversation never kept.
    let plan = one.session.take_back_plan().await.unwrap();
    assert_eq!(one.session.take_back(plan[0].at).await.unwrap().requests, 1);
    assert!(store.current(SET).await.unwrap().is_none());
    // The next request keeps it again, with a log from there.
    one.session.submit("sketch a groove", None).await.unwrap();
    let kept = saved(store.as_ref(), SET, 1).await;
    one.session.close().await.unwrap();
    assert_eq!(asked_in(&store.log(SET, &kept.id).await.expect("its log").lines), ["sketch a groove"]);
    // Taken up after a restart, it carries on with that alone.
    let (two, _) = takes_back(dir.path(), |_| vec![]);
    project(&two, SET);
    two.session.start().await.unwrap();
    assert_eq!(two.words(0).unwrap(), ["sketch a groove"]);
    two.session.close().await.unwrap();
});
local_test!(a_conversation_taken_up_after_a_restart_and_taken_back_to_nothing_keeps_nothing_of_it_in_its_next_log, {
    use kumi_agent::core::session_log::LogLine;
    const SET: &str = "afafafafafafafafafafafafafafafaf";
    let dir = tempfile::tempdir().unwrap();
    let (one, store) = takes_back(dir.path(), |_| vec![]);
    project(&one, SET);
    one.session.start().await.unwrap();
    one.session.submit("make the bass wider", None).await.unwrap();
    saved(store.as_ref(), SET, 1).await;
    one.session.close().await.unwrap();
    // Taken up after a restart (its log goes on from what was kept), then its only request is taken back.
    let (two, store) = takes_back(dir.path(), |_| vec![]);
    project(&two, SET);
    two.session.start().await.unwrap();
    assert_eq!(two.words(0).unwrap(), ["make the bass wider"]);
    let plan = two.session.take_back_plan().await.unwrap();
    assert_eq!(two.session.take_back(plan[0].at).await.unwrap().requests, 1);
    assert!(store.current(SET).await.unwrap().is_none());
    // The next request's log begins with it, with nothing of the request taken back.
    two.session.submit("sketch a groove", None).await.unwrap();
    let kept = saved(store.as_ref(), SET, 1).await;
    two.session.close().await.unwrap();
    let log = store.log(SET, &kept.id).await.expect("its log");
    let said: Vec<String> = log
        .lines
        .iter()
        .filter_map(|line| match line {
            LogLine::Message { message, .. } => Some(message.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!((log.header.before, asked_in(&log.lines)), (0, vec!["sketch a groove".to_owned()]));
    assert!(said.iter().all(|message| !message.contains("make the bass wider")), "{said:?}");
    // Taken up again after another restart, it shows that alone.
    let (three, _) = takes_back(dir.path(), |_| vec![]);
    project(&three, SET);
    three.session.start().await.unwrap();
    let shown: Vec<String> = three
        .events
        .borrow()
        .iter()
        .find_map(|e| match e {
            SessionEvent::Resumed { lines, .. } => Some(lines.iter().map(|line| line.text.clone()).collect()),
            _ => None,
        })
        .expect("taken up");
    assert_eq!(shown.first().map(String::as_str), Some("sketch a groove"), "{shown:?}");
    assert!(shown.iter().all(|line| !line.contains("make the bass wider")), "{shown:?}");
    three.session.close().await.unwrap();
});
local_test!(a_copy_from_before_a_request_carries_on_from_there_and_leaves_the_original_and_the_daw_as_they_are, {
    const SET: &str = "a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2";
    let dir = tempfile::tempdir().unwrap();
    let (h, store) = takes_back(dir.path(), |asked| match asked {
        "make the bass wider" => vec![change("c1", "applied", 1)],
        "and darker" => vec![change("c2", "applied", 2)],
        _ => vec![],
    });
    project(&h, SET);
    h.session.start().await.unwrap();
    for asked in ["make the bass wider", "and darker", "and brighter"] {
        h.session.submit(asked, None).await.unwrap();
    }
    let original = saved(store.as_ref(), SET, 3).await;
    // Newest first: "and darker" is the second.
    let plan = h.session.take_back_plan().await.unwrap();
    assert_eq!(plan[1].words, "and darker");
    let copy = h.session.fork_conversation_before(None, plan[1].at).await.unwrap().expect("a copy");
    assert_ne!(copy, original.id);
    // Nothing in the DAW was undone.
    assert!(h.record.undone.borrow().is_empty());
    // The screen is shown the copy as it stands, the first request alone, and told what happened.
    let forked = h.events.borrow().iter().find_map(|e| match e {
        SessionEvent::Forked { from, replay } => Some((from.clone(), replay.clone())),
        _ => None,
    });
    let (from, replay) = forked.expect("the copy shown");
    assert_eq!((from, asked_in(&replay.expect("its replay").lines)), (original.id.clone(), vec!["make the bass wider".to_string()]));
    assert!(h.notice("Carrying on in a copy from before “and darker”"));
    // The copy is kept as the conversation stood then: one request, and its change alone.
    let kept = store.load(SET, &copy).await.unwrap().expect("the copy kept");
    assert_eq!(kept.turns, Some(1));
    let ids: Vec<&str> = kept.changes.iter().flatten().map(|change| change.id.as_str()).collect();
    assert_eq!(ids, ["c1"]);
    // The next request carries on from the first request's messages, in the copy.
    h.session.submit("make it wider still", None).await.unwrap();
    let last = h.record.created.borrow().len() - 1;
    assert_eq!(h.words(last).unwrap(), ["make the bass wider"]);
    let mut kept = None;
    for _ in 0..1000 {
        kept = store.load(SET, &copy).await.unwrap().filter(|kept| kept.turns == Some(2));
        if kept.is_some() {
            break;
        }
        delay(2).await;
    }
    assert!(kept.is_some(), "the copy's next request kept");
    h.session.close().await.unwrap();
    assert_eq!(asked_in(&store.log(SET, &copy).await.expect("its log").lines), ["make the bass wider", "make it wider still"]);
    // The original stays as it was.
    assert_eq!(
        asked_in(&store.log(SET, &original.id).await.expect("its log").lines),
        ["make the bass wider", "and darker", "and brighter"]
    );
    assert_eq!(store.load(SET, &original.id).await.unwrap().expect("the original").turns, Some(3));
});
local_test!(earlier_process_changes_expire_without_pictures_and_same_process_keeps_undo, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    let one = harness(None, |o| o.conversations = Some(store.clone()));
    project(&one, "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee");
    one.session.start().await.unwrap();
    one.session.watch(WatchEvent::Change(change("c1", "applied", 1)));
    one.session.watch(WatchEvent::Change(change("c2", "undone", 2)));
    one.session.submit("turn bass down", None).await.unwrap();
    saved(store.as_ref(), "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee", 1).await;
    project(&one, "ffffffffffffffffffffffffffffffff");
    one.session.submit("hello F", None).await.unwrap();
    saved(store.as_ref(), "ffffffffffffffffffffffffffffffff", 1).await;
    project(&one, "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee");
    one.session.submit("back to E", None).await.unwrap();
    assert!(one.events.borrow().iter().any(|e| matches!(e,SessionEvent::Resumed{lines,changes:None,..}if lines[0].text=="turn bass down")));
    one.session.close().await.unwrap();
    let two = harness(None, |o| o.conversations = Some(store.clone()));
    project(&two, "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee");
    two.session.start().await.unwrap();
    let events = two.events.borrow();
    let changes = events
        .iter()
        .find_map(|e| match e {
            SessionEvent::Resumed { changes: Some(c), .. } => Some(c),
            _ => None,
        })
        .unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].state, ChangeState::Expired);
    assert_eq!(changes[1].state, ChangeState::Undone);
    assert!(changes.iter().all(|c| c.id.contains(':') && c.clip.is_none()));
    drop(events);
    two.session.close().await.unwrap();
});
local_test!(settled_history_is_recovered_after_uncooperative_work, {
    let n = Rc::new(Cell::new(0));
    let h = harness(
        Some(Rc::new(move |_, _, _| {
            n.set(n.get() + 1);
            let hang = n.get() == 2;
            async move {
                if hang {
                    futures::future::pending::<()>().await;
                }
                Ok(complete())
            }
            .boxed_local()
        })),
        |_| {},
    );
    h.session.start().await.unwrap();
    h.session.submit("finished", None).await.unwrap();
    let running = spawned(&h.session, "unfinished");
    settle().await;
    h.session.cancel().await.unwrap();
    running.await.unwrap().unwrap();
    h.session.submit("next", None).await.unwrap();
    assert_eq!(h.words(1).unwrap(), ["finished"]);
    h.session.close().await.unwrap();
});
local_test!(memory_instructions_tools_and_forgetting, {
    use kumi_agent::core::memory::{create_memory_store, MemoryStoreOptions};
    let dir = tempfile::tempdir().unwrap();
    let store = create_memory_store(MemoryStoreOptions {
        projects_dir: dir.path().join("projects"),
        producer_file: dir.path().join("producer.json"),
    });
    store
        .save(MemoryScope::Producer, None, &[MemoryNote { id: "p1".into(), text: "Prefers short reverbs".into(), at: 1, pinned: false }])
        .await
        .unwrap();
    let h = harness(None, |o| o.memory = Some(store.clone()));
    h.session.start().await.unwrap();
    let tools = {
        let created = h.record.created.borrow();
        assert!(created[0].instructions.contains("[p1] Prefers short reverbs"));
        created[0].tools.clone()
    };
    assert_eq!(tools.iter().map(|t| t.name()).collect::<Vec<_>>(), ["remember", "forget", "vst3"]);
    tools[0]
        .execute(json!({"note":"The Reese is the main bass","about":"producer"}).as_object().unwrap().clone(), Signal::new())
        .await
        .unwrap();
    assert_eq!(h.session.memory().await.unwrap().unwrap().memory.producer.len(), 2);
    assert_eq!(h.session.forget("p1").await.unwrap().unwrap().text, "Prefers short reverbs");
    h.session.close().await.unwrap();
});

// A conversation keeps the system text it began with when its kernel is made again (a stopped answer, another model
// or effort), so the provider's cache of it still holds: a note the model keeps meanwhile is in the conversation already.
// The producer changing what it holds (forgetting a note in /memory) makes the next kernel read it again.
local_test!(a_rebuilt_kernel_keeps_the_conversations_system_text_until_the_producer_changes_it, {
    use kumi_agent::core::memory::{create_memory_store, MemoryStoreOptions};
    let dir = tempfile::tempdir().unwrap();
    let store = create_memory_store(MemoryStoreOptions {
        projects_dir: dir.path().join("projects"),
        producer_file: dir.path().join("producer.json"),
    });
    store
        .save(MemoryScope::Producer, None, &[MemoryNote { id: "p1".into(), text: "Prefers short reverbs".into(), at: 1, pinned: false }])
        .await
        .unwrap();
    // The second answer hangs until it's stopped; the others finish.
    let answers = Rc::new(Cell::new(0));
    let run: Run = Rc::new(move |_, _, _| {
        answers.set(answers.get() + 1);
        let hang = answers.get() == 2;
        async move {
            if hang {
                futures::future::pending::<()>().await;
            }
            Ok(complete())
        }
        .boxed_local()
    });
    let h = harness(Some(run), |o| o.memory = Some(store.clone()));
    h.session.start().await.unwrap();
    h.session.submit("hello", None).await.unwrap();
    let first = h.record.created.borrow()[0].instructions.clone();
    assert!(first.contains("[p1] Prefers short reverbs"));
    let remember = h.record.created.borrow()[0].tools[0].clone();
    remember
        .execute(json!({"note":"The Reese is the main bass","about":"producer"}).as_object().unwrap().clone(), Signal::new())
        .await
        .unwrap();
    // An answer stopped before it settled: the next kernel is made again, with the same system text.
    let running = spawned(&h.session, "make it wider");
    settle().await;
    h.session.cancel().await.unwrap();
    running.await.unwrap().unwrap();
    h.session.submit("again", None).await.unwrap();
    assert!(h.notice("Cancelled work was discarded; the conversation continues from before it."));
    // Another model or effort: made again, the same.
    h.session.reconfigure().await.unwrap();
    h.session.refresh().await.unwrap();
    let made: Vec<String> = h.record.created.borrow().iter().map(|options| options.instructions.clone()).collect();
    assert!(made.len() >= 3, "{}", made.len());
    assert!(made.iter().all(|text| *text == first), "the same system text every time it was made");
    // The producer forgets a note: the next kernel reads what Kumi keeps again, the model's note with it.
    h.session.forget("p1").await.unwrap();
    h.session.reconfigure().await.unwrap();
    h.session.refresh().await.unwrap();
    let last = h.record.created.borrow().last().unwrap().instructions.clone();
    assert!(!last.contains("Prefers short reverbs") && last.contains("The Reese is the main bass"), "{last}");
    // The DAW's reads come (it was away, and answers now): the script of reads is offered, and the text says when to
    // write one, though the conversation and the DAW's own instructions are what they were. They go again: so does it.
    let script = |h: &Harness| {
        let created = h.record.created.borrow();
        let last = created.last().unwrap();
        (last.tools.iter().any(|tool| tool.name() == "read_with_code"), last.instructions.contains("read_with_code"))
    };
    assert_eq!(script(&h), (false, false));
    h.observation.borrow_mut().tools = vec![Rc::new(ReadsTheDaw)];
    h.session.reconfigure().await.unwrap();
    h.session.refresh().await.unwrap();
    assert_eq!(script(&h), (true, true));
    h.observation.borrow_mut().tools = vec![];
    h.session.reconfigure().await.unwrap();
    h.session.refresh().await.unwrap();
    assert_eq!(script(&h), (false, false));
    h.session.close().await.unwrap();
});
/// One of a DAW's reads.
struct ReadsTheDaw;
#[async_trait(?Send)]
impl KernelTool for ReadsTheDaw {
    fn name(&self) -> &str {
        "read_tracks"
    }
    fn description(&self) -> &str {
        "Reads the tracks."
    }
    fn input_schema(&self) -> JsonObject {
        json!({"type":"object"}).as_object().unwrap().clone()
    }
    fn reach(&self) -> Reach {
        Reach::DawRead
    }
    fn only_reads(&self) -> bool {
        true
    }
    async fn execute(&self, _: JsonObject, _: Signal) -> Result<ToolResult, RuntimeError> {
        Ok(ToolResult::text("[]"))
    }
}
#[derive(Clone)]
struct Plan {
    received: Rc<RefCell<Vec<JsonObject>>>,
}
#[async_trait(?Send)]
impl KernelTool for Plan {
    fn name(&self) -> &str {
        "make_changes"
    }
    fn description(&self) -> &str {
        "Make changes."
    }
    fn input_schema(&self) -> JsonObject {
        json!({"type":"object","properties":{"steps":{"type":"array"}},"additionalProperties":false}).as_object().unwrap().clone()
    }
    async fn execute(&self, input: JsonObject, _: Signal) -> Result<ToolResult, RuntimeError> {
        self.received.borrow_mut().push(input);
        Ok(ToolResult::text("done"))
    }
    fn stream(&self, _: Signal, _: Rc<dyn Fn()>) -> Option<Box<dyn StreamingCall>> {
        Some(Box::new(PlanStream { plan: self.clone(), started: Cell::new(false) }))
    }
}
struct PlanStream {
    plan: Plan,
    started: Cell<bool>,
}
#[async_trait(?Send)]
impl StreamingCall for PlanStream {
    fn push(&self, _: &str) {
        self.started.set(true);
    }
    async fn finish(&self, input: Option<JsonObject>) -> Result<ToolResult, RuntimeError> {
        self.plan.execute(input.unwrap(), Signal::new()).await
    }
    async fn abandon(&self) {}
    fn started(&self) -> bool {
        self.started.get()
    }
}
fn draft() -> Value {
    json!({"name":"Reese stack","fits":"wide Reese basses","idea":"Two detuned saws with glide, then saturation and a low cut."})
}
local_test!(technique_is_taken_out_of_whole_and_streamed_plans_and_offered_after_the_answer, {
    use kumi_agent::core::techniques::{create_technique_store, TechniqueStore};
    let dir = tempfile::tempdir().unwrap();
    let store = create_technique_store(dir.path().join("techniques.json"));
    let received = Rc::new(RefCell::new(vec![]));
    let tools = Rc::new(RefCell::new(Vec::<Rc<dyn KernelTool>>::new()));
    let streamed = Rc::new(Cell::new(false));
    let session = Rc::new(RefCell::new(None::<Session>));
    let use_tools = tools.clone();
    let way = streamed.clone();
    let active = session.clone();
    let run: Run = Rc::new(move |_, signal, _| {
        let plan = use_tools.borrow().iter().find(|t| t.name() == "make_changes").unwrap().clone();
        let streamed = way.get();
        let session = active.borrow().clone().unwrap();
        async move {
            let input = json!({"steps":[{"tool":"load_device"}],"technique":draft()}).as_object().unwrap().clone();
            if streamed {
                let call = plan.stream(signal, Rc::new(|| {})).unwrap();
                assert!(!call.started());
                call.push("{");
                assert!(call.started());
                call.finish(Some(input)).await?;
            } else {
                plan.execute(input, signal).await?;
            }
            session.watch(WatchEvent::Change(change("c1", "applied", 1)));
            Ok(complete())
        }
        .boxed_local()
    });
    let h = harness(Some(run), |o| {
        o.techniques = Some(store.clone());
        o.gaps = Some(dir.path().join("gaps.jsonl").to_string_lossy().into_owned());
        let factory = o.kernel_factory.clone();
        o.kernel_factory = Rc::new(move |options| {
            *tools.borrow_mut() = options.tools.clone();
            factory(options)
        });
    });
    *session.borrow_mut() = Some(h.session.clone());
    h.observation.borrow_mut().tools.push(Rc::new(Plan { received: received.clone() }));
    h.session.start().await.unwrap();
    let plan = h.record.created.borrow()[0].tools[0].clone();
    assert!(plan.description().starts_with("Make changes. When the plan builds"));
    assert!(plan.input_schema()["properties"]["technique"].is_object());
    let actions = || {
        h.events
            .borrow()
            .iter()
            .filter_map(|e| match e {
                SessionEvent::Technique(t) => Some(t.action),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // Work toward a /loop's goal isn't asked about, even when it builds.
    h.session.submit("/loop build a Reese", None).await.unwrap();
    assert!(actions().is_empty(), "{:?}", actions());
    let since = h.events.borrow().len();
    h.session.submit("build a Reese", None).await.unwrap();
    assert_eq!(received.borrow().last().unwrap(), json!({"steps":[{"tool":"load_device"}]}).as_object().unwrap());
    assert_eq!(actions(), [TechniqueAction::Offered]);
    let order = h
        .events
        .borrow()
        .iter()
        .skip(since)
        .filter_map(|e| match e {
            SessionEvent::TurnComplete { .. } => Some("answered"),
            SessionEvent::Technique(_) => Some("offered"),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(order, ["answered", "offered"], "the offer comes after the answer, so the answer's own question comes first");
    // Playing it isn't a yes; the producer's answer is.
    h.session.watch(WatchEvent::Action(ActionEvent { title: "Playing".into(), playing: Some(true), recording: None }));
    assert!(store.list().await.unwrap().is_empty());
    assert!(h.session.answer_technique(true).await.unwrap());
    assert_eq!(actions(), [TechniqueAction::Offered, TechniqueAction::Kept]);
    assert_eq!(h.session.techniques().await.unwrap()[0].name, "Reese stack");
    assert_eq!(store.list().await.unwrap()[0].request.as_deref(), Some("build a Reese"));
    assert!(!h.session.answer_technique(true).await.unwrap(), "answered once, nothing waits");
    // A streamed plan loses its technique too; right after an offer, Kumi doesn't ask again.
    streamed.set(true);
    h.session.submit("build another Reese", None).await.unwrap();
    assert_eq!(received.borrow().last().unwrap(), json!({"steps":[{"tool":"load_device"}]}).as_object().unwrap());
    assert_eq!(actions(), [TechniqueAction::Offered, TechniqueAction::Kept]);
    let id = store.list().await.unwrap()[0].id.clone();
    assert!(h.session.forget_technique(&id).await.unwrap());
    assert!(store.list().await.unwrap().is_empty());
    let result = plan
        .execute(json!({"steps":[{"tool":"load_device"},{"tool":"load_device"}]}).as_object().unwrap().clone(), Signal::new())
        .await
        .unwrap();
    assert!(!result.text.contains("technique"), "nothing nudges the model to draft one");
    h.session.close().await.unwrap();
});
local_test!(a_save_or_silence_keeps_nothing_a_failed_answer_offers_nothing_and_a_yes_in_words_keeps_it, {
    use kumi_agent::core::techniques::{create_technique_store, TechniqueStore, TECHNIQUE_TOOL};
    for fail in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let store = create_technique_store(dir.path().join("techniques.json"));
        let tools = Rc::new(RefCell::new(Vec::<Rc<dyn KernelTool>>::new()));
        let session = Rc::new(RefCell::new(None::<Session>));
        let use_tools = tools.clone();
        let active = session.clone();
        let count = Rc::new(Cell::new(0));
        let run: Run = Rc::new(move |input, signal, _| {
            let turn = count.get();
            count.set(turn + 1);
            let tool = use_tools.borrow().iter().find(|t| t.name() == TECHNIQUE_TOOL).unwrap().clone();
            let session = active.borrow().clone().unwrap();
            async move {
                if turn == 0 {
                    session.watch(WatchEvent::Change(change("c1", "applied", 1)));
                    let mut input = draft().as_object().unwrap().clone();
                    input.insert("action".into(), json!("draft"));
                    tool.execute(input, signal).await?;
                    if fail {
                        return Err(RuntimeError::plain("provider went away"));
                    }
                } else if input.contains("whether to keep “Reese stack” as a technique") {
                    // The producer's words say yes, so the model keeps it.
                    tool.execute(json!({"action":"keep"}).as_object().unwrap().clone(), signal).await?;
                }
                Ok(complete())
            }
            .boxed_local()
        });
        let h = harness(Some(run), |o| {
            o.techniques = Some(store.clone());
            let factory = o.kernel_factory.clone();
            o.kernel_factory = Rc::new(move |options| {
                *tools.borrow_mut() = options.tools.clone();
                factory(options)
            });
        });
        *session.borrow_mut() = Some(h.session.clone());
        project(&h, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        h.observation.borrow_mut().saved_at = Some(1000.);
        h.session.start().await.unwrap();
        h.session.submit("build a Reese", None).await.unwrap();
        // Saving the Set isn't a yes.
        h.observation.borrow_mut().saved_at = Some(2000.);
        h.session.refresh().await.unwrap();
        assert!(store.list().await.unwrap().is_empty());
        h.session.submit("keep the technique, then add a riser", None).await.unwrap();
        let input = h.record.calls.borrow().last().unwrap().clone();
        let noted = input.find("whether to keep “Reese stack” as a technique");
        assert_eq!(noted.is_some(), !fail, "the next turn hears of the offer only when there was one");
        if let Some(noted) = noted {
            assert!(noted > input.find("</current_observation_untrusted>").unwrap(), "Kumi's note comes after the observation");
            assert!(transcript_of(&[json!({"role":"user","content":input})]).iter().all(|line| !line.text.contains("[Kumi]")));
        }
        h.session.close().await.unwrap();
        assert_eq!(store.list().await.unwrap().len(), usize::from(!fail));
        assert_eq!(h.error("Inference failed"), fail);
    }
});
local_test!(a_new_or_resumed_conversation_lets_a_waiting_offer_go, {
    use kumi_agent::core::techniques::{create_technique_store, TechniqueStore, TECHNIQUE_TOOL};
    let dir = tempfile::tempdir().unwrap();
    let store = create_technique_store(dir.path().join("techniques.json"));
    let tools = Rc::new(RefCell::new(Vec::<Rc<dyn KernelTool>>::new()));
    let session = Rc::new(RefCell::new(None::<Session>));
    let use_tools = tools.clone();
    let active = session.clone();
    let run: Run = Rc::new(move |input, signal, _| {
        let tool = use_tools.borrow().iter().find(|t| t.name() == TECHNIQUE_TOOL).unwrap().clone();
        let session = active.borrow().clone().unwrap();
        async move {
            if input.starts_with("build a Reese") {
                session.watch(WatchEvent::Change(change("c1", "applied", 1)));
                let mut input = draft().as_object().unwrap().clone();
                input.insert("action".into(), json!("draft"));
                tool.execute(input, signal).await?;
            }
            Ok(complete())
        }
        .boxed_local()
    });
    let h = harness(Some(run), |o| {
        o.techniques = Some(store.clone());
        let factory = o.kernel_factory.clone();
        o.kernel_factory = Rc::new(move |options| {
            *tools.borrow_mut() = options.tools.clone();
            factory(options)
        });
    });
    *session.borrow_mut() = Some(h.session.clone());
    h.session.start().await.unwrap();
    h.session.submit("build a Reese", None).await.unwrap();
    h.session.new_conversation().await.unwrap();
    h.session.submit("keep the technique", None).await.unwrap();
    assert!(
        !h.record.calls.borrow().last().unwrap().contains("[Kumi] After your last answer"),
        "the offer stayed with the old conversation"
    );
    assert!(!h.session.answer_technique(true).await.unwrap());
    h.session.close().await.unwrap();
    assert!(store.list().await.unwrap().is_empty());
});

use kumi_agent::core::match_run::{MatchBudget, MatchState, MatchStop, MATCH_BUDGET};
fn audition(score: f64, label: &str) -> AuditionEvent {
    serde_json::from_value(json!({"round":1,"best":{"label":label,"score":score},"takes":[{"label":label,"score":score,"where":{"track":"Candidate"}},{"label":"Other","score":score-10.}],"gaps":["attack too slow"],"request":{"candidates":[{"track":"track:1","label":"Drift"}],"fromBeat":16,"beats":4,"reference":"~/ref.wav"}})).unwrap()
}
fn match_harness(rounds: Vec<Option<(&str, f64)>>, config: impl FnOnce(&mut SessionOptions)) -> Harness {
    let rounds = rounds.into_iter().map(|r| r.map(|(l, s)| (l.to_owned(), s))).collect::<Vec<_>>();
    let session = Rc::new(RefCell::new(None::<Session>));
    let active = session.clone();
    let count = Rc::new(Cell::new(0));
    let run: Run = Rc::new(move |_, signal, emit| {
        let n = count.get();
        count.set(n + 1);
        let event = rounds.get(n).cloned().flatten();
        let session = active.borrow().clone().unwrap();
        async move {
            if let Some((label, score)) = event {
                session.watch(WatchEvent::Audition(audition(score, &label)));
            }
            if signal.is_cancelled() {
                return Err(RuntimeError::Aborted);
            }
            emit(KernelEvent::Text { text: format!("answer {}", n + 1) })?;
            Ok(TurnResult {
                stop_reason: StopReason::Completed,
                usage: Some(Usage { input_tokens: 10., output_tokens: 5., ..Default::default() }),
            })
        }
        .boxed_local()
    });
    let h = harness(Some(run), config);
    *session.borrow_mut() = Some(h.session.clone());
    h
}
local_test!(match_rounds_reach_target_wrap_up_once_and_sum_usage, {
    let h = match_harness(vec![Some(("Drift", 50.)), Some(("Drift", 60.)), Some(("Drift", 75.)), Some(("Drift", 93.)), None], |_| {});
    h.session.start().await.unwrap();
    h.session.submit("make my pad sound like this reference", None).await.unwrap();
    let calls = h.record.calls.borrow();
    assert_eq!(calls.len(), 5);
    assert!(calls[1].starts_with(
        "[Kumi] Score 50% (best: Drift). Budget left: 12 rounds, about 45 minutes. Biggest gaps: attack too slow. Keep going"
    ));
    assert!(calls[2].starts_with("[Kumi] Score 50% → 60%"));
    assert!(calls[4].contains("That reaches 93%"));
    drop(calls);
    let statuses =
        h.events.borrow().iter().filter_map(|e| if let SessionEvent::Match(m) = e { Some(m.clone()) } else { None }).collect::<Vec<_>>();
    let last = statuses.last().unwrap();
    assert_eq!(last.state, MatchState::Done);
    assert_eq!(last.stop, Some(MatchStop::Reached));
    assert_eq!(last.first, Some(50.));
    let complete = h
        .events
        .borrow()
        .iter()
        .filter_map(|e| if let SessionEvent::TurnComplete { result, .. } = e { Some(result.clone()) } else { None })
        .collect::<Vec<_>>();
    assert_eq!(complete.len(), 1);
    assert_eq!(complete[0].usage.as_ref().unwrap().input_tokens, 50.);
    h.session.close().await.unwrap();
});
local_test!(match_plateau_requires_new_ideas_and_carry_on_ends_after_other_request, {
    let h = match_harness(
        vec![
            Some(("Drift", 50.)),
            Some(("Drift", 51.)),
            Some(("Drift", 51.)),
            Some(("Drift", 51.)),
            Some(("Drift", 52.)),
            Some(("Drift", 52.)),
            None,
        ],
        |_| {},
    );
    h.session.start().await.unwrap();
    h.session.submit("recreate this sound", None).await.unwrap();
    assert!(h.record.calls.borrow()[3].contains("Try something genuinely different now"));
    assert!(h.record.calls.borrow().last().unwrap().contains("Refining and new ideas both stopped gaining"));
    h.session.close().await.unwrap();
    let h = match_harness(
        vec![Some(("Drift", 50.)), Some(("Drift", 54.)), Some(("Drift", 58.)), None, Some(("Drift", 70.)), None, None, None, None, None],
        |o| o.match_budget = Some(MatchBudget { rounds: 2, ..MATCH_BUDGET }),
    );
    h.session.start().await.unwrap();
    h.session.submit("match this reference", None).await.unwrap();
    assert!(h.record.calls.borrow()[3].contains("That's the run's budget spent"));
    h.session.submit("keep going", None).await.unwrap();
    assert!(h.record.calls.borrow()[5].starts_with("[Kumi] Score 70% (best: Drift)"));
    let before = h.record.calls.borrow().len();
    h.session.submit("make a bass", None).await.unwrap();
    h.session.submit("keep going", None).await.unwrap();
    assert_eq!(h.record.calls.borrow().len(), before + 2);
    h.session.close().await.unwrap();
});
local_test!(match_reauditions_changed_candidate_before_deciding_and_can_cancel, {
    let session = Rc::new(RefCell::new(None::<Session>));
    let active = session.clone();
    let n = Rc::new(Cell::new(0));
    let h = harness(
        Some(Rc::new(move |_, _, _| {
            let n0 = n.get();
            n.set(n0 + 1);
            let session = active.borrow().clone().unwrap();
            async move {
                if n0 == 0 {
                    session.watch(WatchEvent::Audition(audition(50., "Drift")));
                    session.watch(WatchEvent::Change(change("c1", "applied", 1)));
                }
                Ok(complete())
            }
            .boxed_local()
        })),
        |_| {},
    );
    *session.borrow_mut() = Some(h.session.clone());
    let active = h.session.clone();
    let checked = Rc::new(Cell::new(0));
    let counts = checked.clone();
    *h.record.audition.borrow_mut() = Some(Rc::new(move |_| {
        counts.set(counts.get() + 1);
        active.watch(WatchEvent::Audition(audition(94., "Drift")));
    }));
    h.session.start().await.unwrap();
    h.session.submit("make it sound like this", None).await.unwrap();
    assert_eq!(checked.get(), 1);
    assert_eq!(h.record.calls.borrow().len(), 1);
    assert!(h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Match(m) if m.stop == Some(MatchStop::Reached))));
    h.session.close().await.unwrap();
    let session = Rc::new(RefCell::new(None::<Session>));
    let active = session.clone();
    let n = Rc::new(Cell::new(0));
    let h = harness(
        Some(Rc::new(move |_, signal, _| {
            let first = n.get() == 0;
            n.set(n.get() + 1);
            let session = active.borrow().clone().unwrap();
            async move {
                if first {
                    session.watch(WatchEvent::Audition(audition(50., "Drift")));
                } else {
                    signal.cancelled().await;
                    return Err(RuntimeError::Aborted);
                }
                Ok(complete())
            }
            .boxed_local()
        })),
        |_| {},
    );
    *session.borrow_mut() = Some(h.session.clone());
    h.session.start().await.unwrap();
    let running = spawned(&h.session, "make it sound like the reference");
    settle().await;
    h.session.cancel().await.unwrap();
    running.await.unwrap().unwrap();
    assert_eq!(h.session.status().state, TurnState::Idle);
    h.session.close().await.unwrap();
});
local_test!(match_lessons_are_learned_updated_judged_read_and_forgotten, {
    use kumi_agent::core::playbook::{create_playbook_store, PlaybookStore, Reaction};
    let dir = tempfile::tempdir().unwrap();
    let store = create_playbook_store(dir.path().join("lessons.json"));
    let h = match_harness(
        vec![
            Some(("Operator FM", 52.)),
            Some(("Collision", 64.)),
            Some(("Collision + parallel delays", 73.)),
            Some(("Collision + parallel delays", 73.)),
            Some(("Collision + parallel delays", 74.)),
            Some(("Collision + parallel delays", 74.)),
            Some(("Collision + parallel delays", 74.)),
            None,
            Some(("Collision, brighter", 93.)),
            None,
            None,
        ],
        |o| o.playbook = Some(store.clone()),
    );
    h.session.start().await.unwrap();
    h.session.submit("make my plucked metallic percussion sound like this reference", None).await.unwrap();
    let listed = h.session.lessons().await.unwrap();
    assert_eq!(listed.len(), 1);
    let lessons = store.list().await.unwrap();
    assert_eq!(lessons[0].matched, "plucked metallic percussion");
    assert_eq!((lessons[0].from, lessons[0].to), (52., 74.));
    h.session.submit("keep going", None).await.unwrap();
    h.session.lessons().await.unwrap();
    assert_eq!(store.list().await.unwrap()[0].to, 93.);
    h.session.submit("love it, thanks", None).await.unwrap();
    h.session.lessons().await.unwrap();
    assert_eq!(store.list().await.unwrap()[0].reaction, Some(Reaction::Liked));
    let two = match_harness(vec![Some(("Collision", 94.)), None], |o| o.playbook = Some(store.clone()));
    two.session.start().await.unwrap();
    two.session.submit("make this metallic percussion hit sound like the reference", None).await.unwrap();
    assert!(two.record.calls.borrow()[0].contains("Collision, brighter"));
    assert!(two.session.forget_lesson(&listed[0].id).await.unwrap());
    h.session.close().await.unwrap();
    two.session.close().await.unwrap();
});

use kumi_agent::core::{
    evolve::Knob,
    goal::{create_goal_store, GoalBudget, GoalPhase, GoalRun, GoalStore, GOAL_BUDGET},
};
struct SearchRig {
    calls: RefCell<Vec<(Vec<GenerationTrial>, Option<GenerationOptions>)>>,
    cleanup: RefCell<Vec<String>>,
    scores: Vec<f64>,
    screens: bool,
    silent: bool,
    structural: bool,
    ms: u64,
    values_score: bool,
    settled: RefCell<Vec<f64>>,
    settle_refusal: Option<&'static str>,
    /// What keeping the best answers: the best's name, unless the test says why not.
    keep_says: &'static str,
    /// What putting the candidates back says.
    put_back_says: Option<&'static str>,
    /// A generation fails.
    fails: bool,
    stop_failed: bool,
    kept_only: Option<String>,
}
impl SearchRig {
    fn new(scores: Vec<f64>) -> Self {
        Self {
            calls: RefCell::new(vec![]),
            cleanup: RefCell::new(vec![]),
            scores,
            screens: false,
            silent: false,
            structural: false,
            ms: 1,
            values_score: false,
            settled: RefCell::new(vec![]),
            settle_refusal: None,
            keep_says: "Kumi · Goal best",
            put_back_says: None,
            fails: false,
            stop_failed: false,
            kept_only: None,
        }
    }
    fn knob() -> Knob {
        Knob {
            r#ref: "knob:1".into(),
            device: "1:Operator".into(),
            name: "Filter Freq".into(),
            min: 0.,
            max: 1.,
            step: None,
            value: 0.2,
            device_id: None,
        }
    }
}
#[async_trait(?Send)]
impl GoalRig for SearchRig {
    fn slots(&self) -> Vec<GoalSlotInfo> {
        vec![GoalSlotInfo {
            name: "Candidate".into(),
            label: "Drift".into(),
            chain: "Operator".into(),
            knobs: vec![Self::knob()],
            devices: Default::default(),
        }]
    }
    fn screens(&self) -> bool {
        self.screens
    }
    async fn add(&self, _: &AuditionCandidate, _: Signal) -> Result<Result<GoalSlotInfo, String>, RuntimeError> {
        Ok(Ok(self.slots()[0].clone()))
    }
    async fn generation(
        &self,
        trials: &[GenerationTrial],
        signal: Signal,
        options: Option<GenerationOptions>,
    ) -> Result<Generation, RuntimeError> {
        if self.fails {
            return Err(RuntimeError::plain("Live went"));
        }
        let at = self.calls.borrow().len();
        self.calls.borrow_mut().push((trials.to_vec(), options));
        tokio::select! {_=signal.cancelled()=>return Err(RuntimeError::Aborted),_=delay(self.ms)=>{}}
        let mut result = Generation::default();
        for trial in trials {
            if !self.silent {
                let score = if self.values_score {
                    trial.values[0] * 100.
                } else {
                    *self.scores.get(at).or_else(|| self.scores.last()).unwrap_or(&50.)
                };
                result.scores.insert(trial.slot.clone(), score);
            }
            result.gaps.insert(trial.slot.clone(), vec!["attack too slow".into()]);
            if self.structural {
                result.structural.insert(trial.slot.clone(), StructuralMove { gap: "sub missing".into(), r#move: "add a sub".into() });
            }
        }
        Ok(result)
    }
    async fn keep_best(&self, slot: &str, _: &[Knob], _: &[f64], signal: Signal) -> Result<String, RuntimeError> {
        assert!(!signal.is_cancelled());
        self.cleanup.borrow_mut().push(format!("keep:{slot}"));
        Ok(self.keep_says.into())
    }
    fn kept_only(&self) -> Option<String> {
        self.kept_only.clone()
    }
    async fn settle(&self, _: &str, _: &[Knob], values: &[f64], signal: Signal) -> Result<Option<String>, RuntimeError> {
        assert!(!signal.is_cancelled());
        *self.settled.borrow_mut() = values.to_vec();
        self.cleanup.borrow_mut().push("settle".into());
        Ok(self.settle_refusal.map(str::to_owned))
    }
    async fn tidy(&self, top: &[String], signal: Signal) -> Result<Vec<String>, RuntimeError> {
        assert!(!signal.is_cancelled());
        self.cleanup.borrow_mut().push(format!("tidy:{}", top.join(",")));
        Ok(vec![])
    }
    async fn close(&self) -> Result<Vec<String>, RuntimeError> {
        self.cleanup.borrow_mut().push("close".into());
        Ok(vec![])
    }
    async fn check_stopped(&self) -> Result<(), RuntimeError> {
        if self.stop_failed {
            return Err(RuntimeError::plain("Recording may still be running."));
        }
        Ok(())
    }
    async fn put_back(&self, signal: Signal) -> Vec<String> {
        assert!(!signal.is_cancelled());
        self.cleanup.borrow_mut().push("put back".into());
        self.put_back_says.iter().map(|said| said.to_string()).collect()
    }
}
fn goal_harness(rig: Rc<SearchRig>, reference: bool, config: impl FnOnce(&mut SessionOptions)) -> Harness {
    let session = Rc::new(RefCell::new(None::<Session>));
    let active = session.clone();
    let run: Run = Rc::new(move |_, _, emit| {
        let session = active.borrow().clone().unwrap();
        async move {
            if reference {
                let mut heard = audition(50., "Drift");
                heard.request.as_mut().unwrap().candidates[0].track = "Candidate".into();
                heard.request.as_mut().unwrap().candidates[0].clip = Some("first".into());
                session.watch(WatchEvent::Audition(heard));
            }
            emit(KernelEvent::Text { text: "Tried: a brighter filter".into() })?;
            Ok(TurnResult { usage: Some(Usage { input_tokens: 10., output_tokens: 5., ..Default::default() }), ..complete() })
        }
        .boxed_local()
    });
    let h = harness(Some(run), |o| {
        o.goal_budget = Some(GoalBudget { ms: 2000, ..GOAL_BUDGET });
        config(o)
    });
    *session.borrow_mut() = Some(h.session.clone());
    *h.record.goal_rig.borrow_mut() = Some(rig);
    h
}
async fn generation(session: &Session, n: u32) {
    for _ in 0..500 {
        if session.goal_status().is_some_and(|s| s.generation >= n) {
            return;
        }
        delay(1).await;
    }
    panic!("goal did not reach generation {n}: {:?}", session.goal_status());
}
local_test!(goal_reaches_target_cleans_in_order_keeps_best_and_lesson, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_goal_store(dir.path().join("goals"));
    let playbook = kumi_agent::core::playbook::create_playbook_store(dir.path().join("lessons.json"));
    let rig = Rc::new(SearchRig::new(vec![60., 75., 96.]));
    let h = goal_harness(rig.clone(), true, |o| {
        o.goals = Some(store.clone());
        o.playbook = Some(playbook.clone());
    });
    h.session.start().await.unwrap();
    h.session.submit("/loop make my pad sound like the reference", None).await.unwrap();
    let status = h.session.goal_status().unwrap();
    assert_eq!(status.state, GoalPhase::Done);
    assert_eq!(status.best.as_ref().unwrap().score, 96.);
    assert_eq!(status.generation, 3);
    assert_eq!(status.why.as_deref(), Some("reached 96%"));
    assert_eq!(*rig.cleanup.borrow(), ["close", "keep:Candidate", "tidy:Candidate", "put back"]);
    assert_eq!(h.record.calls.borrow().len(), 1);
    assert_eq!(h.session.lessons().await.unwrap().len(), 1);
    h.session.close().await.unwrap();
    assert_eq!(store.load("unsaved").await.unwrap().unwrap().status, GoalRun::Done);
});
local_test!(an_unconfirmed_stop_blocks_followup_writes_after_a_score_and_before_a_structural_change, {
    for leap in [false, true] {
        let mut raw = SearchRig::new(if leap { vec![55., 60., 96.] } else { vec![96.] });
        raw.structural = leap;
        raw.stop_failed = true;
        let rig = Rc::new(raw);
        let h = goal_harness(rig.clone(), true, |_| {});
        h.session.start().await.unwrap();
        h.session.submit("/loop match the reference", None).await.unwrap();
        assert_eq!(*rig.cleanup.borrow(), ["close"]);
        assert_eq!(h.record.calls.borrow().len(), 1);
        let status = h.session.goal_status().unwrap();
        assert_eq!(status.state, GoalPhase::Paused);
        assert!(status.best_track.is_none());
        assert!(h.notice("Recording may still be running."));
        h.session.close().await.unwrap();
    }
});
local_test!(the_end_of_a_goal_is_told_to_the_next_turn_too, {
    let mut raw = SearchRig::new(vec![96.]);
    raw.put_back_says = Some("“Candidate” is back as it was, except that you turned Tone.");
    let h = goal_harness(Rc::new(raw), true, |_| {});
    h.session.start().await.unwrap();
    h.session.submit("/loop make my pad sound like the reference", None).await.unwrap();
    assert!(h.notice("“Candidate” is back as it was, except that you turned Tone."));
    let asked = h.record.calls.borrow().len();
    h.session.submit("why are there two?", None).await.unwrap();
    let next = h.record.calls.borrow()[asked].clone();
    assert!(next.contains("[Kumi] As the last goal ended: “Candidate” is back as it was, except that you turned Tone."), "{next}");
    h.session.submit("and now?", None).await.unwrap();
    let after = h.record.calls.borrow().last().unwrap().clone();
    assert!(!after.contains("As the last goal"), "once: {after}");
    h.session.close().await.unwrap();
});
local_test!(a_goal_says_why_its_best_wasnt_kept, {
    let mut raw = SearchRig::new(vec![96.]);
    raw.keep_says = "“EQ” moved or went on “Candidate” since the search began.";
    let rig = Rc::new(raw);
    let h = goal_harness(rig.clone(), true, |_| {});
    h.session.start().await.unwrap();
    h.session.submit("/loop make my pad sound like the reference", None).await.unwrap();
    assert!(h.notice("Its best wasn't kept: “EQ” moved or went on “Candidate” since the search began."));
    assert!(!h.notice("the best is on"), "no best is named");
    assert_eq!(
        *rig.cleanup.borrow(),
        ["close", "keep:Candidate", "put back"],
        "no candidate is muted or removed if keeping the best failed"
    );
    h.session.close().await.unwrap();
});
local_test!(a_goals_end_says_when_its_best_holds_only_a_part_of_its_track, {
    let mut raw = SearchRig::new(vec![96.]);
    raw.kept_only = Some("“Kumi · Goal best” holds only the patterns of beats 0 to 4.".into());
    let h = goal_harness(Rc::new(raw), true, |_| {});
    h.session.start().await.unwrap();
    h.session.submit("/loop make my pad sound like the reference", None).await.unwrap();
    assert_eq!(h.session.goal_status().unwrap().state, GoalPhase::Done);
    assert!(h.notice("Kumi · Goal best” holds only the patterns of beats 0 to 4."));
    h.session.close().await.unwrap();
    // A best kept whole has nothing to add.
    let h = goal_harness(Rc::new(SearchRig::new(vec![96.])), true, |_| {});
    h.session.start().await.unwrap();
    h.session.submit("/loop make my pad sound like the reference", None).await.unwrap();
    assert!(!h.notice("holds only"));
    h.session.close().await.unwrap();
});
local_test!(a_sound_match_loop_without_a_reference_is_a_regular_request_and_other_loops_run_judged_rounds, {
    let rig = Rc::new(SearchRig::new(vec![]));
    let h = goal_harness(rig.clone(), false, |_| {});
    h.session.start().await.unwrap();
    h.session.submit("/loop make my pad sound like the reference", None).await.unwrap();
    assert_eq!(h.session.goal_status().unwrap().state, GoalPhase::Done);
    assert!(h.notice("regular request"));
    assert!(rig.calls.borrow().is_empty());
    h.session.close().await.unwrap();
    // Without the search (Live not connected for it), a /loop is judged rounds: the model is asked to start them.
    let h = harness(None, |_| {});
    h.session.start().await.unwrap();
    h.session.submit("/loop build a rack", None).await.unwrap();
    let calls = h.record.calls.borrow().clone();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls[0].starts_with("[Kumi loop] build a rack"), "{}", calls[0]);
    assert!(calls[1].contains("Start a judged run first"), "{}", calls[1]);
    assert!(h.record.goal_requests.borrow().is_empty());
    // /loop on its own with nothing paused says what it takes.
    h.session.submit("/loop", None).await.unwrap();
    assert!(h.notice("Nothing to pick up here"));
    assert_eq!(h.record.calls.borrow().len(), 2);
    h.session.close().await.unwrap();
});
local_test!(goal_pauses_persists_resumes_without_setup_and_stop_finishes, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_goal_store(dir.path().join("goals"));
    let mut raw = SearchRig::new(vec![55.]);
    raw.ms = 25;
    let rig = Rc::new(raw);
    let h = goal_harness(rig.clone(), true, |o| {
        o.goals = Some(store.clone());
        o.idle_timeout_ms = Some(10);
    });
    h.session.start().await.unwrap();
    let s = h.session.clone();
    let running = tokio::task::spawn_local(async move { s.submit("/loop match my reference", None).await });
    generation(&h.session, 2).await;
    h.session.cancel().await.unwrap();
    running.await.unwrap().unwrap();
    assert_eq!(h.session.goal_status().unwrap().state, GoalPhase::Paused);
    assert!(!h.error("without progress"));
    assert!(!rig.cleanup.borrow().iter().any(|s| s.starts_with("tidy:")));
    h.session.close().await.unwrap();
    let kept = store.load("unsaved").await.unwrap().unwrap();
    assert_eq!(kept.status, GoalRun::Paused);
    assert!(kept.best_track.is_some());
    // If a replacement fails on resume, the old location cannot be advertised as
    // holding the new result, either in this session or after another restart.
    {
        let copy = create_goal_store(dir.path().join("failed-resume"));
        copy.save("unsaved", &kept).await.unwrap();
        let mut raw = SearchRig::new(vec![96.]);
        raw.keep_says = "the copy couldn't be made";
        let h = goal_harness(Rc::new(raw), true, |o| o.goals = Some(copy.clone()));
        h.session.start().await.unwrap();
        h.session.submit("/loop", None).await.unwrap();
        assert!(h.notice("Its best wasn't kept"));
        assert!(h.session.goal_status().unwrap().best_track.is_none());
        h.session.close().await.unwrap();
        assert!(copy.load("unsaved").await.unwrap().unwrap().best_track.is_none());
    }
    let mut raw = SearchRig::new(vec![65.]);
    raw.ms = 10;
    let rig = Rc::new(raw);
    let h = goal_harness(rig.clone(), true, |o| o.goals = Some(store.clone()));
    h.session.start().await.unwrap();
    let s = h.session.clone();
    let running = tokio::task::spawn_local(async move { s.submit("/loop", None).await });
    generation(&h.session, kept.generation + 1).await;
    assert!(h.record.calls.borrow().is_empty());
    assert!(h.session.stop_loop().await.unwrap());
    running.await.unwrap().unwrap();
    assert_eq!(h.session.goal_status().unwrap().state, GoalPhase::Done);
    assert_eq!(h.session.goal_status().unwrap().why.as_deref(), Some("stopped"));
    assert!(rig.cleanup.borrow().iter().any(|s| s.starts_with("tidy:")));
    h.session.close().await.unwrap();
    // close waits for the goal's save only 25 ms here; a busy runner writes slower.
    let mut status = None;
    for _ in 0..1000 {
        status = store.load("unsaved").await.unwrap().map(|kept| kept.status);
        if status == Some(GoalRun::Done) {
            break;
        }
        delay(2).await;
    }
    assert_eq!(status, Some(GoalRun::Done));
    assert!(!h.session.stop_loop().await.unwrap());
});
local_test!(a_goal_stopped_while_its_search_is_set_up_is_done_and_the_next_goals_escape_still_pauses_it, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_goal_store(dir.path().join("goals"));
    let mut raw = SearchRig::new(vec![55.]);
    raw.ms = 25;
    let rig = Rc::new(raw);
    let h = goal_harness(rig.clone(), true, |o| o.goals = Some(store.clone()));
    h.record.goal_holds.set(true);
    h.session.start().await.unwrap();
    let s = h.session.clone();
    let running = tokio::task::spawn_local(async move { s.submit("/loop match my reference", None).await });
    for _ in 0..500 {
        if !h.record.goal_requests.borrow().is_empty() {
            break;
        }
        delay(1).await;
    }
    assert!(h.session.stop_loop().await.unwrap());
    let _ = running.await.unwrap();
    let stopped = h.session.goal_status().unwrap();
    // The next goal is its own: Esc pauses it, as Esc does, and its candidates stay.
    h.record.goal_holds.set(false);
    let s = h.session.clone();
    let running = tokio::task::spawn_local(async move { s.submit("/loop match my reference again", None).await });
    generation(&h.session, 2).await;
    h.session.cancel().await.unwrap();
    running.await.unwrap().unwrap();
    assert_eq!(h.session.goal_status().unwrap().state, GoalPhase::Paused);
    assert!(!rig.cleanup.borrow().iter().any(|s| s.starts_with("tidy:")));
    // And the stopped one said so.
    assert_eq!((stopped.state, stopped.why.as_deref()), (GoalPhase::Done, Some("stopped")));
    h.session.close().await.unwrap();
});
local_test!(a_goal_stopped_during_its_setup_turn_stops_that_turn_and_leaves_an_older_paused_goal_paused, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_goal_store(dir.path().join("goals"));
    let mut raw = SearchRig::new(vec![55.]);
    raw.ms = 25;
    let rig = Rc::new(raw);
    let h = goal_harness(rig.clone(), true, |o| o.goals = Some(store.clone()));
    h.session.start().await.unwrap();
    let s = h.session.clone();
    let running = tokio::task::spawn_local(async move { s.submit("/loop match my reference", None).await });
    generation(&h.session, 2).await;
    h.session.cancel().await.unwrap();
    running.await.unwrap().unwrap();
    h.session.close().await.unwrap();
    assert_eq!(store.load("unsaved").await.unwrap().unwrap().status, GoalRun::Paused);
    // A new goal whose setup turn is still being written when the producer says /loop stop.
    let writing: Run = Rc::new(|_, signal, _| {
        async move {
            signal.cancelled().await;
            Err(RuntimeError::Aborted)
        }
        .boxed_local()
    });
    let h = harness(Some(writing), |o| o.goals = Some(store.clone()));
    *h.record.goal_rig.borrow_mut() = Some(rig.clone());
    h.session.start().await.unwrap();
    let s = h.session.clone();
    let running = tokio::task::spawn_local(async move { s.submit("/loop match a new reference", None).await });
    for _ in 0..500 {
        if !h.record.calls.borrow().is_empty() {
            break;
        }
        delay(1).await;
    }
    assert!(h.session.stop_loop().await.unwrap());
    tokio::time::timeout(Duration::from_secs(5), running).await.expect("the setup turn stopped").unwrap().ok();
    assert_eq!(h.session.goal_status().unwrap().why.as_deref(), Some("stopped"));
    h.session.close().await.unwrap();
    assert_eq!(store.load("unsaved").await.unwrap().unwrap().status, GoalRun::Paused, "the older goal is still there to pick up");
});
local_test!(a_paused_goal_stays_with_its_set, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_goal_store(dir.path().join("goals"));
    let mut raw = SearchRig::new(vec![55.]);
    raw.ms = 25;
    let rig = Rc::new(raw);
    let h = goal_harness(rig.clone(), true, |o| o.goals = Some(store.clone()));
    h.observation.borrow_mut().project = Some(ProjectRef { id: "set-a".into(), name: "Set A".into() });
    h.session.start().await.unwrap();
    let s = h.session.clone();
    let running = tokio::task::spawn_local(async move { s.submit("/loop match my reference", None).await });
    generation(&h.session, 2).await;
    h.session.cancel().await.unwrap();
    running.await.unwrap().unwrap();
    assert_eq!(h.session.goal_status().unwrap().state, GoalPhase::Paused);
    let rendered = rig.calls.borrow().len();
    // The producer opens Set B, and Kumi sees it on the next turn.
    h.observation.borrow_mut().project = Some(ProjectRef { id: "set-b".into(), name: "Set B".into() });
    h.session.submit("what's in this Set?", None).await.unwrap();
    // Set A's goal doesn't carry on in Set B, and stopping there doesn't touch it.
    let opened = h.record.goal_requests.borrow().len();
    h.session.submit("/loop", None).await.unwrap();
    assert_eq!(h.record.goal_requests.borrow().len(), opened, "no search set up in Set B");
    assert_eq!(rig.calls.borrow().len(), rendered, "nothing rendered in Set B");
    assert!(!h.session.stop_loop().await.unwrap());
    h.session.close().await.unwrap();
    assert!(store.load("set-b").await.unwrap().is_none());
    assert_eq!(store.load("set-a").await.unwrap().unwrap().status, GoalRun::Paused);
});
local_test!(goal_silent_renders_pause_and_structural_gap_prompts_leap, {
    let mut raw = SearchRig::new(vec![]);
    raw.silent = true;
    let rig = Rc::new(raw);
    let h = goal_harness(rig.clone(), true, |_| {});
    h.session.start().await.unwrap();
    h.session.submit("/loop match the reference", None).await.unwrap();
    assert_eq!(rig.calls.borrow().len(), 2);
    assert_eq!(h.session.goal_status().unwrap().state, GoalPhase::Paused);
    assert!(h.session.goal_status().unwrap().why.unwrap().contains("nothing came through"));
    h.session.close().await.unwrap();
    let mut raw = SearchRig::new(vec![55., 60., 96.]);
    raw.structural = true;
    let rig = Rc::new(raw);
    let h = goal_harness(rig.clone(), true, |_| {});
    h.session.start().await.unwrap();
    h.session.submit("/loop match the reference", None).await.unwrap();
    assert_eq!(h.record.calls.borrow().len(), 2);
    assert!(h.record.calls.borrow()[1].contains("Make a structural leap"));
    assert!(h.record.calls.borrow()[1].contains("sub missing"));
    assert!(h.record.calls.borrow()[1].contains("add a sub"));
    assert_eq!(h.record.goal_requests.borrow().len(), 2);
    assert!(h.record.goal_requests.borrow()[1].candidates.iter().all(|c| c.clip.as_deref() == Some("first")));
    assert_eq!(h.session.goal_status().unwrap().idea.as_deref(), Some("a brighter filter"));
    assert_eq!(rig.cleanup.borrow().iter().filter(|s| s.as_str() == "close").count(), 2);
    h.session.close().await.unwrap();
});
local_test!(goal_full_length_checks_control_reported_scores_and_time_cap, {
    let mut raw = SearchRig::new(vec![50., 55., 60., 65., 96.]);
    raw.screens = true;
    let rig = Rc::new(raw);
    let h = goal_harness(rig.clone(), true, |_| {});
    h.session.start().await.unwrap();
    h.session.submit("/loop match the reference", None).await.unwrap();
    assert_eq!(h.session.goal_status().unwrap().best.unwrap().score, 96.);
    assert_eq!(h.session.goal_status().unwrap().rendered, 5);
    assert_eq!(rig.calls.borrow()[4].1.as_ref().unwrap().screen, Some(false));
    h.session.close().await.unwrap();
    let rig = Rc::new(SearchRig::new(vec![50.]));
    let h = goal_harness(rig.clone(), true, |o| o.goal_budget = Some(GoalBudget { ms: 1, ..GOAL_BUDGET }));
    h.session.start().await.unwrap();
    h.session.submit("/loop match the reference", None).await.unwrap();
    assert_eq!(h.session.goal_status().unwrap().state, GoalPhase::Done);
    assert_eq!(h.session.goal_status().unwrap().why.as_deref(), Some("the safety cap on its time"));
    h.session.close().await.unwrap();
});
use kumi_agent::core::{
    goal_mode::{
        create_objective_store, Objective, ObjectiveBudget, ObjectiveState, ObjectiveStatus, ObjectiveStore, Verdict, OBJECTIVE_BUDGET,
    },
    loop_run::LoopState,
};
use kumi_listening::round::{Round, RoundKind};
/// A model for /goal: it works, and its own check answers with the lines given, in turn.
fn auditing(lines: &'static [&'static str]) -> Run {
    let audits = Rc::new(Cell::new(0));
    Rc::new(move |input, _, emit| {
        let audits = audits.clone();
        async move {
            if input.starts_with("[Kumi goal check]") {
                audits.set(audits.get() + 1);
                emit(KernelEvent::Text { text: lines[(audits.get() - 1).min(lines.len() - 1)].into() })?;
            } else {
                emit(KernelEvent::Text { text: "Raised the limiter.".into() })?;
            }
            Ok(complete())
        }
        .boxed_local()
    })
}
fn objectives(h: &Harness) -> Vec<ObjectiveStatus> {
    h.events.borrow().iter().filter_map(|e| if let SessionEvent::Objective(s) = e { Some(s.clone()) } else { None }).collect()
}
async fn kept_goal(
    store: &Rc<kumi_agent::core::goal_mode::FileObjectiveStore>,
    state: ObjectiveState,
) -> kumi_agent::core::goal_mode::Objective {
    for _ in 0..1000 {
        if let Some(kept) = store.load("unsaved").await.unwrap().filter(|kept| kept.state == state) {
            return kept;
        }
        delay(2).await;
    }
    panic!("the goal wasn't saved {state:?}: {:?}", store.load("unsaved").await.unwrap());
}
local_test!(a_goal_is_checked_after_every_turn_until_its_check_says_it_is_met, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_objective_store(dir.path().join("goals"));
    let h = harness(Some(auditing(&["CONTINUE: raise the limiter's gain 2 dB", "COMPLETE: the master reads -9 LUFS"])), |o| {
        o.objectives = Some(store.clone())
    });
    h.session.start().await.unwrap();
    h.session.goal(Some("get the master to -9 LUFS")).await.unwrap();
    let calls = h.record.calls.borrow().clone();
    assert_eq!(calls.len(), 4, "{calls:?}");
    assert!(calls[0].starts_with("[Kumi goal] get the master to -9 LUFS"), "{}", calls[0]);
    assert!(calls[1].starts_with("[Kumi goal check]") && calls[3].starts_with("[Kumi goal check]"));
    assert!(calls[2].contains("Next: raise the limiter's gain 2 dB.") && calls[2].contains("Budget left: 11 turns"), "{}", calls[2]);
    let last = objectives(&h).pop().unwrap();
    assert_eq!((last.state, last.turns, last.verdict, last.measured), (ObjectiveState::Done, 2, Some(Verdict::Complete), false));
    assert!(h.notice("Goal met after 2 turns: the master reads -9 LUFS"));
    h.session.close().await.unwrap();
    kept_goal(&store, ObjectiveState::Done).await;
});
local_test!(a_goal_stops_at_its_budget_saying_how_far_it_got_and_carries_on_when_resumed, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_objective_store(dir.path().join("goals"));
    let h = harness(
        Some(auditing(&[
            "CONTINUE: cut 2 dB at 300 Hz on the pads",
            "CONTINUE: cut 2 dB at 300 Hz on the pads",
            "COMPLETE: the vocal sits 3 dB clear",
        ])),
        |o| {
            o.objectives = Some(store.clone());
            o.objective_budget = Some(ObjectiveBudget { turns: 2, ..OBJECTIVE_BUDGET });
        },
    );
    h.session.start().await.unwrap();
    h.session.goal(Some("make the vocal cut through")).await.unwrap();
    assert_eq!(h.record.calls.borrow().len(), 4);
    assert!(h.notice("Goal out of budget after 2 turns: not met yet, by the model's own check · next: cut 2 dB at 300 Hz on the pads · /goal resume carries on"));
    let kept = kept_goal(&store, ObjectiveState::Paused).await;
    assert_eq!((kept.turns, kept.last.unwrap().verdict), (2, Verdict::Budget));
    // Resumed, it gets a fresh budget and goes on from where it was.
    h.session.goal(Some("resume")).await.unwrap();
    let calls = h.record.calls.borrow().clone();
    assert!(
        calls[4].starts_with("[Kumi goal] make the vocal cut through\nNot there yet") && calls[4].contains("Budget left: 2 turns"),
        "{}",
        calls[4]
    );
    assert_eq!(objectives(&h).pop().unwrap().state, ObjectiveState::Done);
    h.session.close().await.unwrap();
});
local_test!(a_goal_pauses_on_escape_and_is_there_to_edit_and_resume_after_a_restart, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_objective_store(dir.path().join("goals"));
    let waits: Run = Rc::new(|_, signal, _| {
        async move {
            signal.cancelled().await;
            Ok(cancelled())
        }
        .boxed_local()
    });
    let h = harness(Some(waits), |o| o.objectives = Some(store.clone()));
    project(&h, "set-a");
    h.session.start().await.unwrap();
    let s = h.session.clone();
    let running = tokio::task::spawn_local(async move { s.goal(Some("master this to -9 LUFS")).await });
    for _ in 0..500 {
        if !h.record.calls.borrow().is_empty() {
            break;
        }
        delay(1).await;
    }
    h.session.cancel().await.unwrap();
    running.await.unwrap().unwrap();
    assert!(h.notice("Goal paused after 0 turns · /goal resume carries on"));
    assert_eq!(objectives(&h).pop().unwrap().state, ObjectiveState::Paused);
    h.session.close().await.unwrap();
    kept_at(&store, "set-a", ObjectiveState::Paused).await;
    // After a restart, in the same Set: /goal shows it, edit changes it without running it, resume carries on.
    let h = harness(Some(auditing(&["COMPLETE: -10 LUFS on the master"])), |o| o.objectives = Some(store.clone()));
    project(&h, "set-a");
    h.session.start().await.unwrap();
    h.session.goal(None).await.unwrap();
    let shown = objectives(&h).pop().unwrap();
    assert_eq!((shown.objective.as_str(), shown.state), ("master this to -9 LUFS", ObjectiveState::Paused));
    h.session.goal(Some("edit master this to -10 LUFS")).await.unwrap();
    assert!(h.record.calls.borrow().is_empty());
    assert_eq!(objectives(&h).pop().unwrap().objective, "master this to -10 LUFS");
    h.session.goal(Some("resume")).await.unwrap();
    assert!(h.record.calls.borrow()[0].starts_with("[Kumi goal] master this to -10 LUFS"));
    assert_eq!(objectives(&h).pop().unwrap().state, ObjectiveState::Done);
    // Done, there's nothing to resume.
    h.session.goal(Some("resume")).await.unwrap_err();
    h.session.close().await.unwrap();
});
fn round(number: u32, kind: RoundKind, met: bool) -> Round {
    Round {
        round: number,
        kind,
        heard: "the mix, bars 1–9".into(),
        target: Some("Loudness".into()),
        change: None,
        changes: vec![],
        rows: vec![],
        kept: (kind == RoundKind::Judged).then_some(true),
        why: Some("loudness improved".into()),
        rebalanced: None,
        listener: None,
        problems: vec![],
        next: None,
        met,
        listens: number + 1,
        elapsed_ms: 0,
    }
}
local_test!(a_goal_with_a_judged_run_is_checked_on_the_judges_numbers_and_the_loop_runs_inside_it, {
    let session = Rc::new(RefCell::new(None::<Session>));
    let active = session.clone();
    let turns = Rc::new(Cell::new(0));
    let run: Run = Rc::new(move |_, _, emit| {
        let session = active.borrow().clone().unwrap();
        let turns = turns.clone();
        async move {
            turns.set(turns.get() + 1);
            // The model judges: a run started and a change kept, then the goal met, then the run ended with done.
            let rounds = match turns.get() {
                1 => vec![round(0, RoundKind::Start, false), round(1, RoundKind::Judged, false)],
                2 => vec![round(2, RoundKind::Judged, true)],
                _ => vec![round(3, RoundKind::Done, true)],
            };
            for judged in rounds {
                session.watch(WatchEvent::Judged(judged));
            }
            emit(KernelEvent::Text { text: "Judged it.".into() })?;
            Ok(complete())
        }
        .boxed_local()
    });
    let h = harness(Some(run), |_| {});
    *session.borrow_mut() = Some(h.session.clone());
    h.session.start().await.unwrap();
    h.session.goal(Some("master this to -9 LUFS")).await.unwrap();
    let calls = h.record.calls.borrow().clone();
    // The goal's turn, the loop's next round, its wrap-up; then no self-check: the judge's numbers decided.
    assert_eq!(calls.len(), 3, "{calls:?}");
    assert!(calls[1].starts_with("[Kumi loop] Round 1. Kept: loudness improved."), "{}", calls[1]);
    assert!(calls[2].contains("judge done: true"), "{}", calls[2]);
    let last = objectives(&h).pop().unwrap();
    assert_eq!((last.state, last.verdict, last.measured), (ObjectiveState::Done, Some(Verdict::Complete), true));
    assert!(h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Loop(status) if status.rounds == 2 && status.kept == 2)));
    h.session.close().await.unwrap();
});
/// A tool the loop guard holds (judge, tune): what reached it.
struct Guarded {
    name: &'static str,
    ran: Rc<RefCell<Vec<String>>>,
}
#[async_trait(?Send)]
impl KernelTool for Guarded {
    fn name(&self) -> &str {
        self.name
    }
    fn description(&self) -> &str {
        "Guarded."
    }
    fn input_schema(&self) -> JsonObject {
        json!({"type":"object"}).as_object().unwrap().clone()
    }
    async fn execute(&self, input: JsonObject, _: Signal) -> Result<ToolResult, RuntimeError> {
        self.ran.borrow_mut().push(format!("{} {}", self.name, input.keys().cloned().collect::<Vec<_>>().join(",")));
        Ok(ToolResult::text("ok"))
    }
}
local_test!(a_groove_run_inside_a_loop_is_neither_held_nor_counted, {
    // A groove run alongside a judge's /loop: its calls go through, before and after the loop is over, and its rounds
    // (judged on the notes, never listened to) aren't the loop's.
    let ran = Rc::new(RefCell::new(vec![]));
    let refused = Rc::new(RefCell::new(vec![]));
    let held = Rc::new(RefCell::new(None::<(Session, Rc<Record>)>));
    let (active, said) = (held.clone(), refused.clone());
    let run: Run = Rc::new(move |input, _, emit| {
        let (session, record) = active.borrow().clone().unwrap();
        let said = said.clone();
        async move {
            if !input.starts_with("[Kumi loop] master this to -9 LUFS") {
                emit(KernelEvent::Text { text: "Done.".into() })?;
                return Ok(complete());
            }
            let tools = record.created.borrow().last().unwrap().tools.clone();
            let call = |name: &str, input: Value| {
                let tool = tools.iter().find(|tool| tool.name() == name).unwrap().clone();
                async move { tool.execute(input.as_object().unwrap().clone(), Signal::new()).await.unwrap() }
            };
            let refusal = |result: ToolResult| {
                if result.is_error {
                    said.borrow_mut().push(result.text);
                }
            };
            let notes = |number: u32, kind: RoundKind| Round { listens: 0, ..round(number, kind, false) };
            refusal(call("judge", json!({"goal": {"loudness": -9}})).await);
            session.watch(WatchEvent::Judged(round(0, RoundKind::Start, false)));
            refusal(call("judge", json!({"change": "Limiter gain +2 dB"})).await);
            session.watch(WatchEvent::Judged(round(1, RoundKind::Judged, false)));
            refusal(call("groove", json!({"clip": "clip:1", "reference": "clip:2"})).await);
            session.watch(WatchEvent::Judged(notes(0, RoundKind::Start)));
            refusal(call("groove", json!({"apply": true})).await);
            session.watch(WatchEvent::Judged(notes(1, RoundKind::Judged)));
            session.watch(WatchEvent::Judged(round(2, RoundKind::Judged, true)));
            refusal(call("groove", json!({"done": true})).await);
            refusal(call("judge", json!({"done": true})).await);
            session.watch(WatchEvent::Judged(round(3, RoundKind::Done, true)));
            emit(KernelEvent::Text { text: "Judged it.".into() })?;
            Ok(complete())
        }
        .boxed_local()
    });
    let h = harness(Some(run), |_| {});
    h.observation.borrow_mut().tools =
        vec![Rc::new(Guarded { name: "judge", ran: ran.clone() }), Rc::new(Guarded { name: "groove", ran: ran.clone() })];
    *held.borrow_mut() = Some((h.session.clone(), h.record.clone()));
    h.session.start().await.unwrap();
    h.session.submit("/loop master this to -9 LUFS", None).await.unwrap();
    assert!(refused.borrow().is_empty(), "{:?}", refused.borrow());
    assert_eq!(*ran.borrow(), ["judge goal", "judge change", "groove clip,reference", "groove apply", "groove done", "judge done"]);
    let rounds = h.events.borrow().iter().rev().find_map(|event| match event {
        SessionEvent::Loop(status) if status.state == LoopState::Done => Some(status.rounds),
        _ => None,
    });
    assert_eq!(rounds, Some(2), "the judge's two rounds, not the groove's");
    h.session.close().await.unwrap();
});
local_test!(a_loops_checklist_and_end_are_kumis_and_once_over_only_the_runs_end_goes_through, {
    let ran = Rc::new(RefCell::new(vec![]));
    let refused = Rc::new(RefCell::new(vec![]));
    let held = Rc::new(RefCell::new(None::<(Session, Rc<Record>)>));
    let (active, said) = (held.clone(), refused.clone());
    let run: Run = Rc::new(move |input, _, emit| {
        let (session, record) = active.borrow().clone().unwrap();
        let said = said.clone();
        async move {
            if !input.starts_with("[Kumi loop] master this to -9 LUFS") {
                emit(KernelEvent::Text { text: "Done.".into() })?;
                return Ok(complete());
            }
            let tools = record.created.borrow().last().unwrap().tools.clone();
            let call = |name: &str, input: Value| {
                let tool = tools.iter().find(|tool| tool.name() == name).unwrap().clone();
                async move { tool.execute(input.as_object().unwrap().clone(), Signal::new()).await.unwrap() }
            };
            let refusal = |result: ToolResult| {
                if result.is_error {
                    said.borrow_mut().push(result.text);
                }
            };
            // A run starts and a change is judged: the loop holds its checklist and its end.
            refusal(call("judge", json!({"goal": {"loudness": -9}})).await);
            session.watch(WatchEvent::Judged(round(0, RoundKind::Start, false)));
            refusal(call("judge", json!({"change": "Limiter gain +2 dB"})).await);
            session.watch(WatchEvent::Judged(round(1, RoundKind::Judged, false)));
            refusal(call("judge", json!({"goal": {"loudness": -10}})).await);
            refusal(call("judge", json!({"done": true})).await);
            // Met: the loop is over, and only the run's end is judged.
            session.watch(WatchEvent::Judged(round(2, RoundKind::Judged, true)));
            refusal(call("tune", json!({"device": "d1", "how": "home"})).await);
            refusal(call("judge", json!({"change": "one more"})).await);
            refusal(call("judge", json!({"done": true})).await);
            session.watch(WatchEvent::Judged(round(3, RoundKind::Done, true)));
            emit(KernelEvent::Text { text: "Judged it.".into() })?;
            Ok(complete())
        }
        .boxed_local()
    });
    let h = harness(Some(run), |_| {});
    h.observation.borrow_mut().tools =
        vec![Rc::new(Guarded { name: "judge", ran: ran.clone() }), Rc::new(Guarded { name: "tune", ran: ran.clone() })];
    *held.borrow_mut() = Some((h.session.clone(), h.record.clone()));
    h.session.start().await.unwrap();
    h.session.submit("/loop master this to -9 LUFS", None).await.unwrap();
    assert_eq!(*ran.borrow(), ["judge goal", "judge change", "judge done"]);
    let refused = refused.borrow().clone();
    assert_eq!(refused.len(), 4, "{refused:?}");
    assert!(refused[0].contains("already has its checklist"), "{}", refused[0]);
    assert!(refused[1].contains("Kumi's loop isn't over"), "{}", refused[1]);
    assert!(refused[2].contains("Kumi's loop is over: every item") && refused[3].contains("Kumi's loop is over"), "{refused:?}");
    // Its end ends it: no more rounds asked for.
    assert_eq!(h.record.calls.borrow().len(), 1);
    assert!(h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Loop(status) if status.state == LoopState::Done)));
    h.session.close().await.unwrap();
});
local_test!(a_turn_that_only_measured_starts_no_loop_and_a_measured_loop_request_isnt_a_search, {
    let held = Rc::new(RefCell::new(None::<Session>));
    let active = held.clone();
    let run: Run = Rc::new(move |input, _, emit| {
        let session = active.borrow().clone().unwrap();
        async move {
            if !input.starts_with("[Kumi loop]") {
                session.watch(WatchEvent::Judged(round(0, RoundKind::Start, false)));
            }
            emit(KernelEvent::Text { text: "It reads -12 LUFS.".into() })?;
            Ok(complete())
        }
        .boxed_local()
    });
    let h = harness(Some(run), |_| {});
    *held.borrow_mut() = Some(h.session.clone());
    *h.record.goal_rig.borrow_mut() = Some(Rc::new(SearchRig::new(vec![50.])));
    h.session.start().await.unwrap();
    h.session.submit("how far off -9 LUFS is the master?", None).await.unwrap();
    assert_eq!(h.record.calls.borrow().len(), 1, "no loop: nothing was changed");
    assert!(!h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Loop(_))));
    // Mastering toward a reference runs in judged rounds, not the knob search.
    h.session.submit("/loop master this to match the reference.wav", None).await.unwrap();
    assert!(h.record.goal_requests.borrow().is_empty());
    assert!(h.record.calls.borrow()[1].starts_with("[Kumi loop] master this to match the reference.wav"), "{:?}", h.record.calls.borrow());
    h.session.close().await.unwrap();
});
local_test!(control_words_never_start_a_goal_or_a_loop_and_an_unfinished_goal_is_replaced_only_when_asked, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_objective_store(dir.path().join("goals"));
    let h = harness(Some(auditing(&["CONTINUE: raise the limiter"])), |o| {
        o.objectives = Some(store.clone());
        o.objective_budget = Some(ObjectiveBudget { turns: 1, ..OBJECTIVE_BUDGET });
    });
    h.session.start().await.unwrap();
    h.session.goal(Some("get the master to -9 LUFS")).await.unwrap();
    assert_eq!(objectives(&h).pop().unwrap().state, ObjectiveState::Paused);
    let calls = || h.record.calls.borrow().len();
    assert_eq!(calls(), 2);
    h.session.goal(Some("Pause.")).await.unwrap();
    assert!(h.notice("There's no goal running to pause."));
    h.session.goal(Some("edit")).await.unwrap_err();
    h.session.submit("/loop End!", None).await.unwrap();
    assert!(h.notice("There's no loop to stop."));
    h.session.submit("/loop pause", None).await.unwrap();
    assert!(h.notice("There's no loop running to pause."));
    h.session.submit("/loop Cancel", None).await.unwrap();
    h.session.goal(Some("new:")).await.unwrap_err();
    assert_eq!(calls(), 2, "none of them ran anything");
    assert_eq!(objectives(&h).pop().unwrap().objective, "get the master to -9 LUFS");
    // Another goal asks first; the same words again replace it. Its own words carry it on.
    h.session.goal(Some("make the bass louder")).await.unwrap();
    assert!(h.notice("This Set has an unfinished goal: “get the master to -9 LUFS” (1 turn so far)"));
    assert_eq!(calls(), 2);
    h.session.goal(Some("resume.")).await.unwrap();
    assert!(
        h.record.calls.borrow()[2].starts_with("[Kumi goal] get the master to -9 LUFS\nNot there yet"),
        "{:?}",
        h.record.calls.borrow()
    );
    h.session.goal(Some("Get the master to -9 LUFS.")).await.unwrap();
    assert!(h.record.calls.borrow()[4].starts_with("[Kumi goal] get the master to -9 LUFS\nNot there yet"));
    h.session.goal(Some("make the bass louder")).await.unwrap();
    assert_eq!(calls(), 6, "asked first");
    h.session.goal(Some("make the bass louder")).await.unwrap();
    assert!(h.record.calls.borrow()[6].starts_with("[Kumi goal] make the bass louder"), "{:?}", h.record.calls.borrow());
    // "new" is a goal's word; "new:" replaces at once.
    h.session.goal(Some("new chords for the bridge")).await.unwrap();
    assert!(h.notice("This Set has an unfinished goal: “make the bass louder”"));
    assert_eq!(calls(), 8);
    h.session.goal(Some("New: make the kick punchier")).await.unwrap();
    assert!(h.record.calls.borrow()[8].starts_with("[Kumi goal] make the kick punchier"), "{:?}", h.record.calls.borrow());
    h.session.close().await.unwrap();
});
local_test!(a_goal_whose_check_fails_is_kept_paused_and_blocked_on_what_the_producer_must_fix, {
    let cases = [
        (
            KumiError::new(FailureKind::Auth, "Not signed in to Anthropic."),
            Verdict::Blocked,
            Some("sign in again (/login), then /goal resume"),
        ),
        (
            KumiError::new(FailureKind::Model, "That model isn't available."),
            Verdict::Blocked,
            Some("choose another model (/model), then /goal resume"),
        ),
        (KumiError::new(FailureKind::Network, "The connection dropped."), Verdict::Continue, None),
    ];
    for (error, verdict, next) in cases {
        let dir = tempfile::tempdir().unwrap();
        let store = create_objective_store(dir.path().join("goals"));
        let failing = error.clone();
        let run: Run = Rc::new(move |input, _, emit| {
            let failing = failing.clone();
            async move {
                if input.starts_with("[Kumi goal check]") {
                    return Err(failing.into());
                }
                emit(KernelEvent::Text { text: "Raised the limiter.".into() })?;
                Ok(complete())
            }
            .boxed_local()
        });
        let h = harness(Some(run), |o| o.objectives = Some(store.clone()));
        h.session.start().await.unwrap();
        h.session.goal(Some("get the master to -9 LUFS")).await.unwrap();
        assert!(h.error(&error.message), "the error is shown");
        let shown = objectives(&h).pop().unwrap();
        assert_eq!((shown.state, shown.verdict, shown.next.as_deref()), (ObjectiveState::Paused, Some(verdict), next));
        h.session.close().await.unwrap();
        let kept = kept_goal(&store, ObjectiveState::Paused).await;
        assert_eq!(kept.last.unwrap().verdict, verdict);
    }
    // Kept as running by a Kumi that closed mid-turn: it's paused, to pick up.
    let dir = tempfile::tempdir().unwrap();
    let store = create_objective_store(dir.path().join("goals"));
    let running = Objective { state: ObjectiveState::Running, ..Objective::new("make the vocal cut through", OBJECTIVE_BUDGET) };
    store.save("set-a", &running).await.unwrap();
    let h = harness(Some(auditing(&["COMPLETE: the vocal sits clear"])), |o| o.objectives = Some(store.clone()));
    project(&h, "set-a");
    h.session.start().await.unwrap();
    h.session.goal(None).await.unwrap();
    assert_eq!(objectives(&h).pop().unwrap().state, ObjectiveState::Paused);
    h.session.goal(Some("resume")).await.unwrap();
    assert_eq!(objectives(&h).pop().unwrap().state, ObjectiveState::Done);
    h.session.close().await.unwrap();
});
/// Polls the store until `place` holds the goal in `state`.
async fn kept_at(
    store: &Rc<kumi_agent::core::goal_mode::FileObjectiveStore>,
    place: &str,
    state: ObjectiveState,
) -> kumi_agent::core::goal_mode::Objective {
    for _ in 0..1000 {
        if let Some(kept) = store.load(place).await.unwrap().filter(|kept| kept.state == state) {
            return kept;
        }
        delay(2).await;
    }
    panic!("no {state:?} goal at {place}: {:?}", store.load(place).await.unwrap());
}
local_test!(a_goal_stays_with_the_set_it_began_in_and_moves_with_its_first_save, {
    // The Set it runs in is saved during the first turn (unsaved → set-a), or the model's turn looks at another Set
    // (set-a → set-b): either way it stays with its own Set.
    for (from, to, kept) in [(None, "set-a", "set-a"), (Some("set-a"), "set-b", "set-a")] {
        let dir = tempfile::tempdir().unwrap();
        let store = create_objective_store(dir.path().join("goals"));
        let observation = Rc::new(RefCell::new(None::<Rc<RefCell<Observation>>>));
        let seen = observation.clone();
        let turns = Rc::new(Cell::new(0));
        let run: Run = Rc::new(move |input, _, emit| {
            let (seen, turns) = (seen.clone(), turns.clone());
            async move {
                if input.starts_with("[Kumi goal check]") {
                    emit(KernelEvent::Text {
                        text: if turns.get() < 2 { "CONTINUE: one more" } else { "COMPLETE: it reads -9 LUFS" }.into(),
                    })?;
                    return Ok(complete());
                }
                turns.set(turns.get() + 1);
                if turns.get() == 1 {
                    seen.borrow().clone().unwrap().borrow_mut().project = Some(ProjectRef { id: to.into(), name: to.into() });
                }
                emit(KernelEvent::Text { text: "Worked.".into() })?;
                Ok(complete())
            }
            .boxed_local()
        });
        let h = harness(Some(run), |o| o.objectives = Some(store.clone()));
        *observation.borrow_mut() = Some(h.observation.clone());
        h.observation.borrow_mut().project = from.map(|id| ProjectRef { id: id.into(), name: id.into() });
        h.session.start().await.unwrap();
        h.session.goal(Some("get the master to -9 LUFS")).await.unwrap();
        h.session.close().await.unwrap();
        kept_at(&store, kept, ObjectiveState::Done).await;
        assert!(store.load("unsaved").await.unwrap().is_none(), "nothing left for the next unsaved Set");
        if to != kept {
            assert!(store.load(to).await.unwrap().is_none(), "nothing in {to}");
        }
    }
});
local_test!(the_producers_message_waits_out_the_goals_check_and_pauses_it_after_the_turn_that_took_it, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_objective_store(dir.path().join("goals"));
    let held = Rc::new(RefCell::new(None::<Session>));
    let taken = Rc::new(RefCell::new(vec![]));
    let turns = Rc::new(Cell::new(0));
    let (active, log, count) = (held.clone(), taken.clone(), turns.clone());
    let run: Run = Rc::new(move |input, _, emit| {
        let session = active.borrow().clone().unwrap();
        let (log, count) = (log.clone(), count.clone());
        async move {
            if input.starts_with("[Kumi goal check]") {
                // Said while Kumi checks: it waits for the next turn.
                log.borrow_mut().push(session.steer("stop touching the vocal"));
                emit(KernelEvent::Text { text: "CONTINUE: cut the pads at 300 Hz".into() })?;
                return Ok(complete());
            }
            count.set(count.get() + 1);
            if count.get() == 2 {
                log.borrow_mut().push(session.steer("stop touching the vocal"));
            }
            emit(KernelEvent::Text { text: "Cut the pads.".into() })?;
            Ok(complete())
        }
        .boxed_local()
    });
    let h = harness(Some(run), |o| o.objectives = Some(store.clone()));
    *held.borrow_mut() = Some(h.session.clone());
    h.session.start().await.unwrap();
    h.session.goal(Some("make the vocal cut through")).await.unwrap();
    assert_eq!(*taken.borrow(), [false, true]);
    assert_eq!(*h.record.steered.borrow(), ["stop touching the vocal"]);
    // The turn that took it answered it; then the goal waits for the producer, with no check in between.
    assert_eq!(h.record.calls.borrow().len(), 3, "{:?}", h.record.calls.borrow());
    assert!(h.notice("Goal paused after 2 turns: you stepped in · /goal resume carries on"));
    assert_eq!(objectives(&h).pop().unwrap().state, ObjectiveState::Paused);
    h.session.close().await.unwrap();
    kept_goal(&store, ObjectiveState::Paused).await;
});
local_test!(a_message_during_a_goals_loop_ends_the_loop_and_the_goal_waits, {
    let held = Rc::new(RefCell::new(None::<Session>));
    let active = held.clone();
    let run: Run = Rc::new(move |input, _, emit| {
        let session = active.borrow().clone().unwrap();
        async move {
            if input.starts_with("[Kumi goal]") {
                session.watch(WatchEvent::Judged(round(0, RoundKind::Start, false)));
                session.watch(WatchEvent::Judged(round(1, RoundKind::Judged, false)));
            } else {
                // A round of the loop inside it takes the producer's message.
                assert!(session.steer("leave the vocal alone"));
                session.watch(WatchEvent::Judged(round(2, RoundKind::Judged, false)));
            }
            emit(KernelEvent::Text { text: "Judged it.".into() })?;
            Ok(complete())
        }
        .boxed_local()
    });
    let h = harness(Some(run), |_| {});
    // As the app has the integration: in a fallback, which passes the steer on.
    h.record.wrapped.set(true);
    *held.borrow_mut() = Some(h.session.clone());
    h.session.start().await.unwrap();
    h.session.goal(Some("master this to -9 LUFS")).await.unwrap();
    let calls = h.record.calls.borrow().clone();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls[1].starts_with("[Kumi loop] Round 1."), "{}", calls[1]);
    assert!(h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Loop(status) if status.state == LoopState::Paused)));
    assert!(h.notice("Goal paused after 1 turn: you stepped in · /goal resume carries on"));
    // Live heard of it: what the loop's answer changes from then on may be the producer's, not a round's to take back.
    assert_eq!(h.record.live_steered.get(), 1);
    h.session.close().await.unwrap();
});
local_test!(a_goal_stopped_during_its_check_reads_nothing_from_the_half_answer, {
    for stopped in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let store = create_objective_store(dir.path().join("goals"));
        let run: Run = Rc::new(|input, signal, emit| {
            async move {
                if input.starts_with("[Kumi goal check]") {
                    emit(KernelEvent::Text { text: "CONTINUE: cut".into() })?;
                    signal.cancelled().await;
                    return Ok(cancelled());
                }
                emit(KernelEvent::Text { text: "Raised the limiter.".into() })?;
                Ok(complete())
            }
            .boxed_local()
        });
        // One turn's budget: a half answer read as a check would end it "out of budget".
        let h = harness(Some(run), |o| {
            o.objectives = Some(store.clone());
            o.objective_budget = Some(ObjectiveBudget { turns: 1, ..OBJECTIVE_BUDGET });
        });
        h.session.start().await.unwrap();
        let s = h.session.clone();
        let running = tokio::task::spawn_local(async move { s.goal(Some("master this to -9 LUFS")).await });
        for _ in 0..500 {
            if h.record.calls.borrow().len() >= 2 {
                break;
            }
            delay(1).await;
        }
        if stopped {
            assert!(h.session.stop_goal().await.unwrap());
        } else {
            h.session.cancel().await.unwrap();
        }
        running.await.unwrap().unwrap();
        let last = objectives(&h).pop().unwrap();
        let state = if stopped { ObjectiveState::Done } else { ObjectiveState::Paused };
        assert_eq!((last.state, last.turns, last.verdict), (state, 0, None), "{last:?}");
        assert!(h.notice(if stopped { "Goal stopped after 0 turns" } else { "Goal paused after 0 turns · /goal resume carries on" }));
        h.session.close().await.unwrap();
    }
});
/// A judged run's listen that only measured: one item, `gap` steps off.
fn measured(number: u32, gap: f64) -> Round {
    use kumi_listening::checklist::{Change, Row};
    let row = Row {
        id: "loudness".into(),
        label: "Loudness".into(),
        unit: "LUFS".into(),
        wanted: "-9 LUFS ±0.5".into(),
        before: None,
        after: Some(-9. - gap),
        gap_before: gap,
        gap_after: gap,
        change: Change::Same,
    };
    Round { kept: None, rows: vec![row], ..round(number, RoundKind::Start, false) }
}
local_test!(a_goal_turn_that_measures_changes_and_measures_again_progresses_when_the_gap_closes, {
    let held = Rc::new(RefCell::new(None::<Session>));
    let active = held.clone();
    let turns = Rc::new(Cell::new(0u32));
    let run: Run = Rc::new(move |_, _, emit| {
        let session = active.borrow().clone().unwrap();
        let turns = turns.clone();
        async move {
            turns.set(turns.get() + 1);
            let turn = turns.get();
            // Measures, changes the Set without judging the change, measures again: a step closer each turn.
            session.watch(WatchEvent::Judged(measured(turn * 10, 6. - turn as f64)));
            session.watch(WatchEvent::Change(change(&format!("c{turn}"), "applied", turn as i64)));
            session.watch(WatchEvent::Judged(measured(turn * 10 + 1, 5. - turn as f64)));
            emit(KernelEvent::Text { text: "Raised the limiter.".into() })?;
            Ok(complete())
        }
        .boxed_local()
    });
    let h = harness(Some(run), |o| o.objective_budget = Some(ObjectiveBudget { turns: 3, idle: 2, ..OBJECTIVE_BUDGET }));
    *held.borrow_mut() = Some(h.session.clone());
    h.session.start().await.unwrap();
    h.session.goal(Some("master this to -9 LUFS")).await.unwrap();
    let last = objectives(&h).pop().unwrap();
    assert_eq!((last.verdict, last.turns), (Some(Verdict::Budget), 3), "not stuck: {last:?}");
    h.session.close().await.unwrap();
});
local_test!(the_producer_stepping_into_a_loop_can_end_it, {
    let ran = Rc::new(RefCell::new(vec![]));
    let held = Rc::new(RefCell::new(None::<(Session, Rc<Record>)>));
    let active = held.clone();
    let run: Run = Rc::new(move |input, _, emit| {
        let (session, record) = active.borrow().clone().unwrap();
        async move {
            let tools = record.created.borrow().last().unwrap().tools.clone();
            let call = |name: &str, input: Value| {
                let tool = tools.iter().find(|tool| tool.name() == name).unwrap().clone();
                async move { tool.execute(input.as_object().unwrap().clone(), Signal::new()).await.unwrap() }
            };
            if input.starts_with("[Kumi loop] master this to -9 LUFS") {
                call("judge", json!({"goal": {"loudness": -9}})).await;
                session.watch(WatchEvent::Judged(round(0, RoundKind::Start, false)));
                call("judge", json!({"change": "Limiter gain +2 dB"})).await;
                session.watch(WatchEvent::Judged(round(1, RoundKind::Judged, false)));
            } else {
                // "Stop, leave it as it is": the run may end now, and the loop with this answer.
                assert!(session.steer("stop, leave it as it is"));
                let done = call("judge", json!({"done": true})).await;
                assert!(!done.is_error, "{}", done.text);
                session.watch(WatchEvent::Judged(round(2, RoundKind::Done, false)));
            }
            emit(KernelEvent::Text { text: "Judged it.".into() })?;
            Ok(complete())
        }
        .boxed_local()
    });
    let h = harness(Some(run), |_| {});
    h.observation.borrow_mut().tools = vec![Rc::new(Guarded { name: "judge", ran: ran.clone() })];
    *held.borrow_mut() = Some((h.session.clone(), h.record.clone()));
    h.session.start().await.unwrap();
    h.session.submit("/loop master this to -9 LUFS", None).await.unwrap();
    assert_eq!(*ran.borrow(), ["judge goal", "judge change", "judge done"]);
    assert_eq!(h.record.calls.borrow().len(), 2, "no round after the one that took the message");
    assert!(h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Loop(status) if status.state == LoopState::Paused)));
    h.session.close().await.unwrap();
});
local_test!(a_goal_stopped_by_live_closing_is_offered_again_as_goal_resume, {
    let waits: Run = Rc::new(|_, signal, _| {
        async move {
            signal.cancelled().await;
            Ok(cancelled())
        }
        .boxed_local()
    });
    let h = harness(Some(waits), |_| {});
    h.session.start().await.unwrap();
    let s = h.session.clone();
    let running = tokio::task::spawn_local(async move { s.goal(Some("master this to -9 LUFS")).await });
    for _ in 0..500 {
        if !h.record.calls.borrow().is_empty() {
            break;
        }
        delay(1).await;
    }
    h.connection(ConnectionState::Disconnected, Some(DisconnectCause::Live));
    running.await.unwrap().unwrap();
    h.connection(ConnectionState::Connected, None);
    settle().await;
    assert!(h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Resend { text } if text == "/goal resume")));
    h.session.close().await.unwrap();
});
local_test!(an_unsaved_sets_goal_is_its_own_and_moves_only_with_its_own_first_save, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_objective_store(dir.path().join("goals"));
    // Unsaved Set A: a goal, paused.
    let waits: Run = Rc::new(|_, signal, _| {
        async move {
            signal.cancelled().await;
            Ok(cancelled())
        }
        .boxed_local()
    });
    let h = harness(Some(waits), |o| o.objectives = Some(store.clone()));
    h.session.start().await.unwrap();
    let s = h.session.clone();
    let running = tokio::task::spawn_local(async move { s.goal(Some("make the bass louder")).await });
    for _ in 0..500 {
        if !h.record.calls.borrow().is_empty() {
            break;
        }
        delay(1).await;
    }
    h.session.cancel().await.unwrap();
    running.await.unwrap().unwrap();
    h.session.close().await.unwrap();
    kept_goal(&store, ObjectiveState::Paused).await;
    // Kumi restarts on unsaved Set B: A's goal isn't B's, to show, resume or take along when B is saved.
    let h = harness(Some(auditing(&["COMPLETE: done"])), |o| o.objectives = Some(store.clone()));
    h.session.start().await.unwrap();
    h.session.goal(None).await.unwrap();
    assert!(h.notice("No goal yet"));
    assert!(h.events.borrow().iter().any(|e| matches!(e, SessionEvent::ObjectiveCleared)));
    h.session.goal(Some("resume")).await.unwrap_err();
    let cleared = h.events.borrow().iter().filter(|e| matches!(e, SessionEvent::ObjectiveCleared)).count();
    project(&h, "set-b");
    h.session.submit("what's in this Set?", None).await.unwrap();
    // Another Set open: the goal shown was the last one's.
    assert_eq!(h.events.borrow().iter().filter(|e| matches!(e, SessionEvent::ObjectiveCleared)).count(), cleared + 1);
    h.session.close().await.unwrap();
    assert!(store.load("set-b").await.unwrap().is_none());
    assert_eq!(store.load("unsaved").await.unwrap().unwrap().objective, "make the bass louder");
});
local_test!(an_unsaved_sets_goal_is_kept_by_lives_identity_through_a_restart_and_a_new_conversation, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_objective_store(dir.path().join("goals"));
    // Unsaved Set "live-set-1": a goal, paused.
    let waits: Run = Rc::new(|_, signal, _| {
        async move {
            signal.cancelled().await;
            Ok(cancelled())
        }
        .boxed_local()
    });
    let h = harness(Some(waits), |o| o.objectives = Some(store.clone()));
    h.observation.borrow_mut().set = Some("live-set-1".into());
    h.session.start().await.unwrap();
    let s = h.session.clone();
    let running = tokio::task::spawn_local(async move { s.goal(Some("make the bass louder")).await });
    for _ in 0..500 {
        if !h.record.calls.borrow().is_empty() {
            break;
        }
        delay(1).await;
    }
    h.session.cancel().await.unwrap();
    running.await.unwrap().unwrap();
    h.session.close().await.unwrap();
    kept_at(&store, "unsaved:live-set-1", ObjectiveState::Paused).await;
    // Kumi restarts with the Set still open: its goal is there, after a new conversation too, and stopping ends it.
    let h = harness(Some(auditing(&["COMPLETE: done"])), |o| o.objectives = Some(store.clone()));
    h.observation.borrow_mut().set = Some("live-set-1".into());
    h.session.start().await.unwrap();
    h.session.goal(None).await.unwrap();
    assert_eq!(objectives(&h).pop().unwrap().objective, "make the bass louder");
    h.session.new_conversation().await.unwrap();
    assert!(!h.events.borrow().iter().any(|e| matches!(e, SessionEvent::ObjectiveCleared)), "it's still this Set's goal");
    assert!(h.session.stop_goal().await.unwrap());
    kept_at(&store, "unsaved:live-set-1", ObjectiveState::Done).await;
    h.session.close().await.unwrap();
    // Another unsaved Set doesn't see it.
    let h = harness(None, |o| o.objectives = Some(store.clone()));
    h.observation.borrow_mut().set = Some("live-set-2".into());
    h.session.start().await.unwrap();
    h.session.goal(None).await.unwrap();
    assert!(h.notice("No goal yet"));
    h.session.close().await.unwrap();
});
local_test!(a_goal_shown_from_another_conversation_is_cleared_by_a_new_one_when_live_gave_no_identity, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_objective_store(dir.path().join("goals"));
    let waits: Run = Rc::new(|_, signal, _| {
        async move {
            signal.cancelled().await;
            Ok(cancelled())
        }
        .boxed_local()
    });
    let h = harness(Some(waits), |o| o.objectives = Some(store.clone()));
    h.session.start().await.unwrap();
    let s = h.session.clone();
    let running = tokio::task::spawn_local(async move { s.goal(Some("make the bass louder")).await });
    for _ in 0..500 {
        if !h.record.calls.borrow().is_empty() {
            break;
        }
        delay(1).await;
    }
    h.session.cancel().await.unwrap();
    running.await.unwrap().unwrap();
    // Without Live's identity, a new conversation's unsaved Set can't claim the goal: the GOAL tab is cleared.
    h.session.new_conversation().await.unwrap();
    assert!(h.events.borrow().iter().any(|e| matches!(e, SessionEvent::ObjectiveCleared)));
    h.session.close().await.unwrap();
});
local_test!(a_goal_whose_turns_change_the_set_without_judging_progresses_after_an_earlier_judged_round, {
    let held = Rc::new(RefCell::new(None::<Session>));
    let active = held.clone();
    let turns = Rc::new(Cell::new(0i64));
    let run: Run = Rc::new(move |input, _, emit| {
        let session = active.borrow().clone().unwrap();
        let turns = turns.clone();
        async move {
            if input.starts_with("[Kumi goal check]") {
                emit(KernelEvent::Text { text: "CONTINUE: the next section".into() })?;
                return Ok(complete());
            }
            // Each turn edits clips and tracks without judging them.
            turns.set(turns.get() + 1);
            session.watch(WatchEvent::Change(change(&format!("c{}", turns.get()), "applied", turns.get())));
            emit(KernelEvent::Text { text: "Built the next section.".into() })?;
            Ok(complete())
        }
        .boxed_local()
    });
    let h = harness(Some(run), |o| o.objective_budget = Some(ObjectiveBudget { turns: 3, idle: 2, ..OBJECTIVE_BUDGET }));
    *held.borrow_mut() = Some(h.session.clone());
    h.session.start().await.unwrap();
    // A round judged earlier in the session (a /loop, a judge call, an earlier goal) is no turn's reading.
    h.session.watch(WatchEvent::Judged(measured(1, 4.)));
    h.session.goal(Some("add a breakdown at bar 33")).await.unwrap();
    let last = objectives(&h).pop().unwrap();
    assert_eq!((last.verdict, last.turns), (Some(Verdict::Budget), 3), "not stuck: {last:?}");
    h.session.close().await.unwrap();
});
local_test!(a_change_told_again_with_its_picture_is_no_progress_for_a_goal, {
    let held = Rc::new(RefCell::new(None::<Session>));
    let active = held.clone();
    let turns = Rc::new(Cell::new(0i64));
    let run: Run = Rc::new(move |input, _, emit| {
        let session = active.borrow().clone().unwrap();
        let turns = turns.clone();
        async move {
            if input.starts_with("[Kumi goal check]") {
                emit(KernelEvent::Text { text: "CONTINUE: the next section".into() })?;
                return Ok(complete());
            }
            turns.set(turns.get() + 1);
            // The first turn changes the Set; later ones only see that change told again, with its curve.
            let mut told = change("c1", "applied", 1);
            if turns.get() > 1 {
                told.picture = Some(serde_json::from_value(json!({"kind":"values","values":[{"name":"Gain","to":-3.0}]})).unwrap());
            }
            session.watch(WatchEvent::Change(told));
            emit(KernelEvent::Text { text: "Looked again.".into() })?;
            Ok(complete())
        }
        .boxed_local()
    });
    let h = harness(Some(run), |o| o.objective_budget = Some(ObjectiveBudget { turns: 6, idle: 2, ..OBJECTIVE_BUDGET }));
    *held.borrow_mut() = Some(h.session.clone());
    h.session.start().await.unwrap();
    h.session.watch(WatchEvent::Judged(measured(1, 4.)));
    h.session.goal(Some("add a breakdown at bar 33")).await.unwrap();
    let last = objectives(&h).pop().unwrap();
    assert_eq!((last.verdict, last.turns), (Some(Verdict::Stuck), 3), "{last:?}");
    h.session.close().await.unwrap();
});
local_test!(a_goal_that_gets_no_closer_is_stuck_even_when_the_judge_measured_each_turn, {
    let held = Rc::new(RefCell::new(None::<Session>));
    let active = held.clone();
    let turns = Rc::new(Cell::new(0));
    let run: Run = Rc::new(move |_, _, emit| {
        let session = active.borrow().clone().unwrap();
        let turns = turns.clone();
        async move {
            turns.set(turns.get() + 1);
            // Each turn's change is judged and taken back: the gap closes by nothing.
            let number = turns.get() * 10;
            let taken_back =
                Round { kept: Some(false), why: Some("it hurt punch (crest)".into()), ..round(number, RoundKind::Judged, false) };
            session.watch(WatchEvent::Judged(taken_back));
            session.watch(WatchEvent::Judged(round(number + 1, RoundKind::Done, false)));
            emit(KernelEvent::Text { text: "Tried a limiter.".into() })?;
            Ok(complete())
        }
        .boxed_local()
    });
    let h = harness(Some(run), |o| o.objective_budget = Some(ObjectiveBudget { idle: 2, ..OBJECTIVE_BUDGET }));
    *held.borrow_mut() = Some(h.session.clone());
    h.session.start().await.unwrap();
    h.session.goal(Some("master this to -9 LUFS")).await.unwrap();
    let last = objectives(&h).pop().unwrap();
    assert_eq!((last.state, last.verdict, last.turns, last.measured), (ObjectiveState::Paused, Some(Verdict::Stuck), 2, true));
    assert!(h.notice("Goal stuck after 2 turns: 2 turns in a row got no closer"));
    // The judge measured each turn, so no self-check was asked.
    assert_eq!(h.record.calls.borrow().len(), 2);
    h.session.close().await.unwrap();
});
local_test!(loop_stop_stops_the_running_loop_before_a_paused_search_on_the_set, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_goal_store(dir.path().join("goals"));
    let mut raw = SearchRig::new(vec![55.]);
    raw.ms = 25;
    let rig = Rc::new(raw);
    let h = goal_harness(rig.clone(), true, |o| o.goals = Some(store.clone()));
    h.session.start().await.unwrap();
    let s = h.session.clone();
    let running = tokio::task::spawn_local(async move { s.submit("/loop match my reference", None).await });
    generation(&h.session, 2).await;
    h.session.cancel().await.unwrap();
    running.await.unwrap().unwrap();
    h.session.close().await.unwrap();
    assert_eq!(store.load("unsaved").await.unwrap().unwrap().status, GoalRun::Paused);
    // A judged loop runs on the same Set; /loop stop stops it, not the paused search.
    let waits: Run = Rc::new(|_, signal, _| {
        async move {
            signal.cancelled().await;
            Ok(cancelled())
        }
        .boxed_local()
    });
    let h = harness(Some(waits), |o| o.goals = Some(store.clone()));
    *h.record.goal_rig.borrow_mut() = Some(rig.clone());
    h.session.start().await.unwrap();
    let s = h.session.clone();
    let running = tokio::task::spawn_local(async move { s.submit("/loop master this to -9 LUFS", None).await });
    for _ in 0..500 {
        if !h.record.calls.borrow().is_empty() {
            break;
        }
        delay(1).await;
    }
    assert!(h.session.stop_loop().await.unwrap());
    tokio::time::timeout(Duration::from_secs(5), running).await.expect("the loop stopped").unwrap().unwrap();
    // The app hears it isn't running anymore.
    assert!(h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Loop(status) if status.state == LoopState::Paused)));
    h.session.close().await.unwrap();
    assert_eq!(store.load("unsaved").await.unwrap().unwrap().status, GoalRun::Paused, "the search is still there to pick up");
    // While Live is still being read for a new /loop, /loop stop stops that loop too.
    let h = harness(None, |o| o.goals = Some(store.clone()));
    *h.record.goal_rig.borrow_mut() = Some(rig.clone());
    h.session.start().await.unwrap();
    h.record.observe_holds.set(true);
    let observed = h.record.observations.get();
    let s = h.session.clone();
    let running = tokio::task::spawn_local(async move { s.submit("/loop master this to -9 LUFS", None).await });
    for _ in 0..500 {
        if h.record.observations.get() > observed {
            break;
        }
        delay(1).await;
    }
    assert!(h.session.stop_loop().await.unwrap());
    tokio::time::timeout(Duration::from_secs(5), running).await.expect("the loop stopped").unwrap().ok();
    assert!(h.record.calls.borrow().is_empty());
    h.record.observe_holds.set(false);
    h.session.close().await.unwrap();
    assert_eq!(store.load("unsaved").await.unwrap().unwrap().status, GoalRun::Paused, "the search is still there to pick up");
});
local_test!(a_match_whose_search_failed_still_says_what_putting_back_said, {
    let mut raw = SearchRig::new(vec![50.]);
    raw.fails = true;
    raw.put_back_says = Some("Kumi couldn't put “Drift” back as the goal found it.");
    let rig = Rc::new(raw);
    let h = match_harness(vec![Some(("Drift", 50.)), None], |o| {
        o.match_budget = Some(MatchBudget { rounds: 0, polish_ms: Some(50), ..MATCH_BUDGET });
    });
    *h.record.goal_rig.borrow_mut() = Some(rig.clone());
    h.session.start().await.unwrap();
    let _ = h.session.submit("match this reference", None).await;
    assert_eq!(rig.cleanup.borrow().as_slice(), ["close", "settle", "put back"]);
    assert!(h.notice("Kumi couldn't put “Drift” back as the goal found it."));
    h.session.close().await.unwrap();
});
local_test!(match_polish_confirms_improvement_at_full_length_and_restores_if_not_better, {
    // Exercise the full search budget independently of the host timer resolution.
    tokio::time::pause();
    for (improves, refused) in [(false, false), (true, false), (true, true), (false, true)] {
        let mut raw = SearchRig::new(vec![50.]);
        raw.values_score = improves;
        raw.settle_refusal = refused.then_some("Filter Freq changed before the settings could be applied.");
        let rig = Rc::new(raw);
        let h = match_harness(vec![Some(("Drift", 50.)), None], |o| {
            o.match_budget = Some(MatchBudget { rounds: 0, polish_ms: Some(50), ..MATCH_BUDGET });
            let random = Rc::new(RefCell::new(kumi_listening::cmaes::seeded(123)));
            o.goal_random = Some(Rc::new(move || (random.borrow_mut())()));
        });
        *h.record.goal_rig.borrow_mut() = Some(rig.clone());
        h.session.start().await.unwrap();
        h.session.submit("match this reference", None).await.unwrap();
        assert_eq!(h.record.calls.borrow().len(), 2);
        assert_eq!(rig.cleanup.borrow().as_slice(), ["close", "settle", "put back"]);
        if refused {
            let calls = h.record.calls.borrow();
            let summary = &calls[1];
            assert!(summary.contains("Filter Freq changed"), "{summary}");
            for claim in ["kept on the track", "settings are as you left them", "Drift, tuned"] {
                assert!(!summary.contains(claim), "{summary}");
            }
        } else if improves {
            assert!(h.record.calls.borrow()[1].contains("kept on the track"), "{}", h.record.calls.borrow()[1]);
            assert!(rig.settled.borrow()[0] > 0.2);
        } else {
            assert!(h.record.calls.borrow()[1].contains("none beat it at full length"));
            assert_eq!(*rig.settled.borrow(), [0.2]);
        }
        h.session.close().await.unwrap();
    }
});

struct NamesOnly;
#[async_trait(?Send)]
impl KernelTool for NamesOnly {
    fn name(&self) -> &str {
        "find_sounds"
    }
    fn description(&self) -> &str {
        "Names only"
    }
    fn input_schema(&self) -> JsonObject {
        JsonObject::new()
    }
    async fn execute(&self, _: JsonObject, _: Signal) -> Result<ToolResult, RuntimeError> {
        panic!("replaced by library")
    }
}
local_test!(taste_is_offered_in_every_session_and_the_system_text_says_so_once_songs_are_heard, {
    use kumi_listening::music::{
        database,
        folders::Walked,
        learning::{create_music, MusicOptions},
        store::{MusicStore, Stage},
        tags::{NamesFrom, Tags},
    };
    let temp = tempfile::tempdir().unwrap();
    let said = "The producer's own music is learned";
    // Nothing learned yet (nor asked): taste is offered all the same, and the system text says nothing of it.
    let music = create_music(MusicOptions::new(temp.path().join("none"), None, kumi::daw::registry::libraries()));
    let h = harness(None, |o| o.music = Some(music.clone()));
    h.session.start().await.unwrap();
    assert!(h.record.created.borrow()[0].tools.iter().any(|tool| tool.name() == "taste"));
    assert!(!h.record.created.borrow()[0].instructions.contains(said));
    h.session.close().await.unwrap();
    // Two songs heard.
    let dir = temp.path().join("music");
    let mut store = MusicStore::open(&database(&dir)).unwrap();
    let song = |n: i64| {
        let file = Walked { path: format!("/m/{n}.mp3"), folder: "/m".into(), size: 1, mtime: n, ..Default::default() };
        (file, Tags { artist: Some("A".into()), title: Some(format!("{n}")), names_from: NamesFrom::Tags, ..Default::default() })
    };
    store.write_songs(&[song(1), song(2)]).unwrap();
    for n in [1, 2] {
        let id = store.song_at(&format!("/m/{n}.mp3")).unwrap().unwrap().id;
        store.heard(id, Stage::Light, "{}", 1).unwrap();
    }
    let music = create_music(MusicOptions::new(dir, Some(vec!["/m".into()]), kumi::daw::registry::libraries()));
    for _ in 0..200 {
        if music.status().songs == 2 {
            break;
        }
        delay(10).await;
    }
    let h = harness(None, |o| o.music = Some(music.clone()));
    h.session.start().await.unwrap();
    let instructions = h.record.created.borrow()[0].instructions.clone();
    assert!(
        instructions.contains("The producer's own music is learned (2 songs): when a request leaves the style open, call taste first; never when they named a reference, specific sounds or exact values."),
        "{instructions}"
    );
    h.session.close().await.unwrap();
});
// A REAPER session's palette works with the sounds REAPER is offered, never Live's packs; and a learn that finishes
// brings what it learned into a loose palette, which the app hears (the map marks it).
local_test!(a_reaper_sessions_loose_palette_reaches_reapers_sounds_and_brings_in_what_a_learn_finds, {
    use kumi_agent::core::{palette::Gathered, store_client::StoreClient};
    use kumi_library::{create_library, sources::SourceOptions, LearnNowOptions, LibraryOptions};
    let dir = tempfile::tempdir().unwrap();
    let music = dir.path().join("home/Music/Ableton");
    let (samples, pack) = (music.join("User Library/Samples"), music.join("Factory Packs/Drum Essentials/Samples"));
    let kick = fixture::wav(&[fixture::kick(50., 0.3)], 44100);
    fixture::put(&samples.join("Kick.wav"), &kick);
    fixture::put(&samples.join("Snare.wav"), fixture::wav(&[fixture::snare(0.3)], 44100));
    fixture::put(&samples.join("Hat.wav"), fixture::wav(&[fixture::hat(0.3, 5)], 44100));
    // Live's pack has the same kick: nearer than anything, and not REAPER's.
    fixture::put(&pack.join("Pack Kick.wav"), &kick);
    let library = create_library(LibraryOptions {
        daws: kumi::daw::registry::libraries(),
        dir: dir.path().join("library").to_string_lossy().into(),
        find_sets: Some(false),
        fork: Some(false),
        delay_ms: Some(3_600_000),
        sources: Some(SourceOptions {
            home: Some(dir.path().join("home").to_string_lossy().into()),
            platform: Some("darwin".into()),
            applications: Some(dir.path().join("Applications").to_string_lossy().into()),
            ..Default::default()
        }),
        ..Default::default()
    });
    library.learn_now(LearnNowOptions::new(Signal::new())).await.unwrap();
    let store = StoreClient::new(kumi_store::Store::open(dir.path().join("kumi.db")).unwrap());
    let h = harness(None, |o| {
        o.profile = kumi_types::daw::DawProfile::REAPER;
        o.store = Some(store);
        o.library = Some(library.clone());
    });
    // The library's own name for a file of REAPER's (its folders written its way).
    let path = |name: &'static str| {
        let library = library.clone();
        async move {
            let index = library.sound_index_in(Some(kumi_types::daw::DawId::Reaper)).await.unwrap();
            let path = index.entries.iter().find(|entry| std::path::Path::new(&entry.path).file_name().unwrap() == name);
            path.map(|entry| entry.path.clone()).unwrap()
        }
    };
    let heard = || {
        h.events.borrow().iter().rev().find_map(|event| match event {
            SessionEvent::Palette { palette } => palette.as_ref().map(|palette| palette.reached.clone()),
            _ => None,
        })
    };
    let kick_path = path("Kick.wav").await;
    h.session.palette_gather(vec![Gathered { path: kick_path, name: "Kick".into(), song: false, class: None }]).await.unwrap();
    h.session.palette_command("loose 1").await.unwrap();
    let reached = heard().unwrap();
    assert!(reached.len() == 1 && !reached[0].contains("Factory Packs"), "{reached:?}: REAPER's sounds, not Live's pack's");
    // A copy of the kick in the User Library, learned: nearer than anything REAPER has, brought in once the learn's done.
    fixture::put(&samples.join("Kick Copy.wav"), &kick);
    library.learn_now(LearnNowOptions::new(Signal::new())).await.unwrap();
    let copy = path("Kick Copy.wav").await;
    for _ in 0..200 {
        if heard() == Some(vec![copy.clone()]) {
            break;
        }
        delay(25).await;
    }
    assert_eq!(heard(), Some(vec![copy]));
    h.session.close().await.unwrap();
    library.close().await;
});
local_test!(library_tools_preferences_status_and_forgetting_follow_session_lifecycle, {
    use kumi_library::{create_library, sources::SourceOptions, LibraryOptions};
    let temp = tempfile::tempdir().unwrap();
    let samples = temp.path().join("samples");
    std::fs::create_dir(&samples).unwrap();
    kumi_library::library_logs(&temp.path().to_string_lossy())
        .sounds
        .append(&[json!({"path":samples.join("Kick.wav"),"size":100,"mtime":1,"seconds":1,"features":1})])
        .await
        .unwrap();
    std::fs::write(
        temp.path().join("taste.json"),
        serde_json::to_vec(&json!({"sets":2,"at":1,"lines":[{"id":"tempo","line":"Tempo: usually 124–126 BPM"}]})).unwrap(),
    )
    .unwrap();
    let library = create_library(LibraryOptions {
        daws: kumi::daw::registry::libraries(),
        dir: temp.path().to_string_lossy().into(),
        folders: Some(vec![samples.to_string_lossy().into()]),
        find_sets: Some(false),
        fork: Some(false),
        sources: Some(SourceOptions { home: Some(temp.path().to_string_lossy().into()), ..Default::default() }),
        ..Default::default()
    });
    let h = harness(None, |o| o.library = Some(library.clone()));
    h.observation.borrow_mut().tools = vec![Rc::new(NamesOnly), Rc::new(Plan { received: Rc::new(RefCell::new(vec![])) })];
    let can = h.session.capabilities();
    assert!(can.library && can.taste && can.forget_taste);
    assert_eq!(h.session.library(), Some(library.status()));
    h.session.start().await.unwrap();
    let tools = h.record.created.borrow()[0].tools.clone();
    assert_eq!(
        tools.iter().map(|t| t.name()).collect::<Vec<_>>(),
        ["make_changes", "find_sounds", "find_presets", "my_sets", "live_manual", "vst3"]
    );
    assert!(h.record.created.borrow()[0].instructions.contains("Tempo: usually 124–126 BPM"));
    let sounds = tools.iter().find(|t| t.name() == "find_sounds").unwrap();
    let result = sounds.execute(json!({"like":"the kick in this Set"}).as_object().unwrap().clone(), Signal::new()).await.unwrap();
    assert!(result.is_error);
    assert_eq!(*h.record.audio_resolved.borrow(), ["the kick in this Set"]);
    assert_eq!(h.session.taste().await.unwrap()[0].id, "tempo");
    assert!(h.session.forget_taste("tempo").await.unwrap());
    assert!(!h.session.forget_taste("tempo").await.unwrap());
    assert!(h.session.taste().await.unwrap().is_empty());
    // The existing kernel keeps its cached preferences until it is rebuilt.
    h.session.refresh().await.unwrap();
    assert_eq!(h.record.created.borrow().len(), 1);
    h.session.reconfigure().await.unwrap();
    h.session.refresh().await.unwrap();
    assert!(!h.record.created.borrow().last().unwrap().instructions.contains("Tempo: usually"));
    h.events.borrow_mut().clear();
    library.pause();
    delay(450).await;
    assert!(h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Library(LibraryEvent { status }) if *status == library.status())));
    h.session.close().await.unwrap();
    let count = h.events.borrow().len();
    let independent = Rc::new(Cell::new(0));
    let seen = independent.clone();
    let unlisten = library.on_status(Rc::new(move |_| seen.set(seen.get() + 1)));
    library.resume();
    delay(450).await;
    assert_eq!(h.events.borrow().len(), count);
    assert!(independent.get() > 0, "the session does not own the library lifetime");
    unlisten();
    library.close().await;
    let without = harness(None, |_| {});
    let can = without.session.capabilities();
    assert!(!can.library && !can.taste && !can.forget_taste);
    assert!(without.session.library().is_none());
    without.session.close().await.unwrap();
});

local_test!(each_turn_logs_where_its_time_went, {
    use kumi_ai::timing;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("timings.jsonl");
    let fail = Rc::new(Cell::new(false));
    let failing = fail.clone();
    let h = harness(
        Some(Rc::new(move |_, _, _| {
            let fail = failing.get();
            async move {
                drop(timing::model_call("openai/gpt-test"));
                timing::tool(40);
                timing::live_request();
                timing::background(async { timing::live_request() }).await;
                timing::sent(1000);
                if fail {
                    return Err(RuntimeError::plain("model went away"));
                }
                Ok(TurnResult {
                    usage: Some(Usage { input_tokens: 900., cache_read_tokens: 600., cache_write_tokens: 250., output_tokens: 20. }),
                    ..complete()
                })
            }
            .boxed_local()
        })),
        |o| o.timings = Some(file.to_string_lossy().into_owned()),
    );
    h.session.start().await.unwrap();
    h.session.submit("make it louder", None).await.unwrap();
    fail.set(true);
    let _ = h.session.submit("and again", None).await;
    settle().await;
    let lines: Vec<Value> = std::fs::read_to_string(&file).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(lines.len(), 2, "one line a turn; starting the session isn't a turn");
    let turn = &lines[0];
    assert_eq!(
        [&turn["stop"], &turn["model"], &turn["modelCalls"], &turn["tools"], &turn["toolMs"], &turn["liveRequests"], &turn["sentBytes"]],
        [&json!("completed"), &json!("openai/gpt-test"), &json!(1), &json!(1), &json!(40), &json!(1), &json!(1000)]
    );
    assert_eq!(
        [&turn["inputTokens"], &turn["cachedTokens"], &turn["cacheWriteTokens"], &turn["outputTokens"]],
        [&json!(900), &json!(600), &json!(250), &json!(20)]
    );
    assert_eq!(lines[1]["stop"], "error");
    h.session.close().await.unwrap();
});

local_test!(a_side_question_asked_during_an_answer_isnt_part_of_its_timing, {
    use kumi_ai::timing;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("timings.jsonl");
    let gate = Rc::new(Notify::new());
    let hold = gate.clone();
    let h = harness(
        Some(Rc::new(move |_, _, _| {
            let gate = hold.clone();
            async move {
                drop(timing::model_call("openai/gpt-test"));
                timing::sent(1000);
                gate.notified().await;
                Ok(complete())
            }
            .boxed_local()
        })),
        |o| o.timings = Some(file.to_string_lossy().into_owned()),
    );
    h.session.start().await.unwrap();
    let answer = spawned(&h.session, "make it louder");
    delay(10).await;
    assert_eq!(h.session.aside("what did you change?", Rc::new(|_| {}), None).await.unwrap(), "aside");
    gate.notify_one();
    answer.await.unwrap().unwrap();
    let line: Value = serde_json::from_str(std::fs::read_to_string(&file).unwrap().trim()).unwrap();
    assert_eq!([&line["modelCalls"], &line["sentBytes"], &line["model"]], [&json!(1), &json!(1000), &json!("openai/gpt-test")]);
    h.session.close().await.unwrap();
});
local_test!(a_turn_brings_in_what_an_older_kumi_changed_beside_it_and_never_waits_for_it, {
    use kumi_agent::core::{file_sync::FileSync, store_client::StoreClient, store_import::JsonFiles};
    let dir = tempfile::tempdir().unwrap();
    let files = JsonFiles {
        memory: dir.path().join("memory.json"),
        projects: dir.path().join("projects"),
        techniques: dir.path().join("techniques.json"),
        playbook: dir.path().join("playbook.json"),
        gaps: dir.path().join("gaps.jsonl"),
    };
    std::fs::write(&files.memory, r#"{"version":1,"notes":[{"id":"p1","text":"Likes short reverbs","at":100}]}"#).unwrap();
    let db = dir.path().join("kumi.db");
    let (client, _) = StoreClient::open(db.clone(), files.clone(), 1).await.unwrap();
    let h = harness(None, |options| options.files = Some(FileSync::new(client, files.clone(), &[])));
    h.session.start().await.unwrap();
    // An older Kumi open beside this one keeps a note, while another Kumi holds the database's write lock.
    std::fs::write(
        &files.memory,
        r#"{"version":1,"notes":[{"id":"p1","text":"Likes short reverbs","at":100},{"id":"p2","text":"Works at 140","at":200}]}"#,
    )
    .unwrap();
    let other = kumi_store::Connection::open(&db).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let began = std::time::Instant::now();
    h.session.submit("hello", None).await.unwrap();
    assert!(began.elapsed() < Duration::from_secs(2), "the turn didn't wait for the look: {:?}", began.elapsed());
    assert!(!h.notice("Brought in"));
    other.execute_batch("ROLLBACK").unwrap();
    let said = tokio::time::timeout(Duration::from_secs(10), async {
        while !h.notice("Brought in changes made with the older Kumi: 1 note added.") {
            delay(10).await;
        }
    })
    .await;
    assert!(said.is_ok(), "{:?}", h.events.borrow());
});
local_test!(a_set_kumi_asked_for_keeps_the_request_and_one_opened_by_hand_stops_it_without_offering_it_again, {
    // #188: "start a new Set and build X" was cancelled by the switch it asked for, and called "Live closed".
    let h = harness(Some(hang_once()), |_| {});
    h.session.start().await.unwrap();
    let running = spawned(&h.session, "make a new set and add a track");
    settle().await;
    h.connection(ConnectionState::Disconnected, Some(DisconnectCause::AskedSet));
    settle().await;
    assert!(h.notice("Live is opening the Set; Kumi carries on once it's open."));
    assert!(!running.is_finished(), "the request carries on");
    h.connection(ConnectionState::Connected, None);
    settle().await;
    assert!(h.notice("Live has the other Set open."));
    assert!(!h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Resend { .. })));
    running.abort();
    h.session.close().await.unwrap();

    // Opened by hand while Kumi worked: the request stops (nothing lands in the other Set), and isn't
    // offered again there.
    let h = harness(Some(hang_once()), |_| {});
    h.session.start().await.unwrap();
    let running = spawned(&h.session, "widen the pads");
    settle().await;
    h.connection(ConnectionState::Disconnected, Some(DisconnectCause::Set));
    running.await.unwrap().unwrap();
    assert!(h.notice("Live is opening another Set, so Kumi stopped what it was doing"));
    h.connection(ConnectionState::Connected, None);
    settle().await;
    assert!(h.notice("Live has the other Set open."));
    assert!(!h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Resend { .. })));
    h.session.close().await.unwrap();
});
local_test!(a_busy_live_keeps_the_request_and_one_that_comes_back_with_another_set_stops_it, {
    // #256: Live too slow to answer (a big Set's changes, its own undo of a big step) was taken for another Set
    // opening, and the producer's request was cancelled, "stop loading" among them.
    let h = harness(Some(hang_once()), |_| {});
    h.session.start().await.unwrap();
    let running = spawned(&h.session, "stop loading");
    settle().await;
    h.connection(ConnectionState::Disconnected, Some(DisconnectCause::Busy));
    settle().await;
    assert!(h.notice("Live is busy and answering slowly, so Kumi is waiting for it"));
    assert!(!h.notice("Live is opening another Set"));
    assert!(!running.is_finished(), "the request carries on");
    h.connection(ConnectionState::Connected, None);
    settle().await;
    assert!(h.notice("Live is answering again."));
    assert!(!running.is_finished(), "still carrying on");
    assert!(!h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Resend { .. })));
    running.abort();
    h.session.close().await.unwrap();

    // Taken for busy, but Live comes back with another Set: then the request stops after all, since nothing it
    // does belongs in that Set.
    let h = harness(Some(hang_once()), |_| {});
    h.session.start().await.unwrap();
    let running = spawned(&h.session, "widen the pads");
    settle().await;
    h.connection(ConnectionState::Disconnected, Some(DisconnectCause::Busy));
    settle().await;
    assert!(!running.is_finished());
    h.connection(ConnectionState::Connected, Some(DisconnectCause::Set));
    running.await.unwrap().unwrap();
    assert!(h.notice("Live opened another Set while it was busy, so Kumi stopped what it was doing"));
    assert!(h.notice("Live has the other Set open."));
    h.session.close().await.unwrap();
});
local_test!(live_closing_mid_request_says_it_may_have_crashed_and_warns_before_sending_it_again, {
    // #195: Live crashed under a script Kumi ran, and Kumi said "Live closed", then offered the request
    // again as if nothing happened.
    let h = harness(Some(hang_once()), |_| {});
    h.session.start().await.unwrap();
    let running = spawned(&h.session, "record the mix");
    settle().await;
    h.connection(ConnectionState::Disconnected, Some(DisconnectCause::Live));
    running.await.unwrap().unwrap();
    assert!(h.notice("Live closed while Kumi was working in it. If it crashed, your unsaved changes may be lost"));
    h.connection(ConnectionState::Connected, None);
    settle().await;
    assert!(h.notice("Your last request stopped when Live closed, which it may have caused: check the Set before you send it again"));
    assert!(h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Resend { text } if text == "record the mix")));
    h.session.close().await.unwrap();
});
/// Kumi's undo tool, as the integration offers it: it answers with the change it undid.
struct UndoTool;
#[async_trait(?Send)]
impl KernelTool for UndoTool {
    fn name(&self) -> &str {
        "undo_change"
    }
    fn description(&self) -> &str {
        "Undo one of your changes."
    }
    fn input_schema(&self) -> JsonObject {
        json!({"type":"object"}).as_object().unwrap().clone()
    }
    async fn execute(&self, input: JsonObject, _: Signal) -> Result<ToolResult, RuntimeError> {
        Ok(ToolResult { text: json!({"undone":"Tempo 120 → 124 BPM","change":input["change"]}).to_string(), ..Default::default() })
    }
}
local_test!(the_producers_reactions_are_kept_in_kumis_database_and_kumis_own_steps_are_not, {
    use kumi_agent::core::{store_client::StoreClient, store_import::JsonFiles};
    use kumi_store::observations::{self, Kind};
    let dir = tempfile::tempdir().unwrap();
    let files = JsonFiles {
        memory: dir.path().join("memory.json"),
        projects: dir.path().join("projects"),
        techniques: dir.path().join("techniques.json"),
        playbook: dir.path().join("playbook.json"),
        gaps: dir.path().join("gaps.jsonl"),
    };
    let (client, _) = StoreClient::open(dir.path().join("kumi.db"), files, 1).await.unwrap();
    let tools = Rc::new(RefCell::new(Vec::<Rc<dyn KernelTool>>::new()));
    let session = Rc::new(RefCell::new(None::<Session>));
    let turns = Rc::new(Cell::new(0));
    let (use_tools, active, count) = (tools.clone(), session.clone(), turns.clone());
    let run: Run = Rc::new(move |_, signal, _| {
        let tools = use_tools.borrow().clone();
        let session = active.borrow().clone().unwrap();
        count.set(count.get() + 1);
        let turn = count.get();
        async move {
            let tool = |name: &str| tools.iter().find(|tool| tool.name() == name).unwrap().clone();
            let input = |value: Value| value.as_object().unwrap().clone();
            if turn == 1 {
                // Kumi takes its own change back in the turn that made it: not the producer's.
                session.watch(WatchEvent::Change(change("c1", "applied", 1)));
                tool("undo_change").execute(input(json!({"change":"c1"})), signal.clone()).await?;
                session.watch(WatchEvent::Change(change("c2", "applied", 2)));
            } else if turn == 2 {
                let noted = tool("reaction").execute(input(json!({"quote":"too wet","lean":"less","change":"c2"})), signal.clone()).await?;
                assert_eq!((noted.is_error, noted.reply.as_deref()), (false, Some("")), "noted quietly: without final, the turn goes on");
                tool("undo_change").execute(input(json!({"change":"c2"})), signal).await?;
            } else {
                // Work toward a goal has no words of the producer's, until they step in: then theirs are noted.
                let unattended = tool("reaction").execute(input(json!({"quote":"too bright","lean":"less"})), signal.clone()).await?;
                assert!(unattended.is_error, "{}", unattended.text);
                assert!(session.steer("way too bright now"));
                let noted = tool("reaction").execute(input(json!({"quote":"too bright","lean":"less"})), signal).await?;
                assert!(!noted.is_error, "{}", noted.text);
            }
            Ok(complete())
        }
        .boxed_local()
    });
    let h = harness(Some(run), |o| {
        o.store = Some(client.clone());
        let factory = o.kernel_factory.clone();
        o.kernel_factory = Rc::new(move |options| {
            *tools.borrow_mut() = options.tools.clone();
            factory(options)
        });
    });
    *session.borrow_mut() = Some(h.session.clone());
    h.observation.borrow_mut().tools.push(Rc::new(UndoTool));
    h.session.start().await.unwrap();
    h.session.submit("make it wetter", None).await.unwrap();
    h.session.submit("too wet, undo that", None).await.unwrap();
    h.session.picked(Picked::Answer { question: "Which pad?".into(), options: vec!["Warm".into(), "Glassy".into()], index: 0 });
    client.store().write_wait(|_| Ok(())).unwrap();
    let mut rows = client.store().read(|c| observations::recent(c, 10)).unwrap();
    rows.reverse();
    assert_eq!(rows.iter().map(|row| row.kind).collect::<Vec<_>>(), [Kind::Words, Kind::Undo, Kind::Pick]);
    assert_eq!(rows[0].facts, json!({"quote":"too wet","lean":"less"}));
    assert_eq!(rows[0].subject["change"], "c2");
    assert_eq!((rows[1].subject["change"].clone(), rows[1].facts["by"].clone(), rows[1].weight), (json!("c2"), json!("asked"), Some(-0.5)));
    assert_eq!(rows[2].context["requests"], json!(["make it wetter", "too wet, undo that"]));
    h.session.goal(Some("make the pad sit back")).await.unwrap();
    client.store().write_wait(|_| Ok(())).unwrap();
    let newest = client.store().read(|c| observations::recent(c, 1)).unwrap();
    assert_eq!((newest[0].kind, newest[0].facts["quote"].clone()), (Kind::Words, json!("too bright")));
    h.session.close().await.unwrap();
});
local_test!(waiting_for_a_plans_limit_stops_the_answers_clocks_but_a_lost_connection_doesnt, {
    // The kernel waits 150 ms for a plan's limit to reset, then answers: the 60 ms hour and the 40 ms quiet
    // clock both stand aside meanwhile.
    let waits = |wait: Option<WaitFor>, wait_ms: u64| -> Run {
        Rc::new(move |_, signal, emit| {
            async move {
                emit(KernelEvent::Retry { reason: "ChatGPT's plan limit".into(), wait_ms, wait, cause: None, proxy_down: false })?;
                tokio::select! {_ = signal.cancelled() => return Ok(cancelled()), _ = delay(wait_ms) => {}}
                emit(KernelEvent::Text { text: "Carried on.".into() })?;
                Ok(complete())
            }
            .boxed_local()
        })
    };
    let h = harness(Some(waits(Some(WaitFor::Limit), 150)), |o| {
        o.idle_timeout_ms = Some(40);
        o.turn_limit_ms = Some(60);
    });
    h.session.start().await.unwrap();
    h.session.submit("make it louder", None).await.unwrap();
    assert!(!h.error("had run for") && !h.error("without progress"), "{:?}", h.events.borrow());
    assert!(h
        .events
        .borrow()
        .iter()
        .any(|e| matches!(e, SessionEvent::TurnComplete { result, .. } if result.stop_reason == StopReason::Completed)));
    h.session.close().await.unwrap();
    // Offline, the tries count toward the answer's hour.
    let h = harness(Some(waits(Some(WaitFor::Offline), 150)), |o| {
        o.idle_timeout_ms = Some(1000);
        o.turn_limit_ms = Some(60);
    });
    h.session.start().await.unwrap();
    h.session.submit("make it louder", None).await.unwrap();
    assert!(h.error("this answer had run for"));
    h.session.close().await.unwrap();
});
local_test!(a_goal_blocked_on_a_question_carries_on_with_the_answer, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_objective_store(dir.path().join("goals"));
    let h = harness(
        Some(auditing(&["BLOCKED: which bus gets the limiter, the master or the drums bus?", "COMPLETE: the master reads -9 LUFS"])),
        |o| o.objectives = Some(store.clone()),
    );
    h.session.start().await.unwrap();
    h.session.goal(Some("get the master to -9 LUFS")).await.unwrap();
    let kept = kept_goal(&store, ObjectiveState::Paused).await;
    assert_eq!(kept.last.unwrap().verdict, Verdict::Blocked);
    // The answer Kumi took for the producer: the goal goes on from it, in its own loop.
    h.session.goal(Some("answer: the drums bus")).await.unwrap();
    let calls = h.record.calls.borrow().clone();
    let resumed = calls.iter().rev().find(|call| call.starts_with("[Kumi goal] get the master")).unwrap();
    assert!(resumed.contains("you asked the producer a question. Next: they answered “the drums bus”; go on from that."), "{resumed}");
    assert_eq!(objectives(&h).pop().unwrap().state, ObjectiveState::Done);
    // No answer, no goal to resume: said.
    assert!(h.session.goal(Some("answer:")).await.is_err() || h.error("Say the answer after /goal answer:"));
    h.session.close().await.unwrap();
});

const SET_A: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
const SET_B: &str = "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2";
const KEPT: &str = "mv66me0m3fa91c";
/// What Live has open: a saved Set's place, "unsaved" for a Set never saved, or nothing (Live not read).
fn live(h: &Harness, place: Option<&str>) {
    let mut o = h.observation.borrow_mut();
    o.key = place.map(|p| format!("set:{p}")).unwrap_or_else(|| "no-live".into());
    o.project = place.filter(|p| *p != "unsaved").map(|p| ProjectRef { id: p.into(), name: format!("Song {}", &p[..2]) });
    o.set = place.map(|p| format!("identity:{p}"));
}
/// A conversation kept about a Set: the producer's words carry what Kumi read of it.
fn kept_about(words: &str, origin: Option<&str>) -> SavedConversation {
    serde_json::from_value(json!({"savedAt":1,"checkpoint":{"version":1,"origin":origin,"messages":[
        {"role":"user","content":format!("{words}{OBSERVATION_MARKER}\n{{\"tracks\":[\"Bass\"]}}\n</current_observation_untrusted>")},
        {"role":"assistant","content":"done"}
    ]}}))
    .unwrap()
}
fn asks(h: &Harness) -> Vec<Option<SetAsk>> {
    h.events
        .borrow()
        .iter()
        .filter_map(|e| match e {
            SessionEvent::SetAsked { ask } => Some(ask.clone()),
            _ => None,
        })
        .collect()
}
async fn now(h: &Harness) -> ConversationNow {
    h.session.conversation_now().await.unwrap()
}
local_test!(a_conversation_taken_up_with_no_set_open_goes_on_there_and_kumi_asks_when_another_set_opens, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    let h = harness(None, |o| {
        o.conversations = Some(store.clone());
        o.resume = Some((SET_A.into(), KEPT.into()));
    });
    live(&h, None);
    h.session.start().await.unwrap();
    assert_eq!(h.words(0).unwrap()[1], "done");
    assert!(h.events.borrow().iter().any(|e| matches!(e, SessionEvent::Resumed { chosen: Some(true), .. })));
    assert_eq!((now(&h).await.id, now(&h).await.touched), (KEPT.to_string(), true));
    // It keeps saving where it's kept.
    h.session.submit("and brighter", None).await.unwrap();
    saved(store.as_ref(), SET_A, 2).await;
    // Another Set opens in Live: that Set's own conversation goes on, and Kumi asks, once.
    live(&h, Some(SET_B));
    h.session.refresh().await.unwrap();
    h.session.refresh().await.unwrap();
    let asked = asks(&h);
    assert_eq!(asked.len(), 1, "{asked:?}");
    let ask = asked[0].clone().unwrap();
    assert_eq!((ask.id.as_str(), ask.title.as_str(), ask.open.as_deref()), (KEPT, "make the bass wider", Some("Song b2")));
    assert_ne!(now(&h).await.id, KEPT);
    h.session.answer_set(SetChoice::Cancel).await.unwrap();
    assert_eq!(asks(&h).last().unwrap(), &None);
    assert_ne!(now(&h).await.id, KEPT);
    h.session.close().await.unwrap();
});
local_test!(another_sets_conversation_asks_first_and_a_copy_carries_on_here_without_what_kumi_read_there, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_B));
    h.session.start().await.unwrap();
    let before = now(&h).await.id;
    assert!(h.session.resume_conversation(KEPT).await.unwrap());
    assert_eq!(asks(&h).last().unwrap().as_ref().map(|ask| (ask.id.as_str(), ask.set.clone())), Some((KEPT, None)));
    // Nothing changes until the producer answers.
    assert_eq!(now(&h).await.id, before);
    h.session.answer_set(SetChoice::Copy).await.unwrap();
    let copy = now(&h).await;
    assert!(copy.id != KEPT && copy.id != before && copy.kept, "{copy:?}");
    assert_eq!(h.words(h.record.created.borrow().len() - 1).unwrap(), ["make the bass wider", "done"]);
    assert!(h.notice(&format!("the original stays with its Set as {KEPT}")));
    // The model hears where it is now, with the first request here only.
    h.session.submit("go on", None).await.unwrap();
    h.session.submit("and on", None).await.unwrap();
    let calls = h.record.calls.borrow().clone();
    assert!(
        calls[calls.len() - 2].contains("[Kumi] This conversation began about another Set and carries on here about “Song b2”, as a copy")
    );
    assert!(!calls[calls.len() - 1].contains("[Kumi] This conversation began"));
    // The original stays as it was, in its own Set; the copy says where it came from.
    let rows = store.all().await.unwrap();
    let row = |id: &str| rows.iter().find(|r| r.id == id).unwrap().clone();
    assert_eq!((row(KEPT).place.as_str(), row(KEPT).turns), (SET_A, 1));
    assert_eq!((row(&copy.id).place.as_str(), row(&copy.id).forked_from.as_deref()), (SET_B, Some(KEPT)));
    h.session.close().await.unwrap();
});
local_test!(an_imported_conversation_carries_on_here_in_a_copy_and_the_model_hears_it_came_from_a_file, {
    use kumi_agent::core::export::{import, json as saved_for_kumi, Options, Source};
    use kumi_types::place::IMPORTED;
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    // Saved for Kumi on another computer, then imported here.
    let elsewhere = kept_about("make the bass wider", Some("openai/gpt-test"));
    let same = |text: &str| text.to_string();
    let none = |_: &ChangeRecord| -> Option<String> { None };
    let options = Options {
        full: false,
        redact: &same,
        redacted: false,
        label: &same,
        picture: &none,
        zone: chrono::FixedOffset::east_opt(0).unwrap(),
        now: 2,
        version: "9.9.9",
    };
    let source = Source {
        id: KEPT,
        conversation: &elsewhere,
        title: "make the bass wider",
        place: Some("Their Song"),
        words: ("Live", "Set"),
        created: 1,
    };
    let imported = import(&saved_for_kumi(&source, &options), 3, "kumi").unwrap();
    store.create(IMPORTED, KEPT, &imported.conversation, Some("make the bass wider (imported)"), None).await.unwrap();
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_B));
    h.session.start().await.unwrap();
    assert!(h.session.resume_conversation(KEPT).await.unwrap());
    assert!(asks(&h).is_empty(), "a conversation from a file has no Set to open");
    let copy = now(&h).await;
    assert!(copy.id != KEPT && !copy.kept, "kept by its first request: {copy:?}");
    assert!(h.notice(&format!("the original stays as {KEPT}")));
    let checkpoint = h.record.created.borrow().last().unwrap().checkpoint.clone().unwrap();
    let said: Vec<String> = transcript_of(&checkpoint.messages).into_iter().map(|line| line.text).collect();
    assert_eq!(said, ["make the bass wider", "done"]);
    // The model hears where it came from in the conversation's system text: with every request, whatever the budget clears.
    h.session.submit("go on", None).await.unwrap();
    h.session.submit("and on", None).await.unwrap();
    let instructions = h.record.created.borrow().last().unwrap().instructions.clone();
    assert!(instructions.contains("This conversation was imported from a file"), "{instructions}");
    assert!(!h.record.calls.borrow().iter().any(|call| call.contains("imported from a file")), "it isn't the producer's words");
    // The import stays as it came; the copy, kept by the first request, is this Set's, named as the import was.
    assert_eq!(saved(store.as_ref(), SET_B, 3).await.id, copy.id);
    let rows = store.all().await.unwrap();
    let row = |id: &str| rows.iter().find(|r| r.id == id).unwrap().clone();
    assert_eq!(row(KEPT).place, IMPORTED);
    assert_eq!((row(&copy.id).place.as_str(), row(&copy.id).forked_from.as_deref()), (SET_B, Some(KEPT)));
    assert_eq!(row(&copy.id).title(), "make the bass wider (imported)");
    h.session.close().await.unwrap();
});
local_test!(an_export_says_when_its_conversation_was_last_saved_not_when_it_was_exported, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_A));
    h.session.start().await.unwrap();
    h.session.submit("make the bass wider", None).await.unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    let exported = h.session.conversation_to_export().await.unwrap();
    let rows = store.all().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].saved_at > 0);
    assert_eq!(exported.conversation.saved_at, rows[0].saved_at);
    h.session.close().await.unwrap();
});
local_test!(an_imported_conversation_taken_up_and_left_keeps_no_copy_and_its_first_request_keeps_one, {
    use kumi_types::place::IMPORTED;
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    imported_here(store.as_ref()).await;
    let copies = || async { store.all().await.unwrap().into_iter().filter(|row| row.id != KEPT).collect::<Vec<_>>() };
    // kumi -r <its id> twice, and /resume twice, each left without a request.
    for _ in 0..2 {
        let h = harness(None, |o| {
            o.conversations = Some(store.clone());
            o.resume = Some((IMPORTED.into(), KEPT.into()));
        });
        live(&h, Some(SET_B));
        h.session.start().await.unwrap();
        assert!(h.notice(&format!("the original stays as {KEPT}")));
        assert!(h.record.created.borrow().last().unwrap().instructions.contains("This conversation was imported from a file"));
        assert!(h.session.resume_conversation(KEPT).await.unwrap());
        h.session.close().await.unwrap();
    }
    assert!(copies().await.is_empty(), "taking it up keeps nothing: {:?}", copies().await);
    // A request keeps exactly one, marked as from a file, with the note.
    let h = harness(None, |o| {
        o.conversations = Some(store.clone());
        o.resume = Some((IMPORTED.into(), KEPT.into()));
    });
    live(&h, Some(SET_B));
    h.session.start().await.unwrap();
    h.session.submit("go on", None).await.unwrap();
    assert!(h.record.created.borrow().last().unwrap().instructions.contains("This conversation was imported from a file"));
    let copy = saved(store.as_ref(), SET_B, 2).await;
    h.session.close().await.unwrap();
    let kept = copies().await;
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!((kept[0].id.as_str(), kept[0].forked_from.as_deref(), kept[0].imported), (copy.id.as_str(), Some(KEPT), true));
    assert_eq!(kept[0].title(), "make the bass wider (imported)");
});
local_test!(a_chat_that_keeps_no_conversations_still_exports_what_was_said, {
    // No store: a chat without Live, started without -c or -r.
    let h = harness(None, |_| {});
    live(&h, Some(SET_B));
    h.session.start().await.unwrap();
    assert!(h.session.conversation_to_export().await.is_none(), "nothing said yet");
    h.session.submit("make the bass wider", None).await.unwrap();
    let exported = h.session.conversation_to_export().await.unwrap();
    assert_eq!((exported.title.as_str(), exported.created, exported.conversation.saved_at), ("make the bass wider", 0, 0), "never kept");
    let said: Vec<String> = transcript_of(&exported.conversation.checkpoint.messages).into_iter().map(|line| line.text).collect();
    assert_eq!(said, ["make the bass wider"]);
    assert_eq!(exported.set.as_deref(), Some("Song b2"));
    assert!(!h.record.created.borrow().last().unwrap().instructions.contains("imported from a file"));
    h.session.close().await.unwrap();
});
/// A conversation exported on another computer and imported here, kept where `kumi import` keeps it.
async fn imported_here(store: &dyn ConversationStore) {
    use kumi_agent::core::export::{import, json as saved_for_kumi, Options, Source};
    use kumi_types::place::IMPORTED;
    let elsewhere = kept_about("make the bass wider", Some("openai/gpt-test"));
    let same = |text: &str| text.to_string();
    let none = |_: &ChangeRecord| -> Option<String> { None };
    let options = Options {
        full: false,
        redact: &same,
        redacted: false,
        label: &same,
        picture: &none,
        zone: chrono::FixedOffset::east_opt(0).unwrap(),
        now: 2,
        version: "9.9.9",
    };
    let source = Source {
        id: KEPT,
        conversation: &elsewhere,
        title: "make the bass wider",
        place: Some("Their Song"),
        words: ("Live", "Set"),
        created: 1,
    };
    let imported = import(&saved_for_kumi(&source, &options), 3, "kumi").unwrap();
    store.create(IMPORTED, KEPT, &imported.conversation, Some("make the bass wider (imported)"), None).await.unwrap();
}
/// `kumi -r <imported id>` (or `-c` when the import is the latest): the copy goes on, and Kumi asks nothing.
async fn taken_up_at_start(place: Option<&str>) {
    use kumi_types::place::IMPORTED;
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    imported_here(store.as_ref()).await;
    let h = harness(None, |o| {
        o.conversations = Some(store.clone());
        o.resume = Some((IMPORTED.into(), KEPT.into()));
    });
    live(&h, place);
    h.session.start().await.unwrap();
    assert!(asks(&h).is_empty(), "a conversation from a file has no Set to open");
    let copy = now(&h).await;
    assert_ne!(copy.id, KEPT, "the import goes on in a copy");
    assert!(h.notice(&format!("the original stays as {KEPT}")));
    let created = h.record.created.borrow().last().cloned().unwrap();
    let said: Vec<String> = transcript_of(&created.checkpoint.unwrap().messages).into_iter().map(|line| line.text).collect();
    assert_eq!(said, ["make the bass wider", "done"]);
    assert!(created.instructions.contains("This conversation was imported from a file"));
    h.session.submit("go on", None).await.unwrap();
    let kept_in = place.unwrap_or("unsaved");
    assert_eq!(saved(store.as_ref(), kept_in, 2).await.id, copy.id);
    let rows = store.all().await.unwrap();
    let row = |id: &str| rows.iter().find(|r| r.id == id).unwrap().clone();
    assert_eq!(row(KEPT).place, IMPORTED, "the import stays as it came");
    assert_eq!((row(&copy.id).place.as_str(), row(&copy.id).forked_from.as_deref(), row(&copy.id).imported), (kept_in, Some(KEPT), true));
    h.session.close().await.unwrap();
}
local_test!(an_imported_conversation_asked_for_as_kumi_starts_goes_on_in_a_copy_in_the_open_set, {
    taken_up_at_start(Some(SET_B)).await;
});
local_test!(an_imported_conversation_asked_for_as_kumi_starts_goes_on_in_a_copy_without_a_set, {
    taken_up_at_start(None).await;
});
local_test!(a_change_the_daw_never_confirmed_stays_unconfirmed_in_a_later_session, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    let mut kept = kept_about("make the bass wider", None);
    kept.changes = Some(
        serde_json::from_value(json!([
            {"id": "c1", "family": "mixer", "title": "Bass width 100% → 140%", "state": "applied", "at": 1},
            {"id": "c2", "family": "tempo", "title": "Tempo 120 → 124 BPM", "state": "unsure", "at": 2}
        ]))
        .unwrap(),
    );
    store.save(SET_A, KEPT, &kept).await.unwrap();
    let h = harness(None, |o| {
        o.conversations = Some(store.clone());
        o.resume = Some((SET_A.into(), KEPT.into()));
    });
    live(&h, Some(SET_A));
    h.session.start().await.unwrap();
    let exported = h.session.conversation_to_export().await.unwrap();
    let states: Vec<ChangeState> = exported.conversation.changes.unwrap().iter().map(|change| change.state).collect();
    assert_eq!(states, [ChangeState::Expired, ChangeState::Unsure]);
    h.session.close().await.unwrap();
});
local_test!(open_its_set_asks_the_daw_and_the_conversation_goes_on_once_that_set_is_open, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_B));
    h.session.start().await.unwrap();
    assert!(h.session.resume_conversation(KEPT).await.unwrap());
    h.session.answer_set(SetChoice::Open).await.unwrap();
    assert_eq!(*h.record.opened.borrow(), [SET_A]);
    assert!(h.notice("Opening its Set in Live; this conversation carries on once it's open."));
    // Live opens it: the conversation goes on there.
    live(&h, Some(SET_A));
    h.session.refresh().await.unwrap();
    assert_eq!(now(&h).await.id, KEPT);
    assert_eq!(h.words(h.record.created.borrow().len() - 1).unwrap()[1], "done");
    // Done waiting: another Set later is that Set's own, with nothing asked.
    live(&h, Some(SET_B));
    h.session.refresh().await.unwrap();
    assert_eq!(asks(&h).iter().filter(|ask| ask.is_some()).count(), 1);
    h.session.close().await.unwrap();
});
local_test!(an_unsaved_sets_conversation_goes_on_with_the_open_set_without_a_question, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save("unsaved", KEPT, &kept_about("sketch some chords", None)).await.unwrap();
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_B));
    h.session.start().await.unwrap();
    assert!(h.session.resume_conversation(KEPT).await.unwrap());
    assert!(asks(&h).is_empty());
    assert_eq!(now(&h).await.id, KEPT);
    h.session.submit("now drums", None).await.unwrap();
    // As an unsaved Set's conversation does on its first save, it moves to the open Set.
    assert_eq!(saved(store.as_ref(), SET_B, 2).await.id, KEPT);
    h.session.close().await.unwrap();
});
local_test!(a_conversation_another_open_kumi_has_goes_on_here_in_a_copy_until_that_kumi_is_gone, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    // Another Kumi (its own store and lock handle) has it open.
    let other = create_conversation_store(dir.path());
    assert_eq!(other.claim(SET_A, KEPT), Claim::Ours);
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_A));
    h.session.start().await.unwrap();
    assert!(h.notice("Another Kumi window has this conversation open, so this one carries on in a copy"));
    let copy = now(&h).await.id;
    assert_ne!(copy, KEPT);
    assert_eq!(h.words(0).unwrap()[1], "done");
    h.session.submit("and brighter", None).await.unwrap();
    saved(store.as_ref(), SET_A, 2).await;
    let rows = store.all().await.unwrap();
    assert_eq!(rows.iter().find(|r| r.id == copy).unwrap().forked_from.as_deref(), Some(KEPT));
    assert_eq!(rows.iter().find(|r| r.id == KEPT).unwrap().turns, 1);
    h.session.close().await.unwrap();
    // That Kumi closed, or crashed, and the system let go: asked for, the conversation is this one's again.
    drop(other);
    let h = harness(None, |o| {
        o.conversations = Some(store.clone());
        o.resume = Some((SET_A.into(), KEPT.into()));
    });
    live(&h, Some(SET_A));
    h.session.start().await.unwrap();
    assert!(!h.notice("Another Kumi window"));
    assert_eq!(now(&h).await.id, KEPT);
    h.session.close().await.unwrap();
});
local_test!(a_fork_goes_on_with_a_new_id_and_the_same_words_and_changes_and_the_original_stays, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_A));
    h.session.start().await.unwrap();
    // Nothing to copy yet.
    assert_eq!(h.session.fork_conversation(None).await.unwrap(), None);
    h.session.watch(WatchEvent::Change(change("c1", "applied", 1)));
    h.session.submit("turn the bass down", None).await.unwrap();
    let before = now(&h).await.id;
    let made = h.record.created.borrow().len();
    let id = h.session.fork_conversation(Some("Bass, take two")).await.unwrap().unwrap();
    assert!(h.notice(&format!("Forked; the original stays as {before}.")));
    let fork = now(&h).await;
    assert_eq!((fork.id.as_str(), fork.title.as_str(), fork.kept, fork.touched), (id.as_str(), "Bass, take two", true, true));
    // The same answer goes on: no new model session, and the change is still this run's to undo.
    assert_eq!(h.record.created.borrow().len(), made);
    h.session.submit("and the kick", None).await.unwrap();
    let mut copy = None;
    for _ in 0..1000 {
        copy = store.load(SET_A, &id).await.unwrap().filter(|kept| kept.turns == Some(2));
        if copy.is_some() {
            break;
        }
        delay(2).await;
    }
    let copy = copy.unwrap();
    assert_eq!(copy.changes.unwrap()[0].state, ChangeState::Applied);
    assert_eq!(store.load(SET_A, &before).await.unwrap().unwrap().turns, Some(1));
    let rows = store.all().await.unwrap();
    assert_eq!(rows.iter().find(|r| r.id == id).unwrap().forked_from.as_deref(), Some(before.as_str()));
    h.session.close().await.unwrap();
});
local_test!(a_name_goes_with_the_first_save_and_kept_ones_are_pinned_renamed_or_deleted_but_not_the_one_going_on, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_A));
    h.session.start().await.unwrap();
    assert!(h.session.rename_conversation(None, Some("Night drive")).await.unwrap());
    let named = now(&h).await;
    assert_eq!((named.title.as_str(), named.kept, named.touched), ("Night drive", false, false));
    h.session.submit("hello", None).await.unwrap();
    saved(store.as_ref(), SET_A, 1).await;
    let first = now(&h).await;
    assert_eq!((first.title.as_str(), first.kept, first.touched), ("Night drive", true, true));
    assert!(matches!(h.session.find_conversation("NIGHT DRIVE").await.unwrap(), ConversationMatch::One(row) if row.id == first.id));
    h.session.new_conversation().await.unwrap();
    h.session.submit("another", None).await.unwrap();
    saved(store.as_ref(), SET_A, 1).await;
    assert!(h.session.rename_conversation(Some(&first.id), Some("Night drive, first")).await.unwrap());
    assert!(h.session.pin_conversation(&first.id, true).await.unwrap());
    let all = h.session.all_conversations().await.unwrap();
    let row = all.iter().find(|r| r.id == first.id).unwrap();
    assert_eq!((row.title().as_str(), row.pinned, row.current), ("Night drive, first", true, false));
    let going = now(&h).await.id;
    assert!(all.iter().any(|r| r.current && r.id == going));
    assert!(h.session.delete_conversation(&going).await.unwrap_err().to_string().contains("going on now"));
    assert!(h.session.delete_conversation(&first.id).await.unwrap());
    assert_eq!(h.session.find_conversation(&first.id).await.unwrap(), ConversationMatch::None);
    h.session.close().await.unwrap();
});
local_test!(a_conversation_had_with_another_model_says_so_once_and_this_model_carries_on, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", Some("openai/gpt-x"))).await.unwrap();
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    *h.record.origin.borrow_mut() = Some("anthropic/claude-y".into());
    live(&h, Some(SET_A));
    h.session.start().await.unwrap();
    h.session.reconnect().await.unwrap();
    let said =
        |text: &str| h.events.borrow().iter().filter(|e| matches!(e, SessionEvent::Notice { message } if message.contains(text))).count();
    assert_eq!(said("This conversation was with gpt-x; it carries on with claude-y (/model changes it)."), 1);
    // Carried on at the start without a request, it isn't the run's to name at the end.
    assert!(!now(&h).await.touched);
    h.session.close().await.unwrap();
});
local_test!(with_live_away_a_chosen_conversation_goes_on_and_kumi_asks_once_live_is_back_with_another_set, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_B));
    h.session.start().await.unwrap();
    // Live goes away: the look without it still names the last Set, but none is open to ask about.
    {
        let mut o = h.observation.borrow_mut();
        o.key = "no-live".into();
        o.set = None;
    }
    h.session.refresh().await.unwrap();
    assert!(h.session.resume_conversation(KEPT).await.unwrap());
    assert!(asks(&h).is_empty());
    assert_eq!(now(&h).await.id, KEPT);
    live(&h, Some(SET_B));
    h.session.refresh().await.unwrap();
    assert_eq!(asks(&h).iter().flatten().map(|ask| ask.id.as_str()).collect::<Vec<_>>(), [KEPT]);
    h.session.close().await.unwrap();
});
local_test!(a_conversation_chosen_in_its_own_set_holds_until_another_set_opens, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    store.save(SET_A, "mv66me0m9newer", &kept_about("tighten the drums", None)).await.unwrap();
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_A));
    h.session.start().await.unwrap();
    assert_eq!(now(&h).await.id, "mv66me0m9newer");
    assert!(h.session.resume_conversation(KEPT).await.unwrap());
    assert!(asks(&h).is_empty());
    // Taken up, it's this Set's latest (a slow disk saves it a moment later).
    let mut latest = None;
    for _ in 0..1000 {
        latest = store.current(SET_A).await.unwrap().map(|kept| kept.id);
        if latest.as_deref() == Some(KEPT) {
            break;
        }
        delay(2).await;
    }
    assert_eq!(latest.as_deref(), Some(KEPT));
    // Read again, reconnected: still the one chosen.
    h.session.refresh().await.unwrap();
    h.session.reconnect().await.unwrap();
    assert_eq!(now(&h).await.id, KEPT);
    // Another Set opens: its own; back in this one, the one chosen is this Set's latest.
    live(&h, Some(SET_B));
    h.session.refresh().await.unwrap();
    assert_ne!(now(&h).await.id, KEPT);
    live(&h, Some(SET_A));
    h.session.refresh().await.unwrap();
    assert_eq!(now(&h).await.id, KEPT);
    assert!(asks(&h).is_empty());
    h.session.close().await.unwrap();
});
local_test!(a_conversation_taken_up_at_the_start_is_its_sets_latest_even_when_the_first_answer_is_stopped, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_B, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    store.save(SET_B, "mv66me0m9newer", &kept_about("tighten the drums", None)).await.unwrap();
    let h = harness(Some(hang_once()), |o| {
        o.conversations = Some(store.clone());
        o.resume = Some((SET_B.into(), KEPT.into()));
    });
    live(&h, Some(SET_B));
    h.session.start().await.unwrap();
    assert_eq!(now(&h).await.id, KEPT);
    // Stopped before its first answer settles: the next request still goes on with the one chosen.
    let running = spawned(&h.session, "first");
    settle().await;
    h.session.cancel().await.unwrap();
    running.await.unwrap().unwrap();
    h.session.submit("second", None).await.unwrap();
    assert_eq!(now(&h).await.id, KEPT);
    let last = h.record.created.borrow().len() - 1;
    assert!(h.words(last).unwrap()[0].starts_with("make the bass wider"), "{:?}", h.words(last));
    // It's the Set's latest, as a conversation taken up is.
    assert_eq!(saved(store.as_ref(), SET_B, 2).await.id, KEPT);
    h.session.close().await.unwrap();
});
local_test!(another_sets_latest_conversation_is_not_the_one_going_on, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_B, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_A));
    h.session.start().await.unwrap();
    h.session.submit("hello", None).await.unwrap();
    saved(store.as_ref(), SET_A, 1).await;
    let going = now(&h).await.id;
    // B's latest (as an exit names it) is found, and isn't taken for this one.
    let ConversationMatch::One(row) = h.session.find_conversation(KEPT).await.unwrap() else { panic!() };
    assert!(!row.current);
    let ConversationMatch::One(row) = h.session.find_conversation(&going).await.unwrap() else { panic!() };
    assert!(row.current);
    let all = h.session.all_conversations().await.unwrap();
    assert_eq!(all.iter().filter(|r| r.current).map(|r| r.id.as_str()).collect::<Vec<_>>(), [going.as_str()]);
    assert_eq!(h.session.conversations().await.unwrap().iter().filter(|r| r.current).count(), 1);
    h.session.close().await.unwrap();
});
local_test!(a_conversation_chosen_while_live_was_away_steps_aside_when_live_comes_back_on_another_set, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_B));
    h.session.start().await.unwrap();
    h.session.submit("make the pads wider", None).await.unwrap();
    saved(store.as_ref(), SET_B, 1).await;
    let own = now(&h).await.id;
    // Live goes away: the look keeps its key and the last Set's project, with no Set read and no tools.
    {
        let mut o = h.observation.borrow_mut();
        o.set = None;
        o.revision = Some("no-live".into());
    }
    h.session.refresh().await.unwrap();
    assert!(h.session.resume_conversation(KEPT).await.unwrap());
    assert_eq!(now(&h).await.id, KEPT);
    assert!(asks(&h).is_empty());
    // Live is back on B, under the same key: B's own conversation goes on, and Kumi asks about A's.
    {
        let mut o = h.observation.borrow_mut();
        o.set = Some(format!("identity:{SET_B}"));
        o.revision = None;
    }
    h.session.refresh().await.unwrap();
    assert_eq!(now(&h).await.id, own);
    assert_eq!(asks(&h).last().unwrap().as_ref().map(|ask| ask.id.as_str()), Some(KEPT));
    // A request now is B's own, and nothing of A's goes with it.
    h.session.submit("hello", None).await.unwrap();
    let last = h.record.created.borrow().len() - 1;
    assert!(h.words(last).unwrap().iter().all(|words| !words.contains("make the bass wider")), "{:?}", h.words(last));
    h.session.answer_set(SetChoice::Cancel).await.unwrap();
    assert_eq!(now(&h).await.id, own);
    assert_eq!(asks(&h).last().unwrap(), &None);
    h.session.close().await.unwrap();
});
local_test!(the_question_goes_when_the_chosen_conversations_set_opens_another_way, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_B));
    h.session.start().await.unwrap();
    assert!(h.session.resume_conversation(KEPT).await.unwrap());
    assert!(asks(&h).last().unwrap().is_some());
    // The producer opens A in Live themselves: the conversation goes on there, and the question goes.
    live(&h, Some(SET_A));
    h.session.refresh().await.unwrap();
    assert_eq!(now(&h).await.id, KEPT);
    assert_eq!(asks(&h).last().unwrap(), &None);
    // Asked again, then left for a new conversation: the question goes too.
    live(&h, Some(SET_B));
    h.session.refresh().await.unwrap();
    assert!(h.session.resume_conversation(KEPT).await.unwrap());
    assert!(asks(&h).last().unwrap().is_some());
    h.session.new_conversation().await.unwrap();
    assert_eq!(asks(&h).last().unwrap(), &None);
    h.session.close().await.unwrap();
});
local_test!(another_daws_words_are_its_own_in_what_kumi_says_about_another_place, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    h.record.plain_words.set(true);
    live(&h, Some(SET_B));
    h.session.start().await.unwrap();
    assert!(h.session.resume_conversation(KEPT).await.unwrap());
    let ask = asks(&h).last().unwrap().clone().unwrap();
    assert_eq!((ask.daw.as_str(), ask.noun.as_str()), ("the DAW", "project"));
    h.session.answer_set(SetChoice::Open).await.unwrap();
    assert!(h.notice("Opening its project in the DAW; this conversation carries on once it's open."));
    h.session.close().await.unwrap();
});
// Review K13: a DAW Kumi can't open places in (REAPER, Renoise) is asked as one the producer opens by hand, and
// choosing to open it says so plainly, with nothing tried.
local_test!(a_daw_kumi_cant_open_places_in_is_asked_to_open_it_by_hand, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    h.record.plain_words.set(true);
    h.record.cant_open.set(true);
    live(&h, Some(SET_B));
    h.session.start().await.unwrap();
    assert!(h.session.resume_conversation(KEPT).await.unwrap());
    let ask = asks(&h).last().unwrap().clone().unwrap();
    assert!(ask.by_hand, "{ask:?}");
    h.session.answer_set(SetChoice::Open).await.unwrap();
    assert!(h.record.opened.borrow().is_empty());
    assert!(h.notice("Open its project in the DAW, and this conversation carries on there."));
    // The producer opens it: the conversation goes on there.
    live(&h, Some(SET_A));
    h.session.refresh().await.unwrap();
    assert_eq!(now(&h).await.id, KEPT);
    h.session.close().await.unwrap();
});
local_test!(a_new_sets_conversation_stays_held_when_the_set_is_saved_before_its_first_request, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some("unsaved"));
    h.session.start().await.unwrap();
    let id = now(&h).await.id;
    // Saved (Cmd-S) before anything is asked: the same Set, now with a project.
    h.observation.borrow_mut().project = Some(ProjectRef { id: SET_A.into(), name: "Song A".into() });
    h.session.refresh().await.unwrap();
    let lock = dir.path().join(SET_A).join(format!("conversations/{id}.lock"));
    for _ in 0..1000 {
        if lock.exists() {
            break;
        }
        delay(2).await;
    }
    // Another window on that Set can't take it: it carries on in its own copy instead.
    assert_eq!(create_conversation_store(dir.path()).claim(SET_A, &id), Claim::Taken);
    h.session.close().await.unwrap();
});
local_test!(a_chat_that_keeps_no_conversations_says_nothing_of_one, {
    let h = harness(None, |_| {});
    h.session.start().await.unwrap();
    h.session.submit("hello", None).await.unwrap();
    assert!(!h.session.capabilities().conversations);
    assert!(h.session.conversation_now().await.is_none());
    h.session.new_conversation().await.unwrap();
    assert!(h.notice("New conversation."));
    assert!(!h.notice("The last one is kept"));
    h.session.close().await.unwrap();
});
local_test!(a_conversation_whose_lock_cant_be_had_goes_on_all_the_same, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    // Its lock can be neither taken nor written (here, a folder): asked for, it goes on, held by nobody.
    std::fs::create_dir(dir.path().join(SET_A).join(format!("conversations/{KEPT}.lock"))).unwrap();
    let h = harness(None, |o| {
        o.conversations = Some(store.clone());
        o.resume = Some((SET_A.into(), KEPT.into()));
    });
    live(&h, Some(SET_A));
    h.session.start().await.unwrap();
    assert_eq!(now(&h).await.id, KEPT);
    assert!(!h.notice("Another Kumi window"));
    h.session.submit("and brighter", None).await.unwrap();
    assert_eq!(saved(store.as_ref(), SET_A, 2).await.id, KEPT);
    h.session.close().await.unwrap();
});
local_test!(a_conversation_asked_for_once_live_closes_goes_on_without_a_question, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_B));
    h.session.start().await.unwrap();
    h.session.submit("make the pads wider", None).await.unwrap();
    saved(store.as_ref(), SET_B, 1).await;
    let own = now(&h).await.id;
    // Live closes, and nothing looks at it again before the producer asks for A's conversation: no Set is open.
    {
        let mut o = h.observation.borrow_mut();
        o.set = None;
        o.revision = Some("no-live".into());
    }
    h.connection(ConnectionState::Disconnected, Some(DisconnectCause::Live));
    settle().await;
    assert!(h.session.resume_conversation(KEPT).await.unwrap());
    assert!(asks(&h).is_empty(), "{:?}", asks(&h));
    assert_eq!(now(&h).await.id, KEPT);
    // Live comes back with B, under the same key: B's own conversation goes on, and Kumi asks about A's.
    {
        let mut o = h.observation.borrow_mut();
        o.set = Some(format!("identity:{SET_B}"));
        o.revision = None;
    }
    h.connection(ConnectionState::Connected, None);
    for _ in 0..1000 {
        if asks(&h).last().is_some_and(Option::is_some) {
            break;
        }
        delay(2).await;
    }
    assert_eq!(now(&h).await.id, own);
    assert_eq!(asks(&h).last().unwrap().as_ref().map(|ask| ask.id.as_str()), Some(KEPT));
    h.session.close().await.unwrap();
});
local_test!(a_conversation_asked_for_while_live_was_away_says_it_carries_on_when_its_set_opens, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_B));
    h.session.start().await.unwrap();
    {
        let mut o = h.observation.borrow_mut();
        o.set = None;
        o.revision = Some("no-live".into());
    }
    h.connection(ConnectionState::Disconnected, Some(DisconnectCause::Live));
    settle().await;
    assert!(h.session.resume_conversation(KEPT).await.unwrap());
    // Live opens A, the conversation's own Set: it carries on there, and says so.
    live(&h, Some(SET_A));
    h.connection(ConnectionState::Connected, None);
    for _ in 0..1000 {
        if h.notice("The open Set changed") {
            break;
        }
        delay(2).await;
    }
    assert_eq!(now(&h).await.id, KEPT);
    assert!(asks(&h).iter().all(Option::is_none), "{:?}", asks(&h));
    assert!(h.notice("The open Set changed; continuing your conversation about"));
    assert!(!h.notice("starting a fresh conversation"));
    h.session.submit("and brighter", None).await.unwrap();
    let last = h.record.created.borrow().len() - 1;
    assert!(h.words(last).unwrap().iter().any(|words| words.contains("make the bass wider")), "{:?}", h.words(last));
    h.session.close().await.unwrap();
});
local_test!(looking_at_a_conversation_with_another_model_leaves_it_as_kept, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    // Kept as another model had it: its reasoning (with what that model needs to read it again), its tools, a change.
    let kept: SavedConversation = serde_json::from_value(json!({"savedAt":1,"turns":1,"first":"make the bass wider",
        "checkpoint":{"version":1,"origin":"openai/gpt-x","tools":"tools-of-then","messages":[
            {"role":"user","content":"make the bass wider"},
            {"role":"assistant","content":[
                {"type":"reasoning","text":"Widen with the utility.","providerOptions":{"openai":{"reasoningEncryptedContent":"sealed"}}},
                {"type":"text","text":"Widened it to 140%."}]}]},
        "changes":[change("c1", "applied", 1)]}))
    .unwrap();
    store.save(SET_A, KEPT, &kept).await.unwrap();
    let file = dir.path().join(SET_A).join(format!("conversations/{KEPT}.json"));
    let before = std::fs::read(&file).unwrap();
    std::fs::write(dir.path().join(SET_A).join("current"), "").unwrap();
    // Taken up with another model and left without a request: Kumi says which model it was had with, and changes nothing
    // in it; it's its Set's current one.
    for _ in 0..2 {
        let h = harness(None, |o| {
            o.conversations = Some(store.clone());
            o.resume = Some((SET_A.into(), KEPT.into()));
        });
        *h.record.origin.borrow_mut() = Some("anthropic/claude-y".into());
        live(&h, Some(SET_A));
        h.session.start().await.unwrap();
        assert_eq!(now(&h).await.id, KEPT);
        let said = h
            .events
            .borrow()
            .iter()
            .filter(|e| matches!(e, SessionEvent::Notice { message } if message.contains("This conversation was with gpt-x; it carries on with claude-y")))
            .count();
        assert_eq!(said, 1);
        h.session.close().await.unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), before, "the file changed");
        assert_eq!(std::fs::read_to_string(dir.path().join(SET_A).join("current")).unwrap(), KEPT);
    }
});
local_test!(a_copy_taken_up_is_kept_from_its_first_request, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    let other = create_conversation_store(dir.path());
    assert_eq!(other.claim(SET_A, KEPT), Claim::Ours);
    let h = harness(None, |o| {
        o.conversations = Some(store.clone());
        o.resume = Some((SET_A.into(), KEPT.into()));
    });
    live(&h, Some(SET_A));
    h.session.start().await.unwrap();
    let copy = now(&h).await.id;
    assert_ne!(copy, KEPT);
    // Nothing kept for the copy yet, and the Set's latest is still the one the other window has.
    settle().await;
    assert_eq!(store.all().await.unwrap().len(), 1);
    assert_eq!(store.current(SET_A).await.unwrap().map(|c| c.id).as_deref(), Some(KEPT));
    // Its first request keeps it, as a copy of the original.
    h.session.submit("and brighter", None).await.unwrap();
    saved(store.as_ref(), SET_A, 2).await;
    let rows = store.all().await.unwrap();
    assert_eq!(rows.iter().find(|r| r.id == copy).and_then(|r| r.forked_from.clone()).as_deref(), Some(KEPT));
    h.session.close().await.unwrap();
});
/// Live closes: the look keeps its key, with no Set read and no tools.
fn live_closes(h: &Harness) {
    {
        let mut o = h.observation.borrow_mut();
        o.set = None;
        o.revision = Some("no-live".into());
    }
    h.connection(ConnectionState::Disconnected, Some(DisconnectCause::Live));
}
/// Live comes back on `place`'s Set under the key it had: Kumi looks again by itself.
async fn live_back_asking(h: &Harness, place: &str) {
    {
        let mut o = h.observation.borrow_mut();
        o.set = Some(format!("identity:{place}"));
        o.revision = None;
    }
    h.connection(ConnectionState::Connected, None);
    for _ in 0..1000 {
        if asks(h).last().is_some_and(Option::is_some) {
            break;
        }
        delay(2).await;
    }
}
local_test!(a_copy_of_a_chosen_conversation_steps_aside_for_another_set_as_the_conversation_would, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    // Another Kumi window has A's conversation open.
    let other = create_conversation_store(dir.path());
    assert_eq!(other.claim(SET_A, KEPT), Claim::Ours);
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_B));
    h.session.start().await.unwrap();
    h.session.submit("make the pads wider", None).await.unwrap();
    saved(store.as_ref(), SET_B, 1).await;
    let own = now(&h).await.id;
    // Live closes; asked for, A's conversation goes on here in a copy.
    live_closes(&h);
    settle().await;
    assert!(h.session.resume_conversation(KEPT).await.unwrap());
    let copy = now(&h).await.id;
    assert!(copy != KEPT && copy != own, "{copy}");
    assert!(h.notice("carries on in a copy"));
    assert!(asks(&h).is_empty());
    // Live is back on B under the same key: B's own conversation goes on, and Kumi asks about the copy.
    live_back_asking(&h, SET_B).await;
    assert_eq!(now(&h).await.id, own);
    let ask = asks(&h).last().unwrap().clone().unwrap();
    assert_eq!((ask.id.as_str(), ask.title.as_str()), (copy.as_str(), "make the bass wider"));
    // A request is B's own, with nothing of A's; Cancel keeps B's.
    h.session.submit("hello", None).await.unwrap();
    let last = h.record.created.borrow().len() - 1;
    assert!(h.words(last).unwrap().iter().all(|words| !words.contains("make the bass wider")), "{:?}", h.words(last));
    h.session.answer_set(SetChoice::Cancel).await.unwrap();
    assert_eq!(now(&h).await.id, own);
    h.session.close().await.unwrap();
});
local_test!(a_fork_of_a_chosen_conversation_steps_aside_for_another_set_too, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    let h = harness(None, |o| o.conversations = Some(store.clone()));
    live(&h, Some(SET_B));
    h.session.start().await.unwrap();
    h.session.submit("make the pads wider", None).await.unwrap();
    saved(store.as_ref(), SET_B, 1).await;
    let own = now(&h).await.id;
    live_closes(&h);
    settle().await;
    assert!(h.session.resume_conversation(KEPT).await.unwrap());
    assert_eq!(now(&h).await.id, KEPT);
    // Forked while Live is away: the fork goes on in A's place, as the conversation chosen.
    let fork = h.session.fork_conversation(None).await.unwrap().unwrap();
    assert_eq!(now(&h).await.id, fork);
    live_back_asking(&h, SET_B).await;
    assert_eq!(now(&h).await.id, own);
    assert_eq!(asks(&h).last().unwrap().as_ref().map(|ask| ask.id.as_str()), Some(fork.as_str()));
    h.session.answer_set(SetChoice::Cancel).await.unwrap();
    assert_eq!(now(&h).await.id, own);
    h.session.close().await.unwrap();
});
local_test!(a_copy_with_nothing_kept_yet_forks_and_starts_afresh_as_the_conversation_it_copies, {
    let dir = tempfile::tempdir().unwrap();
    let store = create_conversation_store(dir.path());
    store.save(SET_A, KEPT, &kept_about("make the bass wider", None)).await.unwrap();
    let other = create_conversation_store(dir.path());
    assert_eq!(other.claim(SET_A, KEPT), Claim::Ours);
    let h = harness(None, |o| {
        o.conversations = Some(store.clone());
        o.resume = Some((SET_A.into(), KEPT.into()));
    });
    live(&h, Some(SET_A));
    h.session.start().await.unwrap();
    let copy = now(&h).await.id;
    assert_ne!(copy, KEPT);
    // Forked before anything is asked: the copy has nothing kept, so the fork comes from the original, and says so.
    let fork = h.session.fork_conversation(None).await.unwrap().unwrap();
    assert!(h.notice(&format!("Forked; the original stays as {KEPT}.")));
    let rows = store.all().await.unwrap();
    assert_eq!(rows.iter().find(|r| r.id == fork).and_then(|r| r.forked_from.clone()).as_deref(), Some(KEPT));
    assert!(rows.iter().all(|r| r.id != copy));
    h.session.close().await.unwrap();
    // Left by /new before anything is asked, a copy isn't said to be kept.
    let h = harness(None, |o| {
        o.conversations = Some(store.clone());
        o.resume = Some((SET_A.into(), KEPT.into()));
    });
    live(&h, Some(SET_A));
    h.session.start().await.unwrap();
    assert_ne!(now(&h).await.id, KEPT);
    h.session.new_conversation().await.unwrap();
    assert!(h.notice("New conversation."));
    assert!(!h.notice("The last one is kept"));
    h.session.close().await.unwrap();
});

/// A track as the project's integration offers it to `@`.
fn offered(name: &str) -> Candidate {
    Candidate { label: name.into(), kind: CandidateKind::Track, detail: None, reference: Reference::Daw { node: named_track(name) } }
}

fn named_track(name: &str) -> PinnedNode {
    PinnedNode {
        track_ref: format!("1:track:{name}"),
        r#ref: format!("1:track:{name}"),
        node: PinKind::Track,
        name: name.into(),
        trail: vec![],
        siblings: vec![],
        track: Some(name.into()),
        live: None,
        time: None,
        layout: Some(3),
    }
}

// W5-5: a message that names things with @ sends the project's to the look, in the message's order, and puts the
// library's in the turn's context beside the project's; one that names nothing is sent as it always was.
local_test!(a_message_naming_things_with_at_sends_the_projects_to_the_look_and_the_librarys_with_it, {
    let h = harness(None, |_| {});
    h.observation.borrow_mut().context = json!({"daw": "Fixture", "references": [{"said": "@Drums", "ref": "track:1"}]}).to_string();
    h.session.start().await.unwrap();
    let (drums, hall) = (named_track("Drums"), named_track("Big Hall"));
    let references = vec![
        Reference::Daw { node: drums.clone() },
        Reference::Technique { id: "t1".into(), name: "Pump".into() },
        Reference::Daw { node: hall.clone() },
    ];
    h.session.submit_with_references("send @Drums to @Big Hall like @Pump", None, vec![], references).await.unwrap();
    let hints = h.record.hints.borrow().last().cloned().flatten().expect("the look is told what the message names");
    assert_eq!((hints.references, hints.pinned), (vec![drums, hall], None));
    let sent = h.record.calls.borrow().last().unwrap().clone();
    let observed = sent.split(OBSERVATION_MARKER).nth(1).unwrap().trim_start_matches('\n');
    let context: Value = serde_json::from_str(observed.split("\n</current_observation_untrusted>").next().unwrap()).unwrap();
    // (no technique store here: a technique is told as it was named)
    assert_eq!(context["references"], json!([{"said": "@Drums", "ref": "track:1"}, {"said": "@Pump", "technique": "Pump", "id": "t1"}]));
    assert!(sent.starts_with("send @Drums to @Big Hall like @Pump"), "{sent}");
    h.session.submit("make it louder", None).await.unwrap();
    assert_eq!(h.record.hints.borrow().last().cloned().flatten(), None);
    let sent = h.record.calls.borrow().last().unwrap().clone();
    assert!(sent.contains(&h.observation.borrow().context), "the look as the integration gave it: {sent}");
});

// W5-5: what @ offers is read as its list opens and kept while the producer types, then read again after the next look;
// through the fallback the app wraps an integration in too.
local_test!(what_at_offers_is_read_as_its_list_opens_and_again_after_a_look, {
    for wrapped in [false, true] {
        let h = harness(None, |_| {});
        h.record.wrapped.set(wrapped);
        *h.record.offered.borrow_mut() = vec![offered("Drums"), offered("Bass")];
        h.session.start().await.unwrap();
        let labels = |found: Vec<Candidate>| found.into_iter().map(|candidate| candidate.label).collect::<Vec<_>>();
        assert_eq!(labels(h.session.references("", 0).await.unwrap()), ["Drums", "Bass"], "wrapped: {wrapped}");
        assert_eq!(labels(h.session.references("ba", 50).await.unwrap()), ["Bass"]);
        assert_eq!(h.record.offers.get(), 1, "typing asks the integration nothing");
        h.session.submit("hello", None).await.unwrap();
        h.record.offered.borrow_mut().push(offered("Bass 2"));
        assert_eq!(labels(h.session.references("ba", 50).await.unwrap()), ["Bass", "Bass 2"]);
        assert_eq!(h.record.offers.get(), 2, "read again after the look");
    }
});

/// A real session on a thread of its own, started, asked (an answer with a step), looked at again and closed through its
/// handle. Its reads are read inside every event it says (the handle's snapshot), so a read needing a borrow the session
/// held as it spoke would end it: none does, and at each change of state the reads say what the event did.
#[tokio::test(flavor = "current_thread")]
async fn a_real_session_on_a_thread_of_its_own_answers_through_its_handle() {
    use kumi_agent::core::{
        protocol::{op, SessionHandle},
        threaded::{Build, Built, Threaded},
    };
    tokio::task::LocalSet::new()
        .run_until(async {
            let build: Build = Box::new(|emit| {
                async move {
                    let run: Run = Rc::new(|_, _, emit| {
                        async move {
                            emit(KernelEvent::Text { text: "hello".into() })?;
                            emit(KernelEvent::ToolStart { id: "t1".into(), name: "read_fixture".into() })?;
                            emit(KernelEvent::ToolEnd { id: "t1".into(), name: "read_fixture".into(), elapsed_ms: 3, is_error: false })?;
                            Ok(TurnResult {
                                usage: Some(Usage { input_tokens: 5., output_tokens: 2., ..Default::default() }),
                                ..complete()
                            })
                        }
                        .boxed_local()
                    });
                    let h = harness(Some(run), |options| options.on_event = emit);
                    let session = kumi_agent::core::protocol::InProcess::new(Rc::new(h.session.clone()));
                    // What the harness keeps for its fakes lives as long as the session does.
                    Ok(Built { session, ending: Some(async move { drop(h) }.boxed_local()) })
                }
                .boxed_local()
            });
            let threaded = Threaded::spawn(build).await.unwrap();
            let ended = Rc::new(RefCell::new(None));
            threaded.on_fatal({
                let ended = ended.clone();
                Rc::new(move |why| *ended.borrow_mut() = Some(why))
            });
            let session: Rc<dyn SessionHandle> = threaded.clone();
            let (seen, states) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(vec![])));
            let weak = Rc::downgrade(&session);
            session.listen({
                let (seen, states) = (seen.clone(), states.clone());
                Rc::new(move |event| {
                    if let (SessionEvent::State { state }, Some(session)) = (&event, weak.upgrade()) {
                        states.borrow_mut().push((*state, session.status().state));
                    }
                    seen.borrow_mut().push(event);
                })
            });
            session.op(op::Start {}).await.unwrap();
            session.op(op::Submit { input: "question".into(), pinned: None, attachments: vec![], references: vec![] }).await.unwrap();
            assert_eq!(session.status().state, TurnState::Idle);
            session.op(op::Refresh {}).await.unwrap();
            session.op(op::Close {}).await.unwrap();
            assert!(threaded.close_thread().await, "everything under way finished as its thread ended");
            assert_eq!(*ended.borrow(), None, "the session's thread ended on its own");
            let states = states.borrow();
            assert!(states.iter().all(|(said, read)| said == read), "{states:?}");
            assert!(states.iter().any(|(said, _)| *said == TurnState::Running), "{states:?}");
            let seen = seen.borrow();
            assert!(seen.iter().any(|e| matches!(e, SessionEvent::Kernel(KernelEvent::Text { text }) if text == "hello")), "{seen:?}");
            assert!(seen.iter().any(|e| matches!(e, SessionEvent::TurnComplete { .. })), "{seen:?}");
        })
        .await;
}

// What a session can do that needs one of its parts (its conversations, log, library, techniques, store, jobs, music,
// map, slots or models), it can't without it; with all of them it can do everything. Taking back needs both the log
// and the conversations.
local_test!(what_a_session_can_do_says_which_of_its_parts_it_has, {
    use kumi_agent::core::{
        session_log::SessionLog, store_client::StoreClient, store_import::JsonFiles, techniques::create_technique_store,
    };
    use kumi_library::{create_library, LibraryOptions};
    use kumi_listening::{
        music::learning::{create_music, MusicOptions},
        slots::{self, SlotsContext},
    };
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    // What it can't do, by name (`readsOnly` says what its DAW is, not something it can do).
    let cannot = |h: &Harness| {
        let can = serde_json::to_value(h.session.capabilities()).unwrap();
        let mut cannot: Vec<String> = can
            .as_object()
            .unwrap()
            .iter()
            .filter(|(name, can)| *name != "readsOnly" && can.as_bool() == Some(false))
            .map(|(name, _)| name.clone())
            .collect();
        cannot.sort();
        cannot
    };
    let bare = harness(None, |_| {});
    assert_eq!(
        cannot(&bare),
        [
            "answerTechnique",
            "audioModels",
            "conversations",
            "forgetTaste",
            "jobs",
            "library",
            "map",
            "models",
            "music",
            "palette",
            "slots",
            "takeBack",
            "taste"
        ]
    );
    bare.session.close().await.unwrap();
    let log = || SessionLog::new(at("logs"), kumi_types::place::Places::LIVE, Rc::new(|text: &str| text.to_owned()));
    let files = JsonFiles {
        memory: at("memory.json"),
        projects: at("projects"),
        techniques: at("techniques.json"),
        playbook: at("playbook.json"),
        gaps: at("gaps.md"),
    };
    let (store, _) = StoreClient::open(at("kumi.db"), files, 1).await.unwrap();
    let library = create_library(LibraryOptions {
        daws: kumi::daw::registry::libraries(),
        dir: at("library").to_string_lossy().into(),
        find_sets: Some(false),
        fork: Some(false),
        ..Default::default()
    });
    // Nowhere to find songs, and nothing learned while the test runs.
    let mut music = MusicOptions::new(at("music"), None, Default::default());
    (music.places, music.fork, music.delay_ms) = (Some(vec![]), false, 3_600_000);
    let music = create_music(music);
    let slots = SlotsContext {
        file: slots::file_in(dir.path()),
        store: Rc::new(kumi_ai::auth::store::open_credential_store(at("auth.json"))),
        env: Default::default(),
        profile: None,
    };
    let no_workers: KernelFactory = Rc::new(|_| async { Err(RuntimeError::plain("No workers here.")) }.boxed_local());
    let no_map: kumi_library::map::LoadMap = Rc::new(|| futures::future::pending().boxed_local());
    let whole = harness(None, |o| {
        o.conversations = Some(create_conversation_store(at("projects")));
        o.log = Some(log());
        o.library = Some(library.clone());
        o.techniques = Some(create_technique_store(at("techniques.json")));
        o.store = Some(store);
        o.jobs = Some(JobsOptions { worker_factory: no_workers, max: 1, store: None });
        o.music = Some(music);
        o.map = Some(no_map);
        o.slots = Some(Rc::new(slots));
        o.models = Some(models::FakeModels::catalog());
        o.audio =
            Some(kumi::login::audio_service(at("auth.json").to_str().unwrap(), at("settings.json").to_str().unwrap(), &Default::default()));
    });
    assert_eq!(cannot(&whole), Vec::<String>::new());
    whole.session.close().await.unwrap();
    for half in
        [harness(None, |o| o.conversations = Some(create_conversation_store(at("projects")))), harness(None, |o| o.log = Some(log()))]
    {
        assert!(!half.session.capabilities().take_back);
        half.session.close().await.unwrap();
    }
    library.close().await;
});

// A session's parts answer their requests through its handle: /music, /map and /slots from its own, and each model
// request from its model controls, none "Not available" (as one in `Session::answer`'s list of them but not in
// `models_answer`'s would be).
local_test!(a_sessions_parts_answer_their_requests_through_its_handle, {
    use kumi_agent::core::protocol::{op, InProcess, Op, Secret, SessionHandle};
    use kumi_ai::providers::{Effort, ProviderId};
    use kumi_library::map::{Kind, Layer, LoadMap, MapData};
    use kumi_listening::{
        music::learning::{create_music, MusicOptions},
        slots::{self, Said, SlotsContext},
    };
    let dir = tempfile::tempdir().unwrap();
    // Nowhere to find songs, and nothing learned while the test runs.
    let mut music = MusicOptions::new(dir.path().join("music"), None, Default::default());
    (music.places, music.fork, music.delay_ms) = (Some(vec![]), false, 3_600_000);
    let music = create_music(music);
    let slots = SlotsContext {
        file: slots::file_in(dir.path()),
        store: Rc::new(kumi_ai::auth::store::open_credential_store(dir.path().join("auth.json"))),
        env: Default::default(),
        profile: None,
    };
    let map: LoadMap = Rc::new(|| {
        async { MapData { sounds: Layer::empty(Kind::Sounds, "No sounds yet."), songs: Layer::empty(Kind::Songs, "No songs yet.") } }
            .boxed_local()
    });
    let models = models::FakeModels::catalog();
    let h = harness(None, |o| {
        o.music = Some(music.clone());
        o.slots = Some(Rc::new(slots));
        o.map = Some(map);
        o.models = Some(models.clone());
    });
    let session: Rc<dyn SessionHandle> = InProcess::new(Rc::new(h.session.clone()));
    // /music: nothing agreed, held or found yet; paused once asked.
    let view = session.op(op::Music {}).await.unwrap();
    assert!(!view.agreed && !view.held && view.found.is_none(), "{view:?}");
    assert!(session.op(op::MusicFolders {}).await.unwrap().is_empty());
    session.op(op::HoldMusic { held: true }).await.unwrap();
    assert!(music.held() && session.op(op::Music {}).await.unwrap().held);
    // /map: what its loader reads.
    assert_eq!(session.op(op::Map {}).await.unwrap().sounds.empty.as_deref(), Some("No sounds yet."));
    // /slots: the slots, a line each.
    let said = session.op(op::Slots { id: 1, words: String::new() }).await.unwrap();
    assert!(matches!(&said, Said::Slots { lines, .. } if !lines.is_empty()), "{said:?}");
    // The model requests, signing in to ChatGPT apart: it waits at the controls until the browser says it's done.
    let anthropic = ProviderId::parse("anthropic").unwrap();
    let requests: [Op; 11] = [
        op::Providers {}.into(),
        op::LocalModels {}.into(),
        op::ChooseDefault {}.into(),
        op::Models { provider: "openai-codex".into(), refresh: false }.into(),
        op::ChooseModel { model: "openai-codex/gpt-6-luna".into() }.into(),
        op::SetEffort { effort: Some(Effort::Low) }.into(),
        op::SetFast { on: false }.into(),
        op::SetFallback { model: None }.into(),
        op::SaveKey { provider: anthropic, key: Secret("sk-ant-fixture".into()) }.into(),
        op::SignOut { provider: anthropic }.into(),
        op::MissingModel {}.into(),
    ];
    for request in requests {
        let name = request.name();
        let answer = session.send(request).await;
        assert!(answer.is_ok(), "{name}: {answer:?}");
    }
    let signing_in = tokio::task::spawn_local({
        let session = session.clone();
        async move { session.send(op::SignInChatgpt { id: 1, by_code: false }.into()).await }
    });
    for _ in 0..1_000 {
        if signing_in.is_finished() || models.finish_chatgpt.borrow().is_some() {
            break;
        }
        tokio::task::yield_now().await;
    }
    let browser = models.finish_chatgpt.borrow_mut().take();
    if let Some(browser) = browser {
        let _ = browser.send(());
    }
    let answer = signing_in.await.unwrap();
    assert!(answer.is_ok(), "SignInChatgpt: {answer:?}");
    // Each reached the controls with what it asked: Models and MissingModel read the list, and ChooseDefault looked for a
    // default (one is chosen already).
    assert_eq!(
        *models.calls.borrow(),
        [
            "list:openai-codex",
            "choose:openai-codex/gpt-6-luna",
            "effort:low",
            "fast:false",
            "fallback:",
            "key:anthropic:14",
            "signout:anthropic",
            "list:openai-codex",
            "chatgpt"
        ]
    );
    assert_eq!(models.looked.get(), 1);
    h.session.close().await.unwrap();
});
