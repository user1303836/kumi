//! Shortcuts and examples on an empty conversation. A click only prepares a request.
use super::super::width::text_width;
use super::drawing::st;
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Help,
    Settings,
    Fill(&'static str),
}

impl TuiApp {
    pub(super) fn welcome_ready(&self) -> bool {
        let state = self.0.state.borrow();
        state.transcript.is_empty()
            && self.free_for_prompt(&state)
            && !self.working()
            && state.tree_cursor.is_none()
            && !self.0.tabs.inside()
            && state.map.is_none()
    }

    /// Prefer complete, remapped shortcuts. Drop individual ones when space runs out.
    pub(super) fn welcome_shortcuts(&self, screen: &mut Screen, x: i32, y: i32, width: i32) {
        let help = self.0.keymap.key("app.help").unwrap_or_else(|| "?".into());
        let settings = self.0.keymap.key("app.settings").unwrap_or_else(|| "/settings".into());
        let connected = self.0.state.borrow().connection == ConnectionState::Connected;
        let mut labels = vec![];
        let mut used = 0;
        let spacing = if width < 21 { 1 } else { 3 };
        for (key, label, action) in [
            (help.as_str(), "help", Action::Help),
            (settings.as_str(), "settings", Action::Settings),
            ("/", "commands", Action::Fill("/")),
            ("@", "tracks", Action::Fill("@")),
        ] {
            if key == "@" && !connected {
                continue;
            }
            let room = text_width(key) + 1 + text_width(label);
            let gap = if labels.is_empty() { 0 } else { spacing };
            if used + gap + room <= width {
                labels.push((key, label, action));
                used += gap + room;
            }
        }
        let mut at = x + (width - used) / 2;
        let mut state = self.0.state.borrow_mut();
        for (key, label, action) in labels {
            let end = screen.put(at, y, key, &st::ACCENT);
            let end = screen.put(end + 1, y, label, &st::DIM);
            state.welcome.push((Rect::new(at, y, end - at, 1), action));
            at = end + spacing;
        }
    }

    pub(super) fn welcome_at(&self, x: i32, y: i32) -> Option<Action> {
        if !self.0.options.mouse || !self.welcome_ready() {
            return None;
        }
        self.0
            .state
            .borrow()
            .welcome
            .iter()
            .find_map(|(area, action)| (area.y == y && x >= area.x && x < area.x + area.width).then_some(*action))
    }

    pub(super) fn use_welcome(&self, action: Action) {
        match action {
            Action::Help => self.open_help(""),
            Action::Settings => {
                self.open_settings("");
            }
            Action::Fill(text) => {
                // Keep subsequent edits in their own undo step.
                self.type_into_box(text, false);
                self.follow_references();
            }
        }
    }
}
