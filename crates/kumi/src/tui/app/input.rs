use super::super::{
    attach,
    keys::{Modifiers, MouseAction, MouseButton, WheelDirection},
    selection::{Selection, Unit},
    tree::TreeRole,
    width::truncate,
};
use super::events::TurnReply;
use super::panels::{item, AsidePanel, PickPanel};
use super::toast::TOAST_MS;
use super::*;
use crate::text::{library_line, remembered_line};
use base64::Engine;
use kumi_agent::core::commands::{self, Command, Effect, Now, Why};
use kumi_agent::core::protocol::{too_long_words, MAX_MESSAGE};
use std::task::{Context, Poll};

/// What the menu chose, into the box: the line as it now reads, or a chip for what `@` names.
fn put_in(editor: &mut Editor, insert: super::complete::Insert) {
    match insert {
        super::complete::Insert::Text(line) => editor.set(&line),
        super::complete::Insert::Chip { count, label, reference } => editor.insert_reference(count, &label, reference),
    }
}

/// How many messages sent with chips are kept, by their history entry, for ↑ to bring back as chips.
const SENT_WORDS_KEPT: usize = 20;
/// How many things `@` lists at most, best first.
const REFERENCE_ROWS: u32 = 50;

impl TuiApp {
    pub(super) fn on_input(&self, event: InputEvent) {
        if self.0.state.borrow().closing {
            return;
        }
        // Kumi's window came to the front or went behind another: whether to tell the producer what happens next.
        if let InputEvent::Focus { focused } = event {
            self.window_focus(focused);
            return;
        }
        // An answer from the terminal: its colours turned dark or light, which a theme that follows it follows.
        if let InputEvent::Reply(reply) = event {
            self.terminal_replied(&reply);
            return;
        }
        // Keys pressed one after another (esc esc): the first, ended by whatever else the producer does (letting a key
        // go or moving the mouse does nothing). Only a key that reaches the box's keys can be the second.
        let pending = match event {
            InputEvent::Release { .. } | InputEvent::Mouse { action: MouseAction::Move, .. } => None,
            _ => self.0.state.borrow_mut().pending.take(),
        };
        // Someone's there: Kumi doesn't answer its own question for them.
        if matches!(event, InputEvent::Key { .. } | InputEvent::Text { .. } | InputEvent::Paste { .. } | InputEvent::Mouse { .. }) {
            self.clear_quit_warning(&event);
            self.stop_answer_countdown();
        }
        if !matches!(event, InputEvent::Mouse { action: MouseAction::Move | MouseAction::Release, .. }) {
            self.0.state.borrow_mut().row_press = None;
        }
        if !self.map_shown() && self.selection_input(&event) {
            self.0.scheduler.request();
            return;
        }
        if self.setup_active() {
            // A sign-in under way takes its own keys; its esc goes back to the setup's choices.
            let signing = self.signing_in();
            match event {
                InputEvent::Key { .. } | InputEvent::Text { .. } | InputEvent::Paste { .. } if signing => self.panel_input(event),
                InputEvent::Key { .. } => self.setup_act(self.actions(Scope::Setup, &event)),
                // Setup takes no words: a character is a key keys.json may give one of its actions.
                InputEvent::Text { text } => {
                    for typed in text.chars() {
                        let ids = self.actions(Scope::Setup, &InputEvent::text(&typed.to_string()));
                        if !ids.is_empty() && !self.0.state.borrow().closing {
                            self.setup_act(ids);
                        }
                    }
                }
                _ => {}
            }
            self.0.scheduler.request();
            return;
        }
        if self.map_shown() {
            self.map_input(event);
            return;
        }
        let panel = self.0.state.borrow().overlays.top();
        let busy_panel = panel.as_ref().is_some_and(|top| top.borrow().busy(self));
        // voice.talk (ctrl+t), wherever the keyboard is, unless what's open is in the middle of something.
        if let Some(voice) = &self.0.voice {
            match &event {
                InputEvent::Key { repeat, .. } if !busy_panel && self.talks(&event) => {
                    self.prepare_dictation();
                    voice.press(*repeat);
                    self.0.scheduler.request();
                    return;
                }
                InputEvent::Release { name, mods } if !busy_panel && self.talks(&InputEvent::key(name, *mods)) => {
                    voice.release();
                    self.0.scheduler.request();
                    return;
                }
                _ => {}
            }
        }
        if matches!(event, InputEvent::Release { .. }) {
            return;
        }
        if panel.is_some() && matches!(event, InputEvent::Text { .. } | InputEvent::Paste { .. } | InputEvent::Key { .. }) {
            self.panel_input(event);
            self.maybe_carry_on();
            self.0.scheduler.request();
            return;
        }
        let typed = matches!(event, InputEvent::Text { .. });
        match event {
            InputEvent::Paste { text } if !self.searching() && self.can().attachments && attach::pasted_files(&text).is_some() => {
                // Files dragged in arrive as their paths: they go with the next message instead.
                let files: Vec<Attachment> =
                    attach::pasted_files(&text).unwrap_or_default().iter().filter_map(|path| attach::attachment(path)).collect();
                self.0.tabs.leave();
                self.add_attachments(files);
            }
            // In the tabs, a typed character is a key: the tabs' own, then the row's (space opens a change's picture, `u`
            // undoes it).
            InputEvent::Text { .. } if self.0.tabs.inside() && Chord::of(&event).is_some_and(|chord| self.tabs_key(&chord)) => {}
            // The help's typed key, in a block of its own until keys have a registry. `?` arrives as typed text, which
            // key() never sees: on an empty box it opens the help, and anywhere else it types itself.
            // (while looking back through what was sent, `?` is a character to find)
            InputEvent::Text { text }
                if text == "?" && self.0.state.borrow().editor.is_empty() && self.0.state.borrow().search.is_none() =>
            {
                self.open_help("")
            }
            // End of the help's typed key.
            InputEvent::Text { text } | InputEvent::Paste { text } => self.type_into_box(&text, typed),
            // (a key held down isn't pressed twice)
            // Holding a stop or delete key must not turn into a quit when the answer or the draft ends.
            InputEvent::Key { repeat: true, .. }
                if self.0.state.borrow().editor.is_empty()
                    && self.actions(Scope::Box, &event).iter().any(|id| matches!(*id, "app.interrupt" | "app.quit")) => {}
            InputEvent::Key { name, mods, repeat } => self.key(&name, mods, pending.filter(|_| !repeat)),
            InputEvent::Mouse { action: MouseAction::Wheel, direction, x, y, .. } => {
                let area = self.0.state.borrow().tabs_area;
                let up = direction == Some(WheelDirection::Up);
                let picker = self.top_as(|panel: &PickPanel| panel.window.contains(x, y).then(|| panel.picker.clone())).flatten();
                if let Some(picker) = picker {
                    picker.borrow_mut().jump(if up { -3 } else { 3 });
                } else if area.is_some_and(|a| x >= a.x - 2 && x < a.x + a.width + 2 && y >= a.y && y < a.y + a.height) {
                    self.0.tabs.scroll_by(if up { -3 } else { 3 });
                } else if self.menu_row(x, y).is_some() {
                    self.move_in_menu(if up { -3 } else { 3 });
                } else if !self.scroll_overlay(if up { -3 } else { 3 }) {
                    self.scroll_by(if up { 3 } else { -3 });
                }
            }
            InputEvent::Mouse { action: MouseAction::Press, button: MouseButton::Left, x, y, .. } => {
                let action =
                    self.0.state.borrow().hits.iter().find(|h| y == h.y && x >= h.x && x < h.x + h.width).map(|h| h.action.clone());
                if let Some(action) = action {
                    action();
                }
            }
            _ => {}
        }
        // The producer may have finished what they were in the middle of: a job's answer can start.
        self.maybe_carry_on();
        self.follow_references();
        self.0.scheduler.request();
    }
    /// Whether a key is voice.talk's where the keyboard is: in the panel open, or where it is outside the panels.
    fn talks(&self, event: &InputEvent) -> bool {
        let scope = self.top_scope().unwrap_or_else(|| self.keyboard_scope());
        self.actions(scope, event).first() == Some(&"voice.talk")
    }
    /// The place of the panel open over the conversation, when one is.
    fn top_scope(&self) -> Option<Scope> {
        let top = self.0.state.borrow().overlays.top()?;
        let top = top.borrow();
        let is = |scope: Scope, here: bool| here.then_some(scope);
        top.downcast_ref::<super::help::HelpPanel>()
            .map(|help| help.scope())
            .or_else(|| is(Scope::Aside, top.downcast_ref::<AsidePanel>().is_some()))
            .or_else(|| is(Scope::Job, top.downcast_ref::<super::jobs::JobPanel>().is_some()))
            .or_else(|| is(Scope::List, top.downcast_ref::<super::panels::PickPanel>().is_some()))
            .or_else(|| is(Scope::List, top.downcast_ref::<super::settings::SettingsPanel>().is_some()))
            .or_else(|| is(Scope::KeyBox, top.downcast_ref::<super::panels::KeyPanel>().is_some()))
            .or_else(|| is(Scope::ChatGpt, top.downcast_ref::<super::panels::ChatGptPanel>().is_some()))
            .or_else(|| top.downcast_ref::<super::details::DetailsPanel>().map(|details| details.scope()))
    }
    /// Where the keyboard is outside the panels, innermost first, as key() tries them.
    fn keyboard_scope(&self) -> Scope {
        if !self.menu().is_empty() {
            Scope::Menu
        } else if self.0.voice.as_ref().is_some_and(|voice| voice.active()) {
            Scope::Voice
        } else if self.searching() {
            Scope::Search
        } else if self.0.tabs.inside() {
            Scope::Tabs
        } else if self.0.state.borrow().tree_cursor.is_some() {
            Scope::Tree
        } else {
            Scope::Box
        }
    }
    /// The `@` being typed at the cursor: as what follows it changes, the session is asked what it names, and the newest
    /// answer is kept (an older one coming late is dropped). Gone once the cursor isn't in one.
    pub(super) fn follow_references(&self) {
        // (not in a command's line: a command takes words, and what it names would be lost)
        let at = {
            let state = self.0.state.borrow();
            if state.search.is_some() || state.editor.text().starts_with('/') {
                None
            } else {
                state.editor.at_query()
            }
        };
        let Some((_, query)) = at else {
            self.0.state.borrow_mut().references = None;
            return;
        };
        let asked = {
            let mut state = self.0.state.borrow_mut();
            if state.references.as_ref().is_some_and(|named| named.query == query) {
                return;
            }
            state.reference_asks += 1;
            let asked = state.reference_asks;
            state.references = Some(Naming { query: query.clone(), asked, rows: None });
            asked
        };
        self.task(move |app| async move {
            // A single terminal read can contain several keystrokes. Ask for only the last query still visible.
            if !app.0.state.borrow().references.as_ref().is_some_and(|named| named.asked == asked) {
                return Ok(());
            }
            let rows = app.session().op(op::References { query, limit: REFERENCE_ROWS }).await.unwrap_or_default();
            if let Some(named) = app.0.state.borrow_mut().references.as_mut().filter(|named| named.asked == asked) {
                named.rows = Some(rows.into());
            }
            app.0.scheduler.request();
            Ok(())
        });
    }
    /// Words typed or pasted into the box, at the cursor. A run of typing is one step to undo; a paste is one of its own.
    pub(super) fn type_into_box(&self, text: &str, typed: bool) {
        self.0.tabs.leave();
        let mut state = self.0.state.borrow_mut();
        state.tree_cursor = None;
        // While looking back through what was sent, the search cleans its own query.
        if state.search.is_some() {
            drop(state);
            self.search_type(text);
            return;
        }
        let clean = sanitize_text(text, &[]);
        let began = state.editor.is_empty();
        if typed {
            state.editor.type_text(&clean);
        } else {
            // A long paste goes in as one chip.
            state.editor.paste(&clean);
        }
        state.menu_dismissed = false;
        // A message begun (not a / command): its model gets ready while the producer types.
        let warm = began && !state.editor.is_empty() && !clean.starts_with('/');
        drop(state);
        if warm {
            self.session().tell(op::Warm {}.into());
        }
    }
    /// Plain dragging selects text even when mouse reporting is needed for scrolling and buttons.
    fn selection_input(&self, event: &InputEvent) -> bool {
        // The selection's keys (ctrl+c and esc, or keys.json's). Anything else the producer does ends the moment just
        // after a copy.
        let keys = if matches!(event, InputEvent::Key { .. }) { self.actions(Scope::Selection, event) } else { vec![] };
        if matches!(event, InputEvent::Key { .. }) && keys.is_empty()
            || matches!(event, InputEvent::Text { .. } | InputEvent::Paste { .. })
            || matches!(event, InputEvent::Mouse { action: MouseAction::Press | MouseAction::Wheel, .. })
        {
            self.0.state.borrow_mut().copied = None;
        }
        for id in &keys {
            match *id {
                "selection.copy" => {
                    let text = self.0.state.borrow().selection.as_ref().filter(|s| s.moved).map(|s| s.text());
                    if let Some(text) = text {
                        self.0.state.borrow_mut().selection = None;
                        self.copy_selection(&text);
                        return true;
                    }
                    // Many terminals' copy key, just after a copy: it copies again, and doesn't stop Kumi, clear the box
                    // or quit.
                    if let Some(text) = self.just_copied() {
                        self.copy_text(&text);
                        return true;
                    }
                }
                "selection.clear" => {
                    if self.0.state.borrow_mut().selection.take().is_some_and(|s| s.moved) {
                        return true;
                    }
                    // Just after a copy, Esc takes its toast away. While Kumi works it stops it too, as ever; while it's
                    // idle, that's all it does (unpinning, or taking a request back, can wait for the next).
                    if self.just_copied().is_some() {
                        self.end_toast();
                        if !self.working() {
                            return true;
                        }
                    }
                }
                _ => {}
            }
        }
        match event {
            InputEvent::Mouse { action: MouseAction::Drag, button: MouseButton::Left, x, y, .. } => {
                if let Some(selection) = self.0.state.borrow_mut().selection.as_mut().filter(|s| s.dragging) {
                    selection.update(*x, *y);
                    return true;
                }
            }
            InputEvent::Mouse { action: MouseAction::Release, button: MouseButton::Left, x, y, .. } => {
                let copy = {
                    let mut state = self.0.state.borrow_mut();
                    let Some(selection) = state.selection.as_mut().filter(|s| s.dragging) else { return false };
                    selection.update(*x, *y);
                    selection.dragging = false;
                    if !selection.moved {
                        state.selection = None;
                        drop(state);
                        self.complete_at(*x, *y);
                        return true;
                    } else if self.0.preferences.get().copy_on_select {
                        // Copied as the button comes up; the view goes on at once.
                        state.selection.take().map(|s| s.text())
                    } else {
                        None
                    }
                };
                // Ctrl-C and Esc just after are the copy's only where "Copied" says so.
                if let Some(text) = copy {
                    if self.copy_selection(&text) && self.toast_shows() {
                        self.0.state.borrow_mut().copied = Some((text, perf_now() + TOAST_MS));
                    }
                }
                return true;
            }
            InputEvent::Mouse { action: MouseAction::Press, button: MouseButton::Left, x, y, .. } => return self.press(*x, *y),
            InputEvent::Mouse { action: MouseAction::Press, button: MouseButton::Right, .. } => {
                let text = self.0.state.borrow().selection.as_ref().filter(|s| s.moved).map(|s| s.text());
                if let Some(text) = text {
                    self.0.state.borrow_mut().selection = None;
                    self.copy_selection(&text);
                    return true;
                }
            }
            InputEvent::Key { .. } if keys.is_empty() => self.0.state.borrow_mut().selection = None,
            InputEvent::Text { .. } | InputEvent::Paste { .. } | InputEvent::Mouse { action: MouseAction::Wheel, .. } => {
                self.0.state.borrow_mut().selection = None;
            }
            _ => {}
        }
        false
    }
    /// A left press: a double click takes the word under it and a triple click the line (presses on one cell, each
    /// within CLICK_MS of the last); a single one starts a drag, or only puts away the selection on screen. Presses on
    /// what a click works (undo, a tab, the pin) stay clicks.
    fn press(&self, x: i32, y: i32) -> bool {
        let count = {
            let mut state = self.0.state.borrow_mut();
            let now = perf_now();
            let count = match state.clicks {
                Some((at, cx, cy, count)) if now - at <= CLICK_MS && (cx, cy) == (x, y) => count % 3 + 1,
                _ => 1,
            };
            state.clicks = Some((now, x, y, count));
            count
        };
        let hit = self.0.state.borrow().hits.iter().any(|h| y == h.y && x >= h.x && x < h.x + h.width);
        if count > 1 && !hit {
            let unit = if count == 2 { Unit::Word } else { Unit::Line };
            // From the frame the producer sees: the selection's own, still on screen, or the last one drawn.
            let kept = self.0.state.borrow_mut().selection.take();
            let selection = match kept {
                Some(selection) => selection.again(x, y, unit),
                None => self.select(x, y, unit),
            };
            self.0.state.borrow_mut().selection = selection;
            return true;
        }
        // A click on an existing selection only dismisses it; the live view may have changed underneath it.
        if self.0.state.borrow_mut().selection.take().is_some_and(|s| s.moved) {
            return true;
        }
        if hit {
            return false;
        }
        let selection = self.select(x, y, Unit::Cell);
        let started = selection.is_some();
        let row = self
            .top_as(|panel: &PickPanel| {
                panel.window.at(x, y).map(|value| PressedRow::Choice(Rc::downgrade(&panel.picker), value.to_string()))
            })
            .flatten()
            .or_else(|| self.welcome_at(x, y).map(PressedRow::Welcome));
        let mut state = self.0.state.borrow_mut();
        let row = row.or_else(|| {
            let window = state.menu_window.as_ref().filter(|_| state.overlays.is_empty())?;
            window.at(x, y).map(|index| PressedRow::Completion(window.menu.fill(index)))
        });
        state.row_press = row.map(|row| (x, y, row));
        state.selection = selection;
        started
    }
    fn menu_row(&self, x: i32, y: i32) -> Option<usize> {
        let state = self.0.state.borrow();
        if !state.overlays.is_empty() || state.map.is_some() || state.setup.is_some() {
            return None;
        }
        let window = state.menu_window.as_ref()?;
        if state.menu_dismissed || window.cursor != state.editor.cursor() || window.line != state.editor.text() {
            return None;
        }
        window.at(x, y)
    }

    /// A click completes like Tab. A drag over the same row still copies, and a changed list ignores a stale click.
    fn complete_at(&self, x: i32, y: i32) {
        let Some((from_x, from_y, pressed)) = self.0.state.borrow_mut().row_press.take() else { return };
        if (from_x, from_y) != (x, y) {
            return;
        }
        let pressed = match pressed {
            PressedRow::Welcome(action) => {
                if self.welcome_at(x, y) == Some(action) {
                    self.use_welcome(action);
                }
                return;
            }
            PressedRow::Choice(origin, value) => {
                // Highlight only. Enter still confirms, including for destructive choices.
                self.top_as(|panel: &PickPanel| {
                    if origin.ptr_eq(&Rc::downgrade(&panel.picker)) && panel.window.at(x, y) == Some(value.as_str()) {
                        let mut picker = panel.picker.borrow_mut();
                        if picker.select(Some(&value)) {
                            picker.typed.clear();
                            picker.chosen = true;
                        }
                    }
                });
                return;
            }
            PressedRow::Completion(pressed) => pressed,
        };
        let Some(index) = self.menu_row(x, y) else { return };
        let menu = self.menu();
        if index >= menu.len() {
            return;
        }
        let insert = menu.fill(index);
        let mut state = self.0.state.borrow_mut();
        if pressed == insert && state.menu_window.as_ref().is_some_and(|shown| shown.menu.fill(index) == insert) {
            put_in(&mut state.editor, insert);
            state.clicks = None;
            drop(state);
            self.follow_references();
        }
    }

    /// A selection from a press at (x, y) on the frame on screen, with what it says of its cells.
    fn select(&self, x: i32, y: i32, unit: Unit) -> Option<Selection> {
        let screen = self.0.screen.borrow();
        let screen = screen.as_ref().filter(|s| s.width > 0 && s.height > 0)?;
        Selection::new(screen.clone(), self.0.marks.borrow().clone(), x, y, unit)
    }
    /// What letting go of a drag copied, if that was just now: it's taken, so only the next key finds it.
    fn just_copied(&self) -> Option<String> {
        let (text, until) = self.0.state.borrow_mut().copied.take()?;
        (perf_now() < until).then_some(text)
    }
    /// A selection onto the clipboard, said for a moment in the composer's hint row. A selection of blanks copies
    /// nothing, and says so by saying nothing.
    fn copy_selection(&self, text: &str) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        let here = self.copy_text(text);
        self.toast(&copied_words(text, here, self.0.profile.iterm), NoticeTone::Info);
        true
    }
    /// A key outside the panels, tried in each place the keyboard is in, the innermost first: the / menu while it's
    /// open, while Kumi listens, while looking back through what was sent, the tabs, FOCUS's tree, then the box. In each
    /// place the key's actions are tried in turn. Falling out of the tabs or the tree leaves them, and a key the search
    /// doesn't take stops it, with the message found, and goes on. A key no action took may be the second of keys
    /// pressed one after another (`pending` is the first, when it came), or the first.
    fn key(&self, name: &str, mods: Modifiers, pending: Option<(Chord, f64)>) {
        let chord = Chord::new(name, mods);
        // The second of keys pressed one after another comes before what the key does alone, when their action
        // applies: ctrl+e finishes a pair ctrl+x ctrl+e, though alone it's the line's end.
        let now = perf_now();
        let first = pending.filter(|(_, at)| now - at <= AGAIN_MS).map(|(first, _)| first);
        if let Some(id) = first.and_then(|first| self.0.keymap.then(Scope::Box, &first, &chord)) {
            if self.act(id) {
                return;
            }
        }
        if self.menu_key(&chord) {
            return;
        }
        if self.0.voice.as_ref().is_some_and(|voice| voice.active()) && self.act_in(Scope::Voice, &chord) {
            return;
        }
        if self.searching() {
            let arrows = matches!(name, "up" | "down") && mods == Modifiers::NONE;
            // With no result, bare arrows can still reach the draft's command menu. Other
            // browsing keys must never fall through and edit the draft.
            if self
                .0
                .keymap
                .actions(Scope::Search, &chord)
                .into_iter()
                .any(|id| self.act(id) || (!arrows && matches!(id, "search.older" | "search.newer")))
            {
                return;
            }
            // Keep the current search while visiting help, settings or the attached files.
            let keys = &self.0.keymap;
            let actions = keys.actions(Scope::Box, &chord);
            if let Some(&id @ ("app.settings" | "app.help" | "composer.files")) = actions.first() {
                self.act(id);
                return;
            }
            if actions.is_empty()
                && ["app.help", "app.settings", "composer.files"]
                    .iter()
                    .any(|id| keys.keys(id).iter().any(|pair| matches!(pair, [prefix, _] if prefix == &chord)))
            {
                self.0.state.borrow_mut().pending = Some((chord, now));
                return;
            }
            self.search_end(true);
            // The box's words may make a command now: the menu has the key first, as it did.
            if self.menu_key(&chord) {
                return;
            }
        }
        if self.0.tabs.inside() {
            if self.tabs_key(&chord) {
                return;
            }
            self.0.tabs.leave();
        }
        // The tree's own keys while it shows; the pane's (ctrl+\, shift+tab) either way, as they came first.
        if self.0.state.borrow().tree_cursor.is_some() {
            if self.act_in(Scope::Tree, &chord) {
                return;
            }
            self.0.state.borrow_mut().tree_cursor = None;
        }
        // A key nothing took that starts keys pressed one after another (esc esc) is kept for the next.
        if !self.act_in(Scope::Box, &chord) && self.0.keymap.starts(Scope::Box, &chord) {
            self.0.state.borrow_mut().pending = Some((chord, now));
        }
    }
    /// The first of `chord`'s actions in `scope` that applies now does what it does: true when one did.
    pub(super) fn act_in(&self, scope: Scope, chord: &Chord) -> bool {
        self.0.keymap.actions(scope, chord).into_iter().any(|id| self.act(id))
    }
    /// A key in the tabs: the tabs' own (moving, opening a row, leaving), then the row's (space opens a change's
    /// picture, `u` undoes it).
    fn tabs_key(&self, chord: &Chord) -> bool {
        // The tabs' moves are actions of their own, so a row has only its own keys.
        let moves = ["up", "down", "pageup", "pagedown", "enter"];
        self.act_in(Scope::Tabs, chord)
            || (!chord.mods.ctrl && !chord.mods.alt && !moves.contains(&chord.key.as_str()) && self.0.tabs.key(&chord.key))
    }
    /// Does what action `id` does, when it applies now: false lets the key go on to the next action.
    fn act(&self, id: &str) -> bool {
        match id {
            // The / menu.
            "menu.close" => {
                let mut state = self.0.state.borrow_mut();
                state.retire_menu();
                state.menu_dismissed = true;
            }
            "list.page-up" | "list.page-down" => {
                let page = self.0.state.borrow().menu_window.as_ref().map_or(1, |shown| shown.area.height as isize);
                self.move_in_menu(if id == "list.page-up" { -page } else { page });
            }
            "menu.up" | "menu.down" => {
                let menu = self.menu();
                let mut state = self.0.state.borrow_mut();
                state.menu_index = (state.menu_index + if id == "menu.up" { menu.len() - 1 } else { 1 }) % menu.len();
                state.menu_chosen = Some(state.editor.text().to_string());
            }
            "menu.complete" => {
                let menu = self.menu();
                let mut state = self.0.state.borrow_mut();
                let fill = menu.fill(state.menu_index);
                put_in(&mut state.editor, fill);
            }
            "menu.run" => {
                let menu = self.menu();
                {
                    let mut state = self.0.state.borrow_mut();
                    let typed = state.editor.text().to_string();
                    let chosen = state.menu_chosen.as_deref() == Some(typed.as_str());
                    // What the producer didn't name (a command found by what it does, a word only partly typed) Enter puts
                    // in the box, as tab does, unless they chose it with ↑↓.
                    let (insert, runs) = menu.enter(state.menu_index, &typed, chosen);
                    put_in(&mut state.editor, insert);
                    if !runs {
                        return true;
                    }
                }
                self.submit_task();
            }
            // While Kumi listens. Enter sends what was heard, unless the box holds a command.
            "voice.drop" => {
                if let Some(voice) = &self.0.voice {
                    voice.cancel();
                }
            }
            "voice.send" => {
                let command = is_command(string::trim(&self.0.state.borrow().editor.text()));
                if command || !self.0.voice.as_ref().is_some_and(|voice| voice.enter()) {
                    return false;
                }
            }
            // While looking back through what was sent.
            "search.back" => self.search_back(),
            "search.older" | "search.newer" => return self.step_search(id == "search.older"),
            "search.clear" | "search.erase" => self.search_erase(id == "search.clear"),
            "search.take" => self.search_end(true),
            "search.cancel" => self.search_end(false),
            // The conversation in detail: from the tabs too, which it leaves, and from the tree, whose cursor it keeps.
            "conversation.details" => {
                self.0.tabs.leave();
                self.open_details();
            }
            // Looking back, the draft in the producer's editor, and a draft put aside.
            "composer.history-search" | "composer.editor" | "composer.stash" => {
                self.0.tabs.leave();
                self.0.state.borrow_mut().tree_cursor = None;
                match id {
                    "composer.history-search" => self.search_back(),
                    "composer.editor" => self.edit_draft(),
                    _ if self.picture_pending() => {}
                    _ => self.stash(),
                }
            }
            // The pane: the drawer, or the side pane at full width. The strip has no tabs or tree to go into: there the
            // keys go on to what else they do.
            "pane.toggle" => self.toggle_pane(),
            "pane.tabs" | "tabs.next" if self.pane_has_keys() => {
                self.0.state.borrow_mut().tree_cursor = None;
                // The pane shows the tabs the keyboard goes into, the drawer open on them.
                self.open_pane(super::drawer::DrawerTab::Tabs);
                if self.0.tabs.inside() {
                    self.0.tabs.next();
                } else {
                    self.0.tabs.enter();
                }
            }
            // In the tabs.
            "tabs.leave" => self.0.tabs.leave(),
            "tabs.up" | "tabs.down" | "tabs.page-up" | "tabs.page-down" | "tabs.open" => {
                let key = match id {
                    "tabs.up" => "up",
                    "tabs.down" => "down",
                    "tabs.page-up" => "pageup",
                    "tabs.page-down" => "pagedown",
                    _ => "enter",
                };
                self.0.tabs.key(key);
            }
            // In FOCUS's tree.
            "tree.up" | "tree.down" | "tree.pin" => {
                let cursor = self.0.state.borrow().tree_cursor;
                let (Some(cursor), Some(rows)) = (cursor, self.tree_shown()) else { return false };
                if id == "tree.pin" {
                    self.pin(&rows[cursor.min(rows.len() - 1)]);
                    self.0.state.borrow_mut().tree_cursor = None;
                } else {
                    self.0.state.borrow_mut().tree_cursor =
                        Some((cursor as i32 + if id == "tree.up" { -1 } else { 1 }).clamp(0, rows.len() as i32 - 1) as usize);
                }
            }
            "tree.leave" if self.tree_shown().is_some() => self.0.state.borrow_mut().tree_cursor = None,
            // Tab while Kumi works sends the box's words after the answer; otherwise it goes into FOCUS's tree.
            "composer.send-after" => {
                if !self.working() {
                    return false;
                }
                let raw = self.composed();
                if raw.is_empty() || is_command(string::trim(&raw)) {
                    return false;
                }
                // Past what the session takes at once, it stays in the box, said so.
                if self.picture_pending() || self.too_long(&raw) {
                    return true;
                }
                let (shown, words) = {
                    let state = self.0.state.borrow();
                    (state.editor.shown(), state.editor.composed())
                };
                self.remember_sent(&raw, &words);
                let mut state = self.0.state.borrow_mut();
                state.recall = None;
                state.editor.clear();
                drop(state);
                self.hold(raw, shown, words, "after");
            }
            "pane.tree" if self.pane_has_keys() => {
                let eligible = {
                    let state = self.0.state.borrow();
                    // (the chain FOCUS shows: a take's FX chain where one is open, else the track's)
                    state.tree.as_ref().is_some_and(|t| {
                        state.focus.as_ref().and_then(|f| f.chain_ref.as_ref().or(f.track_ref.as_ref())) == Some(&t.track_ref)
                    })
                };
                if eligible {
                    // The drawer open on FOCUS, where the keyboard goes.
                    self.open_pane(super::drawer::DrawerTab::Focus);
                    self.0.state.borrow_mut().tree_cursor = Some(0);
                    let shown = self.tree_shown();
                    self.0.state.borrow_mut().tree_cursor =
                        shown.map(|rows| rows.iter().position(|r| r.role == TreeRole::Focus).unwrap_or(0));
                } else {
                    self.0.state.borrow_mut().tree_cursor = None;
                }
            }
            "app.interrupt" => {
                if self.working() {
                    self.cancel();
                } else if !self.0.state.borrow().editor.is_empty() {
                    self.erase_draft();
                } else {
                    self.quit_from_box("app.interrupt");
                }
            }
            "app.background" if self.can().jobs => self.background_now(),
            "app.paste-picture" if self.can().attachments => self.paste_picture(),
            "composer.files" if self.can().attachments => self.open_files(None),
            // From an empty box while Kumi isn't working; otherwise ctrl+d deletes.
            "app.quit" if self.0.state.borrow().editor.is_empty() && !self.working() => self.quit_from_box("app.quit"),
            "app.stop" => {
                let check = self.0.state.borrow_mut().slots_check.take();
                if let Some(id) = check {
                    // A /slots fetch or check stops first.
                    self.session().tell(op::StopSlots { id }.into());
                } else if self.working() {
                    self.cancel();
                } else if self.0.state.borrow().pinned.is_some() {
                    self.unpin();
                } else {
                    return false;
                }
            }
            "composer.send" => self.submit_task(),
            "composer.new-line" => self.0.state.borrow_mut().editor.insert("\n"),
            // In an empty box, backspace takes back the last file added first.
            "composer.take-back-file" => {
                let mut state = self.0.state.borrow_mut();
                if !(state.editor.is_empty() && state.attachments.pop().is_some()) {
                    return false;
                }
            }
            "composer.cut-word" => self.0.state.borrow_mut().editor.delete_word_left(),
            "composer.backspace" => self.0.state.borrow_mut().editor.backspace(),
            "composer.delete" => self.0.state.borrow_mut().editor.delete(),
            "composer.word-left" => self.0.state.borrow_mut().editor.word_left(),
            "composer.left" => self.0.state.borrow_mut().editor.left(),
            "composer.word-right" => self.0.state.borrow_mut().editor.word_right(),
            "composer.right" => self.0.state.borrow_mut().editor.right(),
            // With nothing waiting, alt+↑ is ↑.
            "composer.take-back-waiting" => {
                let mut state = self.0.state.borrow_mut();
                let Some(at) = state.held.iter().rposition(|h| h.delivery.get() == Delivery::Waiting) else { return false };
                let item = state.held.remove(at);
                state.put_back([item.message]);
            }
            "composer.up" | "composer.down" => {
                let width = self.input_width();
                let up = id == "composer.up";
                let moved = self.0.state.borrow_mut().editor.vertical(width, if up { -1 } else { 1 });
                if !moved {
                    if up {
                        self.recall_older();
                    } else {
                        self.recall_newer();
                    }
                }
            }
            "conversation.start" => {
                let mut state = self.0.state.borrow_mut();
                let State { view, transcript, .. } = &mut *state;
                view.to_start(transcript, perf_now());
            }
            "conversation.latest" => self.0.state.borrow_mut().view.follow(),
            "composer.line-start" => self.0.state.borrow_mut().editor.home(),
            "composer.line-end" => self.0.state.borrow_mut().editor.end(),
            // Each says whether there was something to undo or put back; the key is theirs either way.
            "composer.undo" => {
                self.0.state.borrow_mut().editor.undo();
            }
            "composer.yank" => {
                self.0.state.borrow_mut().editor.yank();
            }
            "composer.yank-earlier" => {
                self.0.state.borrow_mut().editor.yank_earlier();
            }
            "composer.cut-to-end" => self.0.state.borrow_mut().editor.kill_to_end(),
            "composer.cut-to-start" => self.0.state.borrow_mut().editor.kill_to_start(),
            "conversation.page-up" | "conversation.page-down" => {
                let mut state = self.0.state.borrow_mut();
                let page = if id == "conversation.page-up" { state.page } else { -state.page };
                let State { view, transcript, .. } = &mut *state;
                view.scroll_by(transcript, page, perf_now());
            }
            "app.redraw" => self.0.renderer.borrow_mut().invalidate(),
            "app.help" => self.open_help(""),
            "app.settings" => {
                self.open_settings("");
            }
            // Keys pressed one after another, in an empty box where requests can be taken back. While esc has something
            // to stop or unpin (a turn begun between the two), that comes first.
            "app.take-back"
                if self.0.state.borrow().editor.is_empty()
                    && self.can().take_back
                    && !self.working()
                    && self.0.state.borrow().slots_check.is_none()
                    && self.0.state.borrow().pinned.is_none() =>
            {
                let app = self.clone();
                tokio::task::spawn_local(async move { app.pick_take_back().await });
            }
            // voice.talk is taken as the key comes in, before any of these; without a voice it does nothing.
            _ => return false,
        }
        true
    }
    /// The commands sent lately, latest first, each once: the `/` menu lists them first.
    pub(super) fn recent_commands(&self) -> Vec<String> {
        let Some(history) = &self.0.options.history else { return vec![] };
        let mut recent: Vec<String> = Vec::new();
        for line in history.borrow().sent().rev().take(RECENT_LOOK) {
            let line = string::trim(line);
            if let Some(name) = line.split_whitespace().next().filter(|_| is_command(line)) {
                if !recent.iter().any(|seen| seen == name) {
                    recent.push(name.to_string());
                }
            }
        }
        recent
    }
    pub(super) fn submit_task(&self) {
        let app = self.clone();
        let mut future = async move {
            if let Err(error) = app.submit().await {
                app.error(&error);
            }
        }
        .boxed_local();
        if let Poll::Pending = future.as_mut().poll(&mut Context::from_waker(futures::task::noop_waker_ref())) {
            tokio::task::spawn_local(future);
        }
    }
    /// The composer's words as they leave it, cleaned again as one text: what each keystroke or paste added was cleaned
    /// alone, and a run of variation selectors split between two reads is only one run here.
    fn composed(&self) -> String {
        sanitize_text(&self.0.state.borrow().editor.expanded(), &[])
    }
    /// Into the history, and, with chips, kept by its entry for ↑ to bring back as chips (this run's newest).
    fn remember_sent(&self, raw: &str, words: &Composed) {
        let Some(history) = &self.0.options.history else { return };
        history.borrow_mut().add(raw);
        let history = history.borrow();
        let Some(entry) = history.entries().last() else { return };
        let mut state = self.0.state.borrow_mut();
        state.sent_words.retain(|(kept, _)| kept != entry);
        // A paste must never restore anything that input history removed, including a secret
        // inside the chip. In that case ↑ and Ctrl-R bring back only the safe history text.
        if !words.has_chips() || string::trim(raw) != entry {
            return;
        }
        // What it named with @ comes back as words, to be named again, and fresh.
        let words = words.without_references();
        if !words.has_chips() || string::trim(&words.expanded()) != entry {
            return;
        }
        if state.sent_words.len() >= SENT_WORDS_KEPT {
            state.sent_words.remove(0);
        }
        state.sent_words.push((entry.clone(), words));
    }
    /// Whether a message is past what the session takes at once: then it's said so, and the box keeps it.
    fn too_long(&self, raw: &str) -> bool {
        if raw.len() <= MAX_MESSAGE {
            return false;
        }
        self.notice(&too_long_words(raw.len()), NoticeTone::Warn);
        true
    }
    pub(super) async fn submit(&self) -> Result<(), RuntimeError> {
        let raw = self.composed();
        // The conversation shows a long paste as its chip and the start of its first line; the model gets all of it.
        let (shown, words) = {
            let state = self.0.state.borrow();
            (state.editor.shown(), state.editor.composed())
        };
        let command = string::trim(&raw);
        if command.is_empty() {
            return Ok(());
        }
        // A message past what the session takes stays in the box, said so, rather than sent to be refused.
        if !is_command(command) && self.too_long(&raw) {
            return Ok(());
        }
        let session = self.session();
        let goal_running = {
            let state = self.0.state.borrow();
            state.goal.is_some() || state.objective.is_some()
        };
        // A turn asked for and not answered is under way, though its Running may not have reached the screen yet (a session
        // on a thread of its own says it a moment later), and so is the session's start.
        let busy = self.working() || self.0.state.borrow().starting;
        let now = Now { busy, goal_running, can: self.can(), fronts: self.has().fronts };
        let effect = commands::run(command, &now);
        if matches!(effect, Effect::Message | Effect::Loop | Effect::Inspect) && self.picture_pending() {
            return Ok(());
        }
        self.remember_sent(&raw, &words);
        self.0.state.borrow_mut().recall = None;
        match effect {
            Effect::Quit => {
                self.clear_editor();
                self.finish(0, None).await;
                return Ok(());
            }
            Effect::Settings { filter } => {
                if self.open_settings(&filter) {
                    self.clear_editor();
                }
                return Ok(());
            }
            Effect::Help { filter } => {
                self.clear_editor();
                self.open_help(&filter);
                return Ok(());
            }
            Effect::Changelog => {
                self.clear_editor();
                let since = self.0.state.borrow().news_since.clone();
                match crate::whats_new::changelog(crate::KUMI_VERSION, since.as_deref()) {
                    Some(news) => {
                        let footer = Some(format!("Every release: {}", crate::whats_new::history_link()));
                        self.0.state.borrow_mut().transcript.add(Entry::News { title: news.title, items: news.items, footer });
                        self.0.scheduler.request();
                    }
                    None => self.notice("Kumi's changelog has no notes for this version.", NoticeTone::Info),
                }
                return Ok(());
            }
            Effect::Jobs => {
                self.clear_editor();
                self.open_jobs();
                return Ok(());
            }
            Effect::Voice => {
                self.clear_editor();
                self.open_voice(None);
                return Ok(());
            }
            Effect::Audio => {
                self.clear_editor();
                if let Err(error) = self.open_audio().await {
                    self.panel_failed(&error);
                }
                return Ok(());
            }
            Effect::Fast => {
                let Some(models) = self.models() else { return Ok(()) };
                self.clear_editor();
                let current = models.current();
                // The setting, not whether this model uses it: a saved "on" can always be turned off.
                let on = !models.fast_enabled();
                let name = current.name.or(current.model).unwrap_or_else(|| "This model".into());
                match models.set_fast(on).await {
                    Ok(Some(tier)) => self.notice(
                        &format!(
                            "{} is on{}. /fast again turns it off.",
                            tier.name,
                            tier.description.map(|d| format!(": {d}")).unwrap_or_default()
                        ),
                        NoticeTone::Info,
                    ),
                    Ok(None) if on => self.notice(&format!("{name} has no faster tier to turn on."), NoticeTone::Info),
                    Ok(None) => self.notice("Back to the standard tier.", NoticeTone::Info),
                    Err(error) => self.error(&error),
                }
                return Ok(());
            }
            Effect::Model { words } if !words.is_empty() => {
                // A model named by its id: chosen as the picker chooses one, signing in first where its provider needs it.
                self.clear_editor();
                if let Err(error) = self.choose_model_item(item(words.clone(), words, "")).await {
                    self.error(&error);
                }
                return Ok(());
            }
            Effect::Model { .. } | Effect::Effort | Effect::Login | Effect::Logout => {
                self.clear_editor();
                let result = match command {
                    "/model" => self.open_models().await,
                    "/effort" => self.open_effort().await,
                    "/login" => self.open_login().await,
                    _ => self.open_logout().await,
                };
                if let Err(e) = result {
                    self.panel_failed(&e);
                }
                return Ok(());
            }
            Effect::Recipes => {
                self.clear_editor();
                if let Err(e) = self.open_recipes().await {
                    self.panel_failed(&e);
                }
            }
            Effect::Memory => {
                self.clear_editor();
                if let Err(e) = self.open_memory().await {
                    self.panel_failed(&e);
                }
            }
            Effect::Refused(Why::NotKept) => {
                self.clear_editor();
                self.notice(&super::not_kept(), NoticeTone::Info);
                return Ok(());
            }
            Effect::Refused(Why::ReadsOnly { verb }) => {
                self.clear_editor();
                self.notice(&super::reads_only(&verb), NoticeTone::Info);
                return Ok(());
            }
            Effect::Resume { word } => {
                self.clear_editor();
                let found = if word.is_empty() { None } else { Some(session.op(op::FindConversation { word: word.to_string() }).await?) };
                let result = match found {
                    None => self.open_conversations(None).await,
                    Some(ConversationMatch::One(row)) if row.current => {
                        self.notice("That's this conversation.", NoticeTone::Info);
                        Ok(())
                    }
                    Some(ConversationMatch::One(row)) => {
                        self.go_back_to(&row).await;
                        Ok(())
                    }
                    Some(ConversationMatch::Several(_)) => self.open_conversations(Some(word)).await,
                    Some(ConversationMatch::Gone) => {
                        self.notice("That conversation isn't kept any more.", NoticeTone::Info);
                        Ok(())
                    }
                    Some(ConversationMatch::None) => {
                        self.notice(&format!("No conversation {}; /resume lists them.", self.clean(&word, 60)), NoticeTone::Info);
                        Ok(())
                    }
                };
                if let Err(e) = result {
                    self.panel_failed(&e);
                }
                return Ok(());
            }
            Effect::Rename { words } => {
                if words.is_empty() {
                    let title = session.op(op::ConversationNow {}).await?.map(|now| now.title).unwrap_or_default();
                    self.0.state.borrow_mut().editor.set(&format!("/rename {title}"));
                    self.0.scheduler.request();
                    return Ok(());
                }
                self.clear_editor();
                let (first, rest) = words.split_once(' ').map(|(a, b)| (a, string::trim(b))).unwrap_or((words.as_str(), ""));
                let kept = !rest.is_empty()
                    && matches!(session.op(op::FindConversation { word: first.into() }).await?, ConversationMatch::One(row) if row.id == first);
                let (id, name) = if kept { (Some(first), rest) } else { (None, words.as_str()) };
                if session.op(op::RenameConversation { id: id.map(Into::into), name: Some(name.into()) }).await? {
                    self.notice(&format!("Named “{}”.", self.clean(name, 60)), NoticeTone::Info);
                } else {
                    self.notice("That conversation isn't kept any more.", NoticeTone::Info);
                }
                return Ok(());
            }
            Effect::Fork { name } => {
                self.clear_editor();
                if self.working() {
                    let words = self.key_words(
                        "app.stop",
                        "Kumi is still working: fork once it's done, or press {} to stop it.",
                        "Kumi is still working: fork once it's done.",
                    );
                    self.notice(&words, NoticeTone::Info);
                    return Ok(());
                }
                if session.op(op::ForkConversation { name: (!name.is_empty()).then(|| name.clone()), before: None }).await?.is_none() {
                    self.notice("Nothing to fork yet: ask something first.", NoticeTone::Info);
                }
                return Ok(());
            }
            Effect::Recipe => {
                let (name, with) = match panels::recipe_command(command) {
                    Ok(parsed) => parsed,
                    Err(how) => {
                        self.notice(&how, NoticeTone::Info);
                        return Ok(());
                    }
                };
                let recipes = session.op(op::Recipes {}).await?;
                let lower = name.to_lowercase();
                let Some(recipe) =
                    recipes.iter().find(|r| r.name == name).or_else(|| recipes.iter().find(|r| r.name.to_lowercase() == lower))
                else {
                    self.notice(&format!("Kumi keeps no recipe called “{name}”; /recipes lists them."), NoticeTone::Info);
                    return Ok(());
                };
                if let Some(problem) = panels::recipe_blanks_problem(recipe, &with) {
                    self.notice(&problem, NoticeTone::Warn);
                    return Ok(());
                }
                // The line stays in the box while Kumi works, to run once it's done.
                if self.working() {
                    let again = self.key_words("composer.send", "press {} again", "send it again");
                    let words = self.key_words(
                        "app.stop",
                        &format!("Kumi is still working: {again} once it's done, or {{}} to stop it."),
                        &format!("Kumi is still working: {again} once it's done."),
                    );
                    self.notice(&words, NoticeTone::Info);
                    return Ok(());
                }
                self.clear_editor();
                self.run_recipe_now(recipe, with).await;
                return Ok(());
            }
            Effect::Note => {
                let Some((id, words)) = panels::note_command(command) else {
                    self.notice("Give the note's id and its new words: /note p3 Prefers short reverbs on drums", NoticeTone::Info);
                    return Ok(());
                };
                match session.op(op::ChangeNote { id: id.clone(), change: NoteChange::Text(words) }).await {
                    Ok(Some(_)) => {
                        self.clear_editor();
                        self.notice(&format!("Changed note {id}."), NoticeTone::Info);
                    }
                    Ok(None) => self.notice(&format!("There's no note {id}; /memory lists them."), NoticeTone::Info),
                    Err(error) => self.notice(&error.message(), NoticeTone::Warn),
                }
                return Ok(());
            }
            Effect::Stop => {
                self.clear_editor();
                if self.0.state.borrow().connection != ConnectionState::Connected {
                    self.notice(
                        &format!("{} isn't connected, so there's nothing for Kumi to stop.", crate::daw::words().app),
                        NoticeTone::Info,
                    );
                    return Ok(());
                }
                if self.mark_stop() {
                    let _ = session.op(op::Cancel {}).await;
                }
                // A DAW Kumi can't stop says so (its own key stops it), not that a stop failed just now.
                if !crate::daw::profile().caps.stop_transport {
                    let app = crate::daw::words().app;
                    self.notice(&format!("Kumi can't stop {app} yet; press space in {app} to stop it."), NoticeTone::Info);
                    return Ok(());
                }
                if !session.op(op::StopDaw {}).await? {
                    self.notice(
                        &format!("Kumi couldn't stop {0} just now; press space in {0} to stop it.", crate::daw::words().app),
                        NoticeTone::Warn,
                    );
                }
                return Ok(());
            }
            Effect::Daw => {
                let Some(switch) = self.0.options.switch_daw.clone() else { return Ok(()) };
                self.clear_editor();
                match crate::daw::daw_command(&command["/daw".len()..]) {
                    crate::daw::DawCommand::Say(words) => self.notice(&words, NoticeTone::Info),
                    crate::daw::DawCommand::Switch(_, _) if self.working() => {
                        let words = self.key_words(
                            "app.stop",
                            "Kumi is working; /daw once it's done ({} stops it).",
                            "Kumi is working; /daw once it's done.",
                        );
                        self.notice(&words, NoticeTone::Info);
                    }
                    crate::daw::DawCommand::Switch(daw, words) => {
                        self.notice(&words, NoticeTone::Info);
                        switch(daw);
                        self.reopen().await;
                    }
                }
                return Ok(());
            }
            Effect::Update => {
                self.clear_editor();
                if let Err(e) = self.open_update().await {
                    self.panel_failed(&e);
                }
                return Ok(());
            }
            Effect::Slots => {
                self.clear_editor();
                let words = command["/slots".len()..].to_string();
                // One swap at a time: a model's fetch can take minutes.
                if self.0.state.borrow().slots_check.is_some()
                    && kumi_listening::slots::parse(&words) != Ok(kumi_listening::slots::Asked::Show)
                {
                    let words = match self.0.keymap.key("app.stop") {
                        Some(key) => format!("Kumi is still trying a model for /slots: wait for it, or {} stops it.", capitalized(&key)),
                        None => "Kumi is still trying a model for /slots: wait for it.".into(),
                    };
                    self.notice(&words, NoticeTone::Info);
                    return Ok(());
                }
                // Its own stop, Esc: a model's download takes as long as it takes (a listening model's check has its own
                // minute and a half). What's under way comes as notices (`slots-progress` events).
                let id = {
                    let mut state = self.0.state.borrow_mut();
                    let id = state.next_slots;
                    state.next_slots += 1;
                    state.slots_check.get_or_insert(id);
                    id
                };
                let said = session.op(op::Slots { id, words }).await;
                let ended = self.0.state.borrow().slots_check == Some(id);
                if ended {
                    self.0.state.borrow_mut().slots_check = None;
                }
                match said {
                    Ok(kumi_listening::slots::Said::Slots { lines, footer }) => {
                        self.0.state.borrow_mut().transcript.add(Entry::News {
                            title: "Model slots".into(),
                            items: lines,
                            footer: Some(footer),
                        });
                        self.0.scheduler.request();
                    }
                    Ok(kumi_listening::slots::Said::Done(text)) => self.notice(&text, NoticeTone::Info),
                    Ok(kumi_listening::slots::Said::Refused(text)) => self.notice(&text, NoticeTone::Warn),
                    Err(error) => self.notice(&error.to_string(), NoticeTone::Warn),
                }
                return Ok(());
            }
            Effect::Music => {
                self.clear_editor();
                self.music_command(&command["/music".len()..]).await;
                return Ok(());
            }
            Effect::Map => {
                self.clear_editor();
                self.map_command(&command["/map".len()..]).await;
                return Ok(());
            }
            Effect::Palette => {
                self.clear_editor();
                self.palette_command(&command["/palette".len()..]).await;
                return Ok(());
            }
            Effect::Status => {
                self.clear_editor();
                let status = session.status();
                let library = session.library().or_else(|| self.0.state.borrow().library.clone());
                let library = library_line(library.as_ref());
                let state = if status.state == TurnState::Idle { "Ready".into() } else { enum_name(&status.state) };
                let turns = if let Some(max) = status.max_turns.filter(|n| *n != 0) {
                    format!("{} of {max} turns", status.turns)
                } else {
                    format!("{} {}", status.turns, if status.turns == 1 { "turn" } else { "turns" })
                };
                self.notice(
                    &format!(
                        "{state} · {} · {} · {turns}{}{}{}",
                        match self.0.state.borrow().focus.as_ref().and_then(|focus| focus.busy.clone()) {
                            Some(why) => format!("{} is busy: {why}", crate::daw::words().app),
                            None => format!("{} {}", crate::daw::words().app, enum_name(&status.connection)),
                        },
                        self.model_label().unwrap_or_else(|| "no model".into()),
                        status.observation.as_ref().filter(|s| !s.is_empty()).map(|s| format!(" · {s}")).unwrap_or_default(),
                        library.map(|l| format!(" · {l}")).unwrap_or_default(),
                        self.tokens_used()
                    ),
                    NoticeTone::Info,
                );
                // Where Kumi's lines reach a producer working in the DAW (Live's say so in its own settings): its status bar, or
                // none to write to.
                let profile = crate::daw::profile();
                if !matches!(profile.id, Some(kumi_types::daw::DawId::Ableton) | None) {
                    let app = profile.words.app;
                    self.notice(
                        &if profile.caps.status_line {
                            format!("While you work in {app}, Kumi's lines show in its status bar too.")
                        } else {
                            format!("{app} has no status bar Kumi can write to: while you work there, Kumi tells you by notification.")
                        },
                        NoticeTone::Info,
                    );
                }
                if let Some(line) = remembered_line(session.op(op::Remembered {}).await?) {
                    self.notice(&line, NoticeTone::Info);
                }
                if let Some(now) = session.op(op::ConversationNow {}).await? {
                    self.notice(&conversation_line(&now, |text| self.clean(text, 60)), NoticeTone::Info);
                }
                return Ok(());
            }
            Effect::Btw => {
                self.clear_editor();
                let question = string::trim(&command[4..]);
                if !question.is_empty() {
                    self.ask(question);
                } else {
                    let len = self.0.state.borrow().asides.len();
                    if len > 0 {
                        self.open_overlay(AsidePanel { at: len - 1, scroll: 0 });
                    } else {
                        self.notice("Ask on the side with /btw and your question: Kumi answers from the conversation so far, without stopping what it's doing.",NoticeTone::Info);
                    }
                }
                self.0.scheduler.request();
                return Ok(());
            }
            Effect::Message if now.busy => {
                let when = {
                    let mut state = self.0.state.borrow_mut();
                    let separate = state.needs_own_turn();
                    state.editor.clear();
                    if state.current.is_none() && !state.pending_turn {
                        state.activity = "getting ready".into();
                    }
                    if (state.current.is_some() || state.pending_turn) && !separate {
                        "now"
                    } else {
                        "after"
                    }
                };
                self.hold(raw, shown, words, when);
                return Ok(());
            }
            effect @ (Effect::PauseGoal | Effect::PauseLoop) => {
                self.clear_editor();
                if self.working() {
                    self.cancel();
                } else {
                    self.notice(
                        if effect == Effect::PauseLoop { "There's no loop running to pause." } else { "There's no goal running to pause." },
                        NoticeTone::Info,
                    );
                }
            }
            Effect::StopGoal => {
                self.clear_editor();
                if !session.op(op::StopGoal {}).await? {
                    self.notice("There's no goal to stop.", NoticeTone::Info);
                }
                return Ok(());
            }
            Effect::StopLoop => {
                self.clear_editor();
                if !(self.can().stop_loop && session.op(op::StopLoop {}).await?) {
                    if self.working() {
                        self.cancel();
                    } else {
                        self.notice("There's no loop to stop.", NoticeTone::Info);
                    }
                }
                return Ok(());
            }
            Effect::ShowGoal => {
                self.clear_editor();
                self.0.tabs.show("goal");
                // (W6-2: asked for, the drawer opens on it)
                self.open_pane(super::drawer::DrawerTab::Tabs);
                self.0.scheduler.request();
                return Ok(());
            }
            Effect::Refused(Why::Busy { verb }) => {
                let words = self.key_words(
                    "app.stop",
                    &format!("Kumi is still working: {verb} once it's done, or press {{}} to stop it first."),
                    &format!("Kumi is still working: {verb} once it's done."),
                );
                self.notice(&words, NoticeTone::Info);
                return Ok(());
            }
            Effect::Goal => {
                self.clear_editor();
                let text = string::trim(&command[5..]);
                let clean = string::trim(&self.clean(&raw, usize::MAX)).to_string();
                {
                    let mut state = self.0.state.borrow_mut();
                    if !text.is_empty() {
                        state.transcript.add(Entry::User { text: clean });
                    }
                    state.activity = if !text.is_empty() { "setting up the goal" } else { "picking the goal up" }.into();
                    state.last_sent = None;
                    state.pending_turn = true;
                    state.turns_asked += 1;
                }
                self.0.tabs.show("goal");
                self.0.scheduler.request();
                let goal = session.op(op::Goal { text: (!text.is_empty()).then(|| text.to_string()) }).await;
                self.0.state.borrow_mut().failed |= goal.is_err();
                self.turn_answered(TurnReply::Settled);
                if let Err(error) = goal {
                    if !self.0.state.borrow().closing {
                        self.error(&error);
                    }
                }
                self.0.scheduler.request();
                return Ok(());
            }
            Effect::Decisions { words } => {
                self.clear_editor();
                let text = match session.op(op::Decisions { words }).await {
                    Ok(text) => text,
                    Err(why) => {
                        let mut state = self.0.state.borrow_mut();
                        if state.editor.is_empty() && !why.message().contains("write committed") {
                            state.editor.set(command);
                        }
                        return Err(why);
                    }
                };
                self.resumed_words(vec![TranscriptLine { role: TranscriptRole::Assistant, text, tools: None }]);
                self.0.state.borrow_mut().view.follow();
                self.0.scheduler.request();
                return Ok(());
            }
            Effect::KeepStudy => {
                self.clear_editor();
                session.op(op::KeepStudy {}).await?;
                return Ok(());
            }
            Effect::ShowStudy { id } => {
                self.clear_editor();
                let text = session.op(op::ReadStudy { id }).await?;
                self.resumed_words(vec![TranscriptLine { role: TranscriptRole::Assistant, text, tools: None }]);
                self.0.state.borrow_mut().view.follow();
                self.0.scheduler.request();
                return Ok(());
            }
            Effect::Loop | Effect::Inspect => {
                self.clear_editor();
                let message = self.0.state.borrow_mut().take_message(raw, words);
                self.send_message(message, None);
                return Ok(());
            }
            Effect::Undo => {
                self.clear_editor();
                self.undo(None).await;
                return Ok(());
            }
            Effect::TakeBack { words } => {
                self.clear_editor();
                self.take_back(&words).await;
                return Ok(());
            }
            Effect::Copy => {
                self.clear_editor();
                self.copy_last_answer();
                return Ok(());
            }
            Effect::Export { words } => {
                self.clear_editor();
                self.export_as(&words).await;
                return Ok(());
            }
            Effect::Share => {
                self.clear_editor();
                self.share().await;
                return Ok(());
            }
            Effect::Willington => {
                let Some((willington, on)) = self.willington() else { return Ok(()) };
                self.clear_editor();
                match (willington.set)(!on).await {
                    Ok(said) => {
                        self.0.state.borrow_mut().willington_off = on;
                        self.notice(said, NoticeTone::Info);
                        // The bridge picks the switch up within a second; the model, from the next message.
                        session.op(op::Reconfigure {}).await?;
                    }
                    Err(error) => self.notice(
                        &format!("Kumi couldn't turn Willington's bindings {}: {error}", if on { "off" } else { "on" }),
                        NoticeTone::Warn,
                    ),
                }
                self.0.scheduler.request();
                return Ok(());
            }
            Effect::Refresh => {
                self.ready_for_more();
                let result = {
                    self.0.state.borrow_mut().activity = format!("reading your {}", crate::daw::words().place);
                    session.op(op::Refresh {}).await
                };
                self.settled(result);
            }
            Effect::New { name } => {
                self.ready_for_more();
                let result = {
                    {
                        let mut state = self.0.state.borrow_mut();
                        state.activity = "starting fresh".into();
                        if !state.transcript.is_empty() {
                            state.transcript.add(Entry::Divider { text: "New conversation. Kumi won't use what's above".into() });
                        }
                        state.current = None;
                        state.watching = false;
                        // (W6-1: a fresh conversation fills the model's context anew)
                        state.last_call = None;
                    }
                    let started = session.op(op::NewConversation {}).await;
                    // Its name, kept with it from its first save.
                    if started.is_ok() && !name.is_empty() {
                        if self.can().conversations {
                            session.op(op::RenameConversation { id: None, name: Some(name.clone()) }).await?;
                        } else {
                            self.notice(&super::not_kept(), NoticeTone::Info);
                        }
                    }
                    started
                };
                self.settled(result);
            }
            Effect::Reconnect => {
                self.ready_for_more();
                let result = {
                    self.0.state.borrow_mut().activity = format!("connecting to {}", crate::daw::words().app);
                    let result = session.op(op::Reconnect {}).await;
                    // REAPER's and Renoise's integrations retire their rows as they close, each in its DAW's words.
                    if result.is_ok() && crate::daw::current().id() == kumi_types::daw::DawId::Ableton {
                        for change in self.0.state.borrow_mut().records.changes_mut() {
                            if matches!(change.state, ChangeState::Applied | ChangeState::Unsure) {
                                change.state = ChangeState::Expired;
                                change.note =
                                    Some("Kumi reconnected to Live since, so it can't undo this; Live's own undo still can.".into());
                            }
                        }
                    }
                    result
                };
                self.settled(result);
            }
            Effect::Unknown { name } => {
                self.ready_for_more();
                let result = {
                    self.notice(&format!("There's no {} command. Type / to see them.", name), NoticeTone::Info);
                    Ok(())
                };
                self.settled(result);
            }
            Effect::Message => {
                self.ready_for_more();
                let text = string::trim(&self.clean(&shown, usize::MAX)).to_string();
                let (message, entry) = {
                    let mut state = self.0.state.borrow_mut();
                    let entry = state.transcript.add(Entry::User { text });
                    (state.take_message(raw, words), entry)
                };
                if message.attachments.is_empty() && message.words.references().is_empty() && self.instant(&message.text).await {
                    return Ok(());
                }
                self.send_message(message, Some(entry));
                return Ok(());
            }
        }
        Ok(())
    }
    /// The box cleared and the conversation back at its latest, as a line runs.
    fn ready_for_more(&self) {
        self.clear_editor();
        self.0.state.borrow_mut().view.follow();
    }
    /// What a line asked of the session, settled: what went wrong said (unless Kumi is closing), and the screen drawn.
    fn settled(&self, result: Result<(), RuntimeError>) {
        if let Err(error) = result {
            self.0.state.borrow_mut().pending_turn = false;
            if !self.0.state.borrow().closing {
                self.error(&error);
            }
        }
        self.0.scheduler.request();
    }
    fn clear_editor(&self) {
        self.0.state.borrow_mut().editor.clear();
    }
    /// ctrl+c on words not sent: they're kept among the history's entries while Kumi runs, whole and never written to its
    /// file, so ↑ brings them back, and the box empties as a step ctrl+- takes back. An earlier message ↑ is showing,
    /// unchanged, is in the history already.
    fn erase_draft(&self) {
        let (text, shown) = {
            let state = self.0.state.borrow();
            (state.editor.expanded(), state.recall.as_ref().map(|(index, _)| *index))
        };
        if let Some(history) = &self.0.options.history {
            let unchanged = shown.is_some_and(|index| history.borrow().entries().get(index) == Some(&text));
            if !unchanged {
                history.borrow_mut().keep(&text);
            }
        }
        self.0.state.borrow_mut().editor.erase();
    }
    /// /willington, with whether the bindings are on, while the bridge in Live carries Willington.
    pub(super) fn willington(&self) -> Option<(kumi_daw::provider::Toggle, bool)> {
        let willington = self.0.options.willington.clone()?;
        let on = (willington.on)()?;
        Some((willington, on))
    }
    /// Files that go with the next message; the same file twice is added once.
    pub(super) fn add_attachments(&self, files: Vec<Attachment>) {
        let mut state = self.0.state.borrow_mut();
        for file in files {
            if !state.attachments.iter().any(|a| a.path == file.path) {
                state.attachments.push(file);
            }
        }
        drop(state);
        self.0.scheduler.request();
    }
    /// Clipboard capture is asynchronous. Don't send a message without the picture just requested.
    pub(super) fn picture_pending(&self) -> bool {
        if !self.0.state.borrow().pasting {
            return false;
        }
        self.toast("Still reading the picture. Send once it appears.", NoticeTone::Info);
        true
    }
    /// ctrl+v: a picture on the clipboard, such as a screenshot, goes with the next message.
    fn paste_picture(&self) {
        // One read at a time: PowerShell takes a couple of seconds to start.
        if std::mem::replace(&mut self.0.state.borrow_mut().pasting, true) {
            return;
        }
        self.notice("Reading the clipboard…", NoticeTone::Info);
        self.task(|app| async move {
            let env = attach::lossy_env();
            let folder = std::path::PathBuf::from(crate::config::kumi_dir(&env)).join("attachments");
            let read = attach::clipboard_picture(&folder).await;
            app.0.state.borrow_mut().pasting = false;
            match read {
                Ok(Some(path)) => app.add_attachments(attach::attachment(&path).into_iter().collect()),
                Ok(None) => app.notice("There's no picture on the clipboard. Drag a file in, or paste its path.", NoticeTone::Info),
                Err(why) => app.notice(&format!("Kumi couldn't read the clipboard: {why}"), NoticeTone::Warn),
            }
            Ok(())
        });
    }
    /// A message that's a fixed phrase ("tempo 124", "mute drums") changes Live at once, with no model call; its
    /// answer says what changed, marked instant, and the change is in HISTORY with its undo. Anything else, or a phrase
    /// Kumi can't run as asked (a track it can't tell for sure), goes to the model as written.
    async fn instant(&self, raw: &str) -> bool {
        if !self.0.preferences.get().instant || !self.can().instant || kumi_agent::core::phrases::parse(raw).is_none() {
            return false;
        }
        let started = perf_now();
        {
            let mut state = self.0.state.borrow_mut();
            state.instant_running = true;
            state.last_sent = None;
            state.failed = false;
            state.last_stop = None;
            // The DAW can go idle before we know whether the model needs to handle this phrase.
            state.turns_asked += 1;
            state.activity = "changing".into();
        }
        self.0.scheduler.request();
        let outcome = self.session().op(op::Instant { text: raw.into() }).await;
        let (stopped, failed) = {
            let mut state = self.0.state.borrow_mut();
            state.instant_running = false;
            state.failed |= outcome.is_err();
            (state.stop_requested, state.failed)
        };
        let Ok(Some(outcome)) = outcome else {
            // Only an unresolved phrase can fall back to the model. A failed refresh also returns None.
            self.turn_answered(if stopped || failed { TurnReply::Settled } else { TurnReply::TryModel });
            if stopped {
                self.notice("Stopped before sending the phrase to the model.", NoticeTone::Info);
            } else if let Err(error) = outcome {
                self.error(&error);
            }
            return stopped || failed;
        };
        let text = string::trim(&self.clean(&outcome.text, 2000)).to_string();
        let mut state = self.0.state.borrow_mut();
        state.failed |= outcome.is_error;
        state.transcript.add(Entry::Assistant {
            text: if outcome.is_error { text } else { format!("{text} · instant") },
            steps: vec![],
            status: if outcome.is_error { AnswerStatus::Failed } else { AnswerStatus::Done },
            elapsed_ms: Some(number::round(perf_now() - started)),
            started_at: Some(started),
            thinking: None,
            footer: None,
        });
        state.view.follow();
        drop(state);
        self.turn_answered(TurnReply::Settled);
        self.0.scheduler.request();
        true
    }
    /// Reserve the turn before yielding to input or jobs. The composer can already hold a different draft
    /// by the time the session finishes reading this request's files.
    pub(super) fn send_message(&self, message: Outgoing, entry: Option<EntryRef>) {
        let request = op::Submit {
            input: message.text.clone(),
            pinned: message.pinned.as_ref().map(|p| p.pin.clone()),
            attachments: message.attachments.clone(),
            references: message.words.references(),
        };
        {
            let mut state = self.0.state.borrow_mut();
            if state.closing {
                return;
            }
            state.activity = "thinking".into();
            state.pending_turn = true;
            state.turns_asked += 1;
            state.last_sent = Some(message);
        }
        self.0.scheduler.request();
        self.when_answered(request, move |app, sent| {
            if let Err(error) = &sent {
                let mut state = app.0.state.borrow_mut();
                state.pending_turn = false;
                if !state.closing {
                    if let Some(entry) = entry {
                        state.transcript.remove(&entry);
                    }
                    state.return_last();
                    drop(state);
                    app.error(error);
                }
            }
            app.turn_answered(if sent.is_ok() { TurnReply::Submitted } else { TurnReply::Returned });
            app.0.scheduler.request();
        });
    }
    fn ask(&self, question: &str) {
        let id = {
            let mut state = self.0.state.borrow_mut();
            state.next_aside += 1;
            state.next_aside - 1
        };
        let aside = Rc::new(RefCell::new(Aside {
            id,
            question: self.clean(question, usize::MAX),
            answer: String::new(),
            stream: StreamingText::new(&self.0.state.borrow().secrets),
            state: "asking",
            stopped: false,
        }));
        let at = {
            let mut state = self.0.state.borrow_mut();
            state.asides.push(aside.clone());
            if state.asides.len() > 20 {
                state.asides.remove(0);
            }
            state.asides.len() - 1
        };
        self.open_overlay(AsidePanel { at, scroll: 0 });
        let question = question.to_string();
        self.task(move |app| async move {
            // Its words come as `aside` events while it's answered.
            let result = app.session().op(op::Aside { id, question }).await;
            match result {
                Ok(answer) => {
                    let mut aside = aside.borrow_mut();
                    let tail = aside.stream.finish();
                    aside.answer.push_str(&tail);
                    if string::trim(&aside.answer).is_empty() {
                        aside.answer = app.clean(&answer, usize::MAX);
                    }
                    aside.state = "done";
                }
                Err(error) => {
                    let mut aside = aside.borrow_mut();
                    aside.state = "failed";
                    if !aside.stopped {
                        aside.answer = safe_error_message(Some(&error.message()), &app.0.state.borrow().secrets);
                    }
                }
            }
            if !app.0.state.borrow().closing {
                app.0.scheduler.request();
            }
            Ok(())
        });
    }
    /// Text onto the clipboard: through the terminal (OSC 52, which reaches the producer's clipboard over SSH too), and
    /// with this computer's own tool where Kumi runs in front of the producer, for terminals that don't take OSC 52.
    /// Says whether this computer's tool took it; the terminal never says.
    pub(super) fn copy_text(&self, text: &str) -> bool {
        self.0.tty.write(&format!("\x1b]52;c;{}\x07", base64::engine::general_purpose::STANDARD.encode(text)));
        self.0.options.copy.as_ref().is_some_and(|copy| copy(text))
    }
    fn copy_last_answer(&self) {
        let answer = self.0.state.borrow().transcript.entries.iter().rev().find_map(|e| {
            if let Entry::Assistant { text, .. } = &*e.borrow() {
                (!string::trim(text).is_empty()).then(|| e.last_reply(text).to_owned())
            } else {
                None
            }
        });
        let Some(answer) = answer else {
            self.notice("There's no answer to copy yet.", NoticeTone::Info);
            return;
        };
        let text = string::trim(&self.clean(&answer, usize::MAX)).to_string();
        if text.len() > 64 * 1024 {
            self.notice("That answer is too long to copy this way; hold Shift and drag to select it.", NoticeTone::Info);
            return;
        }
        self.copy_text(&text);
        self.notice(
            "Copied Kumi's last answer. If it didn't arrive, your terminal may not allow it: hold Shift and drag to select instead.",
            NoticeTone::Info,
        );
    }
    pub(super) async fn undo(&self, id: Option<&str>) {
        if self.0.state.borrow().closing || self.0.state.borrow().undoing {
            return;
        }
        if self.working() {
            let words = self.key_words(
                "app.stop",
                "Kumi is still working. Press {} to stop it first, then undo.",
                "Kumi is still working: undo once it's done.",
            );
            self.notice(&words, NoticeTone::Info);
            return;
        }
        if id.is_none() && !self.0.state.borrow().records.changes().iter().any(|c| c.state == ChangeState::Applied) {
            self.notice("There's nothing of Kumi's to undo.", NoticeTone::Info);
            return;
        }
        {
            let mut state = self.0.state.borrow_mut();
            state.undoing = true;
            state.activity = "undoing".into();
        }
        self.0.scheduler.request();
        match self.session().op(op::Undo { id: id.map(Into::into) }).await {
            Ok(Some(change)) => {
                if change.state == ChangeState::Undone {
                    self.notice(&format!("Undid: {}", change.title), NoticeTone::Info);
                } else {
                    self.notice(
                        string::trim(&format!("Kept: {}. {}", change.title, change.note.as_deref().unwrap_or(""))),
                        NoticeTone::Warn,
                    );
                }
            }
            Err(error) => {
                if !self.0.state.borrow().closing {
                    self.error(&error);
                }
            }
            _ => {}
        }
        self.0.state.borrow_mut().undoing = false;
        self.0.scheduler.request();
    }
    /// Undoes a plan's change across several tracks (`ids`, newest first) as one: each of its changes, stopping at one
    /// Kumi keeps, then says once what it took back, which it kept and that the ones before it are as they were.
    pub(super) async fn undo_run(&self, ids: &[String], title: &str) {
        if self.0.state.borrow().closing || self.0.state.borrow().undoing {
            return;
        }
        if self.working() {
            let words = self.key_words(
                "app.stop",
                "Kumi is still working. Press {} to stop it first, then undo.",
                "Kumi is still working: undo once it's done.",
            );
            self.notice(&words, NoticeTone::Info);
            return;
        }
        {
            let mut state = self.0.state.borrow_mut();
            state.undoing = true;
            state.activity = "undoing".into();
        }
        self.0.scheduler.request();
        let (mut undone, mut kept) = (0, None);
        for id in ids {
            match self.session().op(op::Undo { id: Some(id.clone()) }).await {
                Ok(Some(change)) if change.state != ChangeState::Undone => {
                    kept = Some(change);
                    break;
                }
                Ok(_) => undone += 1,
                Err(error) => {
                    if !self.0.state.borrow().closing {
                        self.error(&error);
                        if undone > 0 {
                            self.notice(&format!("Undid {undone} of {} before that.", ids.len()), NoticeTone::Warn);
                        }
                    }
                    self.0.state.borrow_mut().undoing = false;
                    self.0.scheduler.request();
                    return;
                }
            }
        }
        match kept {
            // "Undid 1 of 3. Kept: Bass muted. (why) The 1 before it is as it was."
            Some(change) => {
                let before = ids.len() - undone - 1;
                let left = match before {
                    0 => String::new(),
                    1 => " The 1 before it is as it was.".into(),
                    n => format!(" The {n} before it are as they were."),
                };
                let why = change.note.as_deref().map(|note| format!(" {note}")).unwrap_or_default();
                let said = format!("Undid {undone} of {}. Kept: {}.{why}{left}", ids.len(), change.title);
                self.notice(string::trim(&said), NoticeTone::Warn)
            }
            None => self.notice(&format!("Undid: {title}"), NoticeTone::Info),
        }
        self.0.state.borrow_mut().undoing = false;
        self.0.scheduler.request();
    }
    pub(super) fn scroll_by(&self, lines: i32) {
        let mut state = self.0.state.borrow_mut();
        let State { view, transcript, .. } = &mut *state;
        view.scroll_by(transcript, lines, perf_now());
    }
    pub(super) fn layout_for(columns: i32) -> (i32, i32) {
        let pane = if columns >= super::drawer::PANE_COLUMNS { ((columns as f64 * 0.34).floor() as i32).clamp(36, 46) } else { 0 };
        (pane, columns - pane)
    }
    /// The side pane's width and the conversation's at this many columns: none for the pane once put away (ctrl+\).
    pub(super) fn layout(&self, columns: i32) -> (i32, i32) {
        if self.0.state.borrow().pane_away {
            (0, columns)
        } else {
            Self::layout_for(columns)
        }
    }
    /// The input box's columns: the conversation's, but for a blank one before the side pane's frame.
    pub(super) fn box_columns(pane: i32, left: i32) -> i32 {
        left - i32::from(pane != 0)
    }
    /// How wide the text is in an input box this many columns wide: what's inside its frame.
    pub(super) fn box_text(columns: i32) -> i32 {
        (columns - 2 * super::super::frame::INSET).max(1)
    }
    pub(super) fn input_width(&self) -> i32 {
        let (pane, left) = self.layout(self.0.tty.size().columns);
        Self::box_text(Self::box_columns(pane, left))
    }
    /// Whether the pane at this window's size has tabs and FOCUS's tree for the keyboard to go into: the side pane and
    /// the drawer do (Shift-Tab and Tab bring them back or open them), the strip doesn't.
    pub(super) fn pane_has_keys(&self) -> bool {
        let size = self.0.tty.size();
        !super::drawer::strip_only(size.columns, size.rows)
    }
}
/// How soon a press on the same cell counts with the one before: a double or a triple click.
const CLICK_MS: f64 = 400.;
/// What a toast says of a copy: the words, when they're on one line, else how many lines. Where only the terminal
/// took them (over SSH, or with no clipboard tool here), they arrive only if it allows it, so it says how to use the
/// terminal's own selection instead (Option-drag in iTerm2).
fn copied_words(text: &str, here: bool, iterm: bool) -> String {
    let lines = text.lines().count();
    if here {
        return if lines > 1 { format!("Copied {lines} lines") } else { format!("Copied “{}”", truncate(text.trim(), 40)) };
    }
    let what = if lines > 1 { format!(" {lines} lines") } else { String::new() };
    format!("Copied{what} if the terminal allows it · or {}-drag", if iterm { "option" } else { "shift" })
}

/// How many of the lines sent last the `/` menu looks through for the commands used lately.
const RECENT_LOOK: usize = 200;

/// What a command does, as the menu and the help say it: in the DAW's words (Live's as written, for Live).
pub(super) fn about(command: &Command) -> String {
    command.about(crate::daw::words(), crate::daw::current().id() == kumi_types::daw::DawId::Ableton)
}
fn enum_name(value: &impl serde::Serialize) -> String {
    serde_json::to_value(value).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}
