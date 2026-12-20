//! ctrl+o: the conversation in detail, over the conversation. The session gives it as the full export would show it
//! (read on open and after a turn finishes), and live updates come from the public transcript. `/` searches it,
//! `{` and `}` go from request to request, `[` prints it into the terminal's scrollback, and `v` opens it in the
//! producer's editor.

use super::super::{
    details::{words_of, AnswerMeta, Details, LiveLine, LiveTurn},
    external_editor,
    overlay::{Area, Handled, Overlay},
    render::Cursor,
    transcript::{rounds, seconds},
    width::text_width,
};
use super::drawing::st;
use super::*;
use crate::export::redactor_now;
use unicode_segmentation::UnicodeSegmentation;

/// The details as an overlay: None while the session's answer is on its way.
pub(super) struct DetailsPanel {
    details: Option<Details>,
    /// Ignore slower reads that refer to an earlier turn or a closed view.
    read: u64,
    redact: Option<Rc<dyn Fn(&str) -> String>>,
    /// Which version of the live answer the panel has, and whether to keep its last row in view.
    live: Option<(u64, u64)>,
    /// The last public transcript segment, to skip work on unchanged lines.
    previous: LiveTurn,
    following: bool,
    /// The full export as Markdown, for the editor.
    markdown: String,
    /// What's typed goes into the search.
    searching: bool,
    /// The last frame's text width and rows, for the keys between frames.
    width: i32,
    height: usize,
}

impl TuiApp {
    /// Opens the details, and asks the session for the conversation to show in them.
    pub(super) fn open_details(&self) {
        let active = self.working();
        self.open_overlay(DetailsPanel {
            details: None,
            markdown: String::new(),
            searching: false,
            width: 60,
            height: 20,
            read: 0,
            redact: None,
            live: None,
            previous: LiveTurn::default(),
            following: active,
        });
        self.read_details();
    }

    /// Read the saved part only on opening the panel or when an active request goes idle.
    pub(super) fn read_details(&self) {
        let Some(top) = self.0.state.borrow().overlays.top() else { return };
        let read = {
            let Ok(mut top) = top.try_borrow_mut() else { return };
            let Some(panel) = top.downcast_mut::<DetailsPanel>() else { return };
            panel.read += 1;
            panel.read
        };
        let weak = Rc::downgrade(&top);
        self.task(move |app| async move {
            let stale = || {
                app.0.state.borrow().closing
                    || weak.upgrade().is_none_or(|top| top.borrow().downcast_ref::<DetailsPanel>().is_none_or(|panel| panel.read != read))
            };
            if stale() {
                return Ok(());
            }
            let secrets = app.0.state.borrow().secrets.clone();
            let redact = redactor_now(app.0.options.redact.as_ref(), &secrets).await;
            if stale() {
                return Ok(());
            }
            let found = app.session().op(op::ConversationToExport {}).await;
            let Some(top) = weak.upgrade() else { return Ok(()) };
            let mut top = top.borrow_mut();
            let Some(panel) = top.downcast_mut::<DetailsPanel>().filter(|panel| panel.read == read) else { return Ok(()) };
            let metas = app.answer_metas();
            let (parts, markdown) = match found {
                Ok(found) => crate::export::details_now(found, &*redact).unwrap_or_default(),
                Err(error) => {
                    let why = redact(&safe_error_message(Some(&error.message()), &secrets));
                    let label = "Couldn't read the saved conversation".to_string();
                    let part = kumi_agent::core::export::Part::Fact { label, value: why };
                    (vec![part], String::new())
                }
            };
            if let Some(details) = &mut panel.details {
                details.saved(parts, metas, panel.width, panel.height);
            } else {
                panel.details = Some(Details::new(parts, vec![], metas));
            }
            panel.redact = Some(redact);
            panel.markdown = markdown;
            panel.live = None;
            panel.previous = LiveTurn::default();
            app.0.scheduler.request();
            Ok(())
        });
    }

    /// The finished answers this transcript has, oldest first: each one's opening words, and its line for the details (the
    /// model that gave it, when it started, and its own quiet line of time, changes and cost).
    fn answer_metas(&self) -> Vec<AnswerMeta> {
        let state = self.0.state.borrow();
        let (now, wall) = (perf_now(), kumi_common::time::now_ms() as f64);
        state
            .transcript
            .entries
            .iter()
            .filter_map(|entry| {
                let Entry::Assistant { text, status, started_at, footer, .. } = &*entry.borrow() else { return None };
                if text.trim().is_empty() || *status == AnswerStatus::Running {
                    return None;
                }
                let started = started_at.and_then(|at| {
                    use chrono::TimeZone;
                    chrono::Local.timestamp_millis_opt((wall - (now - at)) as i64).single().map(|at| at.format("%H:%M").to_string())
                });
                let line = [state.answer_models.get(&entry.id).cloned(), started, footer.clone()].into_iter().flatten().collect::<Vec<_>>();
                Some(AnswerMeta { words: words_of(text), line: line.join(" · ") })
            })
            .collect()
    }

    /// `[`: the details in the terminal's scrollback, until a key brings Kumi's screen back.
    fn print_details(&self, text: String) {
        self.task(move |app| async move {
            app.0
                .tty
                .hand_over(async {
                    // Kumi's own writes wait while the terminal is lent; this one is meant for it.
                    app.0.options.output.write(&format!("{text}\n— Any key goes back to Kumi —\n"));
                    app.0.tty.wait_for_key().await;
                })
                .await;
            app.taken_back();
            Ok(())
        });
    }

    /// `v`: the full export in the producer's editor. Nothing comes back from it, and its file stays until Kumi quits, in
    /// case the editor opens a window and returns at once.
    fn edit_details(&self, markdown: String) {
        let Some(editor) = self.0.options.editor.clone() else {
            self.toast("Set VISUAL or EDITOR to open the details in your editor", NoticeTone::Info);
            return;
        };
        let file = tempfile::Builder::new().prefix("kumi-details-").suffix(".md").tempfile().and_then(|file| {
            std::fs::write(file.path(), &markdown)?;
            Ok(file.into_temp_path())
        });
        let file = match file {
            Ok(file) => file,
            Err(error) => {
                self.toast(&format!("Couldn't open the details file · {error}"), NoticeTone::Warn);
                return;
            }
        };
        let path = file.to_path_buf();
        self.0.state.borrow_mut().details_files.push(file);
        self.task(move |app| async move {
            let run = app.0.options.run_editor.clone();
            let result = app
                .0
                .tty
                .hand_over(async {
                    match run {
                        Some(run) => run(path.clone()).await,
                        None => external_editor::run(&editor, &path).await.map(|status| status.code().unwrap_or(-1)),
                    }
                })
                .await;
            app.taken_back();
            match result {
                Ok(0) => {}
                Ok(code) => app.toast(&format!("Editor exited with code {code}"), NoticeTone::Warn),
                Err(error) => app.toast(&format!("Couldn't open the editor · {error}"), NoticeTone::Warn),
            }
            Ok(())
        });
    }
}

impl DetailsPanel {
    /// Only the user-facing answer and steps, passed through the same redaction as the saved details.
    /// A spinner frame shouldn't need to walk the steps again.
    fn update(&mut self, app: &TuiApp) {
        let state = app.0.state.borrow();
        let Some(entry) = &state.current else { return };
        let revision = (entry.id, entry.revision());
        if self.live == Some(revision) {
            return;
        }
        let (Some(details), Some(redact)) = (self.details.as_mut(), self.redact.as_ref()) else { return };
        let first = state.turn_first.unwrap_or(entry.id);
        let same = self.live.is_some_and(|(id, _)| id == entry.id);
        self.live = Some(revision);
        let entries = &state.transcript.entries;
        // A steer appends a request and starts another answer within this same turn. Keep earlier
        // messages until the eventual export includes them. A background job can have no request.
        let start = entries.iter().rposition(|e| e.id < first).map_or(0, |i| i + 1);
        let request = if same {
            self.previous.request.clone()
        } else {
            start
                .checked_sub(1)
                .and_then(|i| {
                    if let Entry::User { text } = &*entries[i].borrow() {
                        Some(super::super::width::truncate(&redact(text).replace('\n', " "), 120))
                    } else {
                        None
                    }
                })
                .unwrap_or_default()
        };
        let mut lines = Vec::new();
        for item in &entries[start..] {
            let part = item.borrow();
            if let Entry::User { text } = &*part {
                lines.push(LiveLine::Request(text.clone()));
            }
            let Entry::Assistant { text, steps, .. } = &*part else { continue };
            for (words, calls) in rounds(text, steps) {
                if !words.trim().is_empty() {
                    lines.push(LiveLine::Update(words.trim_matches('\n').into()));
                }
                for step in calls {
                    let mut label = step.label.clone();
                    if let Some(doing) = step.doing.as_deref().filter(|s| !s.is_empty()) {
                        label.push_str(" · ");
                        label.push_str(doing);
                    }
                    label.push_str(match step.state {
                        StepState::Running => " · running",
                        StepState::Done => " · done",
                        StepState::Error => " · failed",
                    });
                    if let Some(ms) = step.ms {
                        label.push_str(&format!(" · {}", seconds(ms)));
                    }
                    lines.push(LiveLine::Step(label));
                }
            }
        }
        if lines.is_empty() {
            lines.push(LiveLine::Update("Waiting for the model…".into()));
        }
        let keep =
            if request == self.previous.request { self.previous.lines.iter().zip(&lines).take_while(|(a, b)| a == b).count() } else { 0 };
        if keep == lines.len() && keep == self.previous.lines.len() {
            return;
        }
        let changed = lines[keep..].iter().map(|line| match line {
            LiveLine::Request(text) => LiveLine::Request(redact(text)),
            LiveLine::Update(text) => LiveLine::Update(redact(text)),
            LiveLine::Step(text) => LiveLine::Step(redact(text)),
        });
        details.show_live(request.clone(), keep, changed);
        self.previous = LiveTurn { request, lines };
    }

    /// Where its keys are read: while a search is typed, backspace, enter and esc are the search's.
    pub(super) fn scope(&self) -> Scope {
        if self.searching {
            Scope::DetailsSearch
        } else {
            Scope::Details
        }
    }

    /// Does what the first of a key's actions (`ids`) that applies does: Some(true) when that closes the view, None when
    /// none applied. With nothing to show yet, only closing applies.
    fn act(&mut self, app: &TuiApp, ids: Vec<&'static str>) -> Option<bool> {
        let (width, height) = (self.width, self.height);
        for id in ids {
            if id == "details.close" {
                return Some(true);
            }
            let Some(details) = self.details.as_mut() else { continue };
            match id {
                // Enter keeps the search; esc drops it.
                "details.search-erase" | "details.search-keep" | "details.search-drop" => {
                    let mut query = details.query.clone();
                    match id {
                        "details.search-erase" => {
                            if let Some((at, _)) = query.grapheme_indices(true).next_back() {
                                query.truncate(at);
                            }
                        }
                        "details.search-keep" => {
                            self.searching = false;
                            return Some(false);
                        }
                        _ => {
                            self.searching = false;
                            query.clear();
                        }
                    }
                    details.search(&query, width);
                    details.show_match(width, height);
                }
                "details.up" | "details.down" | "details.page-up" | "details.page-down" | "details.top" | "details.end" => {
                    let page = height.saturating_sub(1).max(1) as i32;
                    let rows = match id {
                        "details.up" => -1,
                        "details.down" => 1,
                        "details.page-up" => -page,
                        "details.page-down" => page,
                        "details.top" => i32::MIN / 2,
                        _ => i32::MAX / 2,
                    };
                    details.scroll(rows, width, height);
                    self.following = rows > 0 && details.top + height >= details.rows(width);
                }
                "details.search" => {
                    self.following = false;
                    self.searching = true;
                    details.search("", width);
                }
                "details.next-match" | "details.previous-match" => {
                    self.following = false;
                    details.next_match(id == "details.next-match", width, height);
                }
                "details.next-request" | "details.previous-request" => {
                    self.following = false;
                    details.next_request(id == "details.next-request", width);
                }
                "details.print" => app.print_details(details.printed(app.0.tty.size().columns - 1)),
                "details.edit" => app.edit_details(details.for_editor(&self.markdown)),
                _ => continue,
            }
            return Some(false);
        }
        None
    }

    /// A paste or a run of typing needs just one pass over the conversation.
    fn search_typed(&mut self, app: &TuiApp, typed: &str) {
        let (width, height) = (self.width, self.height);
        if let Some(details) = self.details.as_mut() {
            let query = app.clean(&format!("{}{typed}", details.query), usize::MAX).replace('\n', " ");
            details.search(&query, width);
            details.show_match(width, height);
        }
    }
}

impl Overlay<TuiApp> for DetailsPanel {
    /// The view's keys (keys.json can say others); while searching, what's typed goes into the search (enter keeps it,
    /// esc drops it).
    fn handle(&mut self, app: &TuiApp, event: InputEvent) -> Handled {
        match event {
            InputEvent::Key { .. } => {
                let ids = app.actions(self.scope(), &event);
                if self.act(app, ids) == Some(true) {
                    return Handled::Close;
                }
                Handled::Kept
            }
            // Typed fast, or by a test, a run of keys comes as one text: each is taken in turn.
            InputEvent::Text { ref text } => {
                for (at, typed) in text.char_indices() {
                    if self.searching {
                        self.search_typed(app, &text[at..]);
                        break;
                    }
                    let ids = app.actions(Scope::Details, &InputEvent::text(&typed.to_string()));
                    if self.act(app, ids) == Some(true) {
                        return Handled::Close;
                    }
                }
                Handled::Kept
            }
            InputEvent::Paste { ref text } if self.searching => {
                self.search_typed(app, text);
                Handled::Kept
            }
            _ => Handled::Kept,
        }
    }

    /// In the conversation's place, from under the header down to the box.
    fn draw(&mut self, app: &TuiApp, screen: &mut Screen, area: Area) -> Option<Cursor> {
        let rect = Rect::new(0, 2, area.left, (area.box_top - 3).max(1));
        // What's under it can't be clicked, dragged over to copy, or scrolled by the wheel through it.
        app.cover(rect);
        self.width = (rect.width - 5).max(1);
        self.height = (rect.height - i32::from(self.details.as_ref().is_some_and(|details| !details.query.is_empty()))).max(1) as usize;
        self.update(app);
        match self.details.as_mut() {
            Some(details) => {
                if self.following {
                    details.top = details.rows(self.width).saturating_sub(self.height);
                }
                details.draw(screen, rect)
            }
            None => {
                screen.fill(rect, &st::GROUND);
                screen.put(rect.x + 3, rect.y + 1, "Reading the conversation…", &st::FAINT);
            }
        }
        None
    }

    /// Short enough for the box's row, which leaves out a hint that doesn't fit.
    fn hint(&self, app: &TuiApp) -> String {
        let requests: (&[&str], &str) = (&["details.previous-request", "details.next-request"], "requests");
        let room = app.input_width();
        let full = if self.searching {
            app.keys_hint(&[(&[], "type to search"), (&["details.search-keep"], "keeps it"), (&["details.search-drop"], "drops it")])
        } else if self.details.as_ref().is_some_and(|details| !details.query.is_empty()) {
            app.keys_hint(&[
                (&["details.next-match", "details.previous-match"], "matches"),
                (&["details.search"], "searches again"),
                requests,
                (&["details.close"], "closes"),
            ])
        } else if self.live.is_some() {
            let live: (&[&str], &str) = if self.following { (&[], "Live") } else { (&["details.end"], "follow live") };
            app.keys_hint(&[live, (&["details.search"], "search"), requests, (&["details.close"], "closes")])
        } else {
            app.keys_hint(&[
                (&["details.search"], "search"),
                requests,
                (&["details.print"], "scrollback"),
                (&["details.edit"], "editor"),
                (&["details.close"], "closes"),
            ])
        };
        if text_width(&full) <= room {
            return full;
        }
        let short = if self.searching {
            app.keys_hint(&[(&["details.search-keep"], "keep"), (&["details.search-drop"], "drop")])
        } else if self.live.is_some() && !self.following {
            app.keys_hint(&[(&["details.end"], "live"), (&["details.close"], "close")])
        } else if self.details.as_ref().is_some_and(|details| !details.query.is_empty()) {
            app.keys_hint(&[(&["details.next-match", "details.previous-match"], "matches"), (&["details.close"], "close")])
        } else {
            app.keys_hint(&[(&["details.search"], "search"), (&["details.close"], "close")])
        };
        if text_width(&short) <= room {
            short
        } else if self.searching {
            app.keys_hint(&[(&["details.search-drop"], "drop")])
        } else {
            app.keys_hint(&[(&["details.close"], "close")])
        }
    }

    fn scroll(&mut self, _: &TuiApp, rows: i32) -> bool {
        let (width, height) = (self.width, self.height);
        if let Some(details) = self.details.as_mut() {
            details.scroll(rows, width, height);
            self.following = rows > 0 && details.top + height >= details.rows(width);
        }
        true
    }
}
