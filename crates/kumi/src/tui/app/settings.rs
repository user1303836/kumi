//! The producer's settings. Keep the draft under the panel and apply a change only after it is saved.
use super::super::{
    render::Cursor,
    style::{self, Theme as Palette},
    width::{graphemes, text_width, truncate, truncate_left},
};
use super::draw_panel::{panel_width, say, Line};
use super::drawing::{sp, st};
use super::*;
use serde_json::json;

#[derive(Clone, Copy)]
pub(super) struct Preferences {
    pub theme: Option<&'static Palette>,
    pub context_meter: ContextMeter,
    pub progress_line: bool,
    pub copy_on_select: bool,
    pub transcript_on_quit: bool,
    pub instant: bool,
    pub away: AwaySettings,
    full_repaint: Option<bool>,
    // The running terminal and session keep their startup values until the next launch.
    mouse: bool,
    keep_awake: bool,
    whats_new: bool,
    update_check: bool,
}

impl Preferences {
    pub(super) fn new(options: &TuiOptions) -> Self {
        let file = options.settings_file.as_deref().map(crate::config::read_settings).unwrap_or_default();
        Self {
            theme: options.theme,
            context_meter: options.context_meter,
            progress_line: file.progress_line != Some(false),
            copy_on_select: options.copy_on_select,
            transcript_on_quit: options.transcript_on_quit,
            instant: options.instant,
            away: options.away,
            full_repaint: options.full_repaint,
            mouse: options.mouse,
            keep_awake: file.keep_awake != Some(false),
            whats_new: file.whats_new != Some(false),
            update_check: file.update_check != Some(false),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Setting {
    Theme,
    Meter,
    Progress,
    Repaint,
    CopySelection,
    Transcript,
    Instant,
    Notifications,
    Daw,
    Answer,
    Mouse,
    Awake,
    News,
    Updates,
    Model,
    Effort,
    Voice,
    Audio,
}

use Setting::*;

struct Row {
    setting: Setting,
    group: &'static str,
    label: &'static str,
    find: &'static str,
    help: &'static str,
}
const fn row(setting: Setting, group: &'static str, label: &'static str, find: &'static str, help: &'static str) -> Row {
    Row { setting, group, label, find, help }
}

const ROWS: &[Row] = &[
    row(
        Theme,
        "Appearance",
        "Theme",
        "color colour dark light contrast colorblind system",
        "System follows your terminal. Color blind improves red-green contrast.",
    ),
    row(
        Meter,
        "Appearance",
        "Context meter",
        "contextMeter usage tokens",
        "Show how full the model's context is. Auto shows it from half full.",
    ),
    row(
        Progress,
        "Appearance",
        "Progress line",
        "progressLine work time activity",
        "Show time and activity during long gaps between replies.",
    ),
    row(
        Repaint,
        "Appearance",
        "Full repaint",
        "fullRepaint flicker display",
        "Turn on if screen updates leave stray text. Auto follows the terminal.",
    ),
    row(
        CopySelection,
        "Conversation",
        "Copy on select",
        "copyOnSelect clipboard drag",
        "Copy when you release the mouse. Turn off to copy with a right-click.",
    ),
    row(
        Transcript,
        "Conversation",
        "Transcript on quit",
        "transcriptOnQuit exit history scrollback",
        "Print the conversation into terminal scrollback when you quit.",
    ),
    row(
        Instant,
        "Conversation",
        "Instant phrases",
        "instantPhrases commands",
        "Run simple requests like “tempo 124” directly. Turn off to send them to the model.",
    ),
    row(
        Notifications,
        "Notifications",
        "Desktop alerts",
        "notifications bell",
        "Get a notification when you're away and Kumi finishes or needs you.",
    ),
    row(
        Daw,
        "Notifications",
        "DAW status bar",
        "liveStatusBar",
        "Show a line in your DAW when Kumi finishes or needs you while you're away.",
    ),
    row(
        Answer,
        "Notifications",
        "Auto-answer after",
        "answerAfter timer timeout choices",
        "Choose the suggested answer while you're away. Off waits for you.",
    ),
    row(
        Mouse,
        "On next start",
        "Mouse controls",
        "mouse scroll wheel",
        "Handle clicks and scrolling in Kumi. Off leaves them to your terminal.",
    ),
    row(Awake, "On next start", "Keep awake", "keepAwake sleep", "Prevent the computer from sleeping while Kumi works."),
    row(News, "On next start", "What's new", "whatsNew changelog", "Show release notes after an update. You can always open /changelog."),
    row(
        Updates,
        "On next start",
        "Check for updates",
        "updateCheck versions",
        "Check for a newer Kumi on startup. /update still works when this is off.",
    ),
    row(
        Model,
        "Models and voice",
        "Conversation model",
        "provider fallback login",
        "Choose the model that answers you, sign in or set a fallback.",
    ),
    row(
        Effort,
        "Models and voice",
        "Reasoning effort",
        "thinking",
        "Choose how much work the model puts into an answer, if it offers a choice.",
    ),
    row(
        Voice,
        "Models and voice",
        "Voice input",
        "microphone language dictation",
        "Choose a microphone, language or how to send dictated messages.",
    ),
    row(
        Audio,
        "Models and voice",
        "Audio models",
        "mirelo transcription generation",
        "Configure audio generation and transcription separately from the conversation model.",
    ),
];

impl Setting {
    fn available(self, app: &TuiApp) -> bool {
        match self {
            Daw => app.can().daw_message,
            Model | Effort => app.can().models,
            Voice => app.0.voice.is_some(),
            Audio => app.can().audio_models,
            _ => true,
        }
    }

    fn opens(self) -> bool {
        matches!(self, Model | Effort | Voice | Audio)
    }

    fn value(self, app: &TuiApp) -> String {
        let p = app.0.preferences.get();
        let on = |enabled| if enabled { "On" } else { "Off" };
        match self {
            Theme => match p.theme.map(|t| t.name) {
                Some("dark") => "Dark",
                Some("light") => "Light",
                Some("colorblind") => "Color blind",
                _ => "System",
            },
            Meter => match p.context_meter {
                ContextMeter::Auto => "Auto",
                ContextMeter::Always => "Always",
                ContextMeter::Off => "Off",
            },
            Progress => on(p.progress_line),
            Repaint => p.full_repaint.map(on).unwrap_or("Auto"),
            CopySelection => on(p.copy_on_select),
            Transcript => on(p.transcript_on_quit),
            Instant => on(p.instant),
            Notifications => on(p.away.notifications),
            Daw => on(p.away.live_status_bar),
            Answer => match p.away.answer_after {
                0 => "Off",
                seconds if seconds % 60 == 0 => return format!("{} min", seconds / 60),
                seconds => return format!("{seconds} s"),
            },
            Mouse => on(p.mouse),
            Awake => on(p.keep_awake),
            News => on(p.whats_new),
            Updates => on(p.update_check),
            Model => {
                let current = app.models().unwrap().current();
                let name = current.name.or(current.model).unwrap_or_else(|| "Choose".into());
                return alerts::one_line(&app.clean(&name, 100), 100);
            }
            Effort => app.models().unwrap().current().effort.map(|e| e.as_str()).unwrap_or("Default"),
            Voice | Audio => "Configure",
        }
        .to_string()
    }

    /// Cycle in either direction. Omit default values, just as the other settings writers do.
    fn change(self, p: &mut Preferences, forward: bool, initial_delay: u32) -> (&'static str, Option<Value>) {
        fn cycle<T: Copy + PartialEq>(choices: &[T], current: T, forward: bool) -> T {
            let at = choices.iter().position(|&v| v == current).unwrap_or(0);
            choices[(at + if forward { 1 } else { choices.len() - 1 }) % choices.len()]
        }
        let toggle = |v: &mut bool, off: Value| {
            *v = !*v;
            (!*v).then_some(off)
        };
        match self {
            Theme => {
                let name = cycle(&["system", "dark", "light", "colorblind"], p.theme.map_or("system", |t| t.name), forward);
                p.theme = style::THEMES.iter().copied().find(|t| t.name == name);
                ("theme", p.theme.map(|t| json!(t.name)))
            }
            Meter => {
                use ContextMeter::*;
                p.context_meter = cycle(&[Auto, Always, Off], p.context_meter, forward);
                (
                    "contextMeter",
                    match p.context_meter {
                        Auto => None,
                        Always => Some(json!("always")),
                        Off => Some(json!("off")),
                    },
                )
            }
            Progress => ("progressLine", toggle(&mut p.progress_line, json!(false))),
            Repaint => {
                p.full_repaint = cycle(&[None, Some(true), Some(false)], p.full_repaint, forward);
                ("fullRepaint", p.full_repaint.map(Value::Bool))
            }
            CopySelection => ("copyOnSelect", toggle(&mut p.copy_on_select, json!(false))),
            Transcript => ("transcriptOnQuit", toggle(&mut p.transcript_on_quit, json!(false))),
            Instant => ("instantPhrases", toggle(&mut p.instant, json!(false))),
            Notifications => ("notifications", toggle(&mut p.away.notifications, json!("off"))),
            Daw => ("liveStatusBar", toggle(&mut p.away.live_status_bar, json!(false))),
            Answer => {
                let mut times = vec![0, 30, 60, 120, 300, initial_delay];
                times.sort_unstable();
                times.dedup();
                p.away.answer_after = cycle(&times, p.away.answer_after, forward);
                ("answerAfter", (p.away.answer_after != AwaySettings::default().answer_after).then(|| json!(p.away.answer_after)))
            }
            Mouse => ("mouse", toggle(&mut p.mouse, json!("off"))),
            Awake => ("keepAwake", toggle(&mut p.keep_awake, json!(false))),
            News => ("whatsNew", toggle(&mut p.whats_new, json!(false))),
            Updates => ("updateCheck", toggle(&mut p.update_check, json!(false))),
            Model | Effort | Voice | Audio => unreachable!("opens its own picker"),
        }
    }
}

pub(super) struct SettingsPanel {
    filter: String,
    last_match: Option<Setting>,
    at: usize,
    page: usize,
    feedback: Option<(String, bool)>,
}

impl TuiApp {
    pub(super) fn open_settings(&self, filter: &str) -> bool {
        if self.0.voice.as_ref().is_some_and(|voice| voice.active()) {
            self.toast("Finish dictation before opening settings", NoticeTone::Info);
            return false;
        }
        self.0.tabs.leave();
        self.0.state.borrow_mut().tree_cursor = None;
        let filter = alerts::one_line(&self.clean(filter, 80), 80);
        self.open_overlay(SettingsPanel { filter, last_match: None, at: 0, page: 6, feedback: None });
        true
    }

    /// A picker replaces the loading message. Closing it returns to the same setting and filter.
    fn settings_picker(&self, row: &'static Row) {
        let cancel = Signal::new();
        let loading = Rc::new(RefCell::new(Opening { label: row.label, cancel: cancel.clone() }));
        self.0.state.borrow_mut().overlays.push(loading.clone());
        self.task(move |app| async move {
            let open = async {
                match row.setting {
                    Model => app.open_models().await,
                    Effort => app.open_effort().await,
                    Audio => app.open_audio().await,
                    Voice => {
                        app.open_voice(None);
                        Ok(())
                    }
                    _ => unreachable!(),
                }
            };
            let result = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Ok(()),
                result = open => result,
            };
            // A model without an effort control has no picker to show.
            if app.0.state.borrow_mut().overlays.remove(&loading) {
                let top = app.0.state.borrow().overlays.top();
                if let Some(top) = top {
                    if let Some(panel) = top.borrow_mut().downcast_mut::<SettingsPanel>() {
                        panel.feedback = Some(match &result {
                            Ok(()) => ("No choices are available for this model.".into(), false),
                            Err(error) => (app.clean(&error.message(), 160), true),
                        });
                    }
                }
                app.0.scheduler.request();
            }
            result
        });
    }
}

struct Opening {
    label: &'static str,
    cancel: Signal,
}

impl Overlay<TuiApp> for Opening {
    fn handle(&mut self, app: &TuiApp, event: InputEvent) -> Handled {
        if app.actions(Scope::List, &event).contains(&"list.close") {
            Handled::Close
        } else {
            Handled::Kept
        }
    }
    fn draw(&mut self, app: &TuiApp, screen: &mut Screen, area: Area) -> Option<Cursor> {
        let lines = [Line::new(self.label, st::TITLE), Line::new("Loading…", st::DIM)];
        app.draw_lines(screen, area.box_top, panel_width(72, area.boxed), &lines, None)
    }
    fn hint(&self, app: &TuiApp) -> String {
        app.keys_hint(&[(&["list.close"], "to cancel")])
    }
    fn closed(&mut self, _: &TuiApp) {
        self.cancel.cancel();
    }
}

impl SettingsPanel {
    fn rows(&self, app: &TuiApp) -> Vec<&'static Row> {
        let filter = self.filter.to_lowercase();
        // Direct matches come first. Keep description matches too so that widening a search
        // never drops an item just because another word now also matches a setting's name.
        let mut matches = Vec::new();
        let mut descriptions = Vec::new();
        for row in ROWS.iter().filter(|row| row.setting.available(app)) {
            if filter.is_empty() {
                matches.push(row);
                continue;
            }
            let words = format!("{} {} {}", row.group, row.label, row.find).to_lowercase();
            if filter.split_whitespace().all(|word| words.contains(word)) {
                matches.push(row);
            } else {
                let help = row.help.to_lowercase();
                if filter.split_whitespace().all(|word| words.contains(word) || help.contains(word)) {
                    descriptions.push(row);
                }
            }
        }
        matches.extend(descriptions);
        matches
    }
    fn navigate(&mut self, app: &TuiApp, amount: i32) {
        self.at = self.at.saturating_add_signed(amount as isize).min(self.rows(app).len().saturating_sub(1));
        self.feedback = None;
    }
    fn change(&mut self, app: &TuiApp, forward: bool) {
        let window = app.0.tty.size();
        if window.columns < 24 || window.rows < 8 {
            return;
        }
        let Some(&row) = self.rows(app).get(self.at) else { return };
        self.feedback = None;
        if row.setting.opens() {
            if forward {
                app.settings_picker(row);
            }
            return;
        }
        let mut next = app.0.preferences.get();
        let (key, value) = row.setting.change(&mut next, forward, app.0.options.away.answer_after);
        let saved = if let Some(file) = app.0.options.settings_file.as_deref() {
            if let Err(error) = crate::config::write_preference(file, key, value) {
                let message = safe_error_message(Some(&error.message()), &app.0.state.borrow().secrets);
                self.feedback = Some((format!("Couldn't save · {message}"), true));
                return;
            }
            if matches!(row.setting, Mouse | Awake | News | Updates) {
                "Saved for next start"
            } else {
                "Saved"
            }
        } else {
            "This session"
        };
        app.0.preferences.set(next);
        match row.setting {
            Theme => app.switch_theme(next.theme.unwrap_or(app.0.system_theme.get())),
            Repaint => app.0.renderer.borrow_mut().set_full_repaint(next.full_repaint.unwrap_or(app.0.profile.repaint)),
            _ => {}
        }
        self.feedback = Some((saved.into(), false));
    }

    fn edit_filter(&mut self, app: &TuiApp, value: String) {
        // When widening or clearing a search, keep the setting the producer was adjusting.
        if let Some(row) = self.rows(app).get(self.at) {
            self.last_match = Some(row.setting);
        }
        let widening = self.filter.starts_with(&value);
        self.filter = value;
        self.at = if widening { self.rows(app).iter().position(|row| self.last_match == Some(row.setting)).unwrap_or(0) } else { 0 };
        self.feedback = None;
    }
}

impl Overlay<TuiApp> for SettingsPanel {
    fn handle(&mut self, app: &TuiApp, event: InputEvent) -> Handled {
        for id in app.actions(Scope::List, &event) {
            match id {
                "list.close" if self.filter.is_empty() => return Handled::Close,
                "list.close" | "list.clear" => self.edit_filter(app, String::new()),
                "list.up" => self.navigate(app, -1),
                "list.down" => self.navigate(app, 1),
                "list.first" => self.navigate(app, i32::MIN),
                "list.last" => self.navigate(app, i32::MAX),
                "list.page-up" => self.navigate(app, -(self.page as i32)),
                "list.page-down" => self.navigate(app, self.page as i32),
                "list.erase" => {
                    let mut parts = graphemes(&self.filter);
                    parts.pop();
                    self.edit_filter(app, parts.concat());
                }
                "list.choose" | "settings.next" => self.change(app, true),
                "settings.previous" => self.change(app, false),
                _ => continue,
            }
            return Handled::Kept;
        }
        match event {
            InputEvent::Text { text } if text == " " && self.filter.is_empty() => self.change(app, true),
            InputEvent::Text { text } | InputEvent::Paste { text } => {
                // Redact the entire paste before limiting the displayed query.
                let words = format!("{}{text}", self.filter);
                self.edit_filter(app, app.clean(&words, 80).replace(['\n', '\r', '\t'], " "));
            }
            _ => {}
        }
        Handled::Kept
    }
    fn scroll(&mut self, app: &TuiApp, rows: i32) -> bool {
        self.navigate(app, rows);
        true
    }
    fn hint(&self, app: &TuiApp) -> String {
        let exit = if self.filter.is_empty() { "close" } else { "clear" };
        let Some(&row) = self.rows(app).get(self.at) else {
            return app.keys_hint(&[(&["list.close"], exit)]);
        };
        let action = if row.setting.opens() { "open" } else { "change" };
        let room = app.input_width();
        if action == "change" {
            let hint = app.0.keymap.hint_written(&[
                (&["list.up", "list.down"], "", "move"),
                (&["settings.previous", "settings.next", "list.choose"], "←→ or enter", "to change"),
                (&["list.close"], "", exit),
            ]);
            if text_width(&hint) <= room {
                return hint;
            }
            let arrows = app.keys_hint(&[
                (&["list.up", "list.down"], "move"),
                (&["settings.previous", "settings.next"], "change"),
                (&["list.close"], exit),
            ]);
            if text_width(&arrows) <= room && app.0.keymap.key("settings.next").is_some() {
                return arrows;
            }
        }
        let medium = app.keys_hint(&[(&["list.up", "list.down"], "move"), (&["list.choose"], action), (&["list.close"], exit)]);
        if text_width(&medium) <= room {
            return medium;
        }
        let short = app.keys_hint(&[(&["list.choose"], action), (&["list.close"], exit)]);
        if text_width(&short) <= room {
            return short;
        }
        if !row.setting.opens() && app.0.keymap.key("settings.next").is_some() {
            let arrows = app.keys_hint(&[(&["settings.previous", "settings.next"], "set"), (&["list.close"], exit)]);
            if text_width(&arrows) <= room {
                return arrows;
            }
        }
        let choose = app.keys_hint(&[(&["list.choose"], action)]);
        if !choose.is_empty() && text_width(&choose) <= room {
            choose
        } else {
            app.keys_hint(&[(&["list.close"], exit)])
        }
    }

    fn draw(&mut self, app: &TuiApp, screen: &mut Screen, area: Area) -> Option<Cursor> {
        // A picker opened from here draws in the same space.
        if app.0.state.borrow().overlays.all().len() > 1 {
            return None;
        }
        let width = panel_width(72, area.boxed);
        let inner = (width - 4).max(1);
        let room = (area.box_top - 4).max(1) as usize;
        let rows = self.rows(app);
        self.at = self.at.min(rows.len().saturating_sub(1));
        let mut title = Line::new("Settings", st::TITLE);
        let count = format!("{}/{}", if rows.is_empty() { 0 } else { self.at + 1 }, rows.len());
        let search = if self.filter.is_empty() {
            if inner >= 38 {
                format!("type to filter · {count}")
            } else {
                count
            }
        } else {
            format!("{} · {count}", truncate_left(&self.filter, (inner - 13 - text_width(&count)).max(4)))
        };
        title.right = Some(sp(search, if self.filter.is_empty() { st::FAINT } else { st::BRIGHT }));
        if room < 4 {
            if let Some((message, failed)) = &self.feedback {
                let message = match message.as_str() {
                    "Saved for next start" if inner < 31 => "Next start",
                    "This session" if inner < 23 => "Session",
                    text => text,
                };
                title.right = Some(if *failed { sp("Save failed", st::WARN) } else { sp(message, st::ACCENT) });
            }
        }
        let mut lines = vec![title];
        let Some(current) = rows.get(self.at) else {
            lines.push(Line::new(if inner < 20 { "No matches" } else { "No matching settings" }, st::DIM));
            lines.push(Line::new(app.keys_hint(&[(&["list.close"], "clears the filter")]), st::TEXT));
            return app.draw_lines(screen, area.box_top, width, &lines, None);
        };
        // Reserve a steady space for the explanation so moving by one never shifts the entire frame.
        let help_rows = if room < 4 {
            0
        } else if inner < 40 && room >= 8 {
            3
        } else if room < 6 {
            1
        } else {
            2
        };
        let gap = usize::from(room >= 8);
        let available = room.saturating_sub(1 + help_rows + gap).clamp(1, 23);
        let mut choices = Vec::new();
        let mut group = "";
        let mut selected = 0;
        for (i, row) in rows.iter().enumerate() {
            if available >= 5 && group != row.group {
                group = row.group;
                choices.push((Line::new(group, st::LABEL), None));
            }
            let chosen = i == self.at;
            if chosen {
                selected = choices.len();
            }
            let mark = if chosen { "› " } else { "  " };
            let mut line = Line::new(format!("{mark}{}", row.label), if chosen { st::ACCENT } else { st::TEXT });
            line.band = chosen;
            let value = row.setting.value(app);
            let value_room = if inner < 32 && !row.setting.opens() { inner - 2 - (inner / 2).min(12) } else { inner / 2 - 4 };
            let short = truncate(&value, value_room.max(4));
            let shown = if row.setting.opens() {
                format!("{short} ›")
            } else if chosen && inner >= 32 {
                format!("‹ {short} ›")
            } else {
                short
            };
            line.right = Some(sp(shown, if chosen { st::BRIGHT } else { st::DIM }));
            choices.push((line, Some(i)));
        }
        let first = selected.saturating_sub(available / 2).min(choices.len().saturating_sub(available));
        let mut hits = Vec::new();
        for (line, index) in choices.into_iter().skip(first).take(available) {
            if let Some(index) = index {
                hits.push((lines.len(), index, rows[index].setting));
            }
            lines.push(line);
        }
        self.page = hits.len().saturating_sub(1).max(1);
        if gap > 0 {
            lines.push(Line::new("", st::FAINT));
        }
        let before = lines.len();
        let (message, style) = match &self.feedback {
            Some((text, true)) => (text.clone(), st::WARN),
            Some((text, false)) => (format!("{text} · {}", current.help), st::ACCENT),
            None => (current.help.into(), st::DIM),
        };
        say(&mut lines, &message, style, inner);
        if lines.len() > before + help_rows && help_rows > 0 {
            let last = &mut lines[before + help_rows - 1];
            last.text = format!("{}…", truncate(&last.text, inner - 1).trim_end_matches('…'));
        }
        lines.resize_with(before + help_rows, || Line::new("", st::FAINT));
        let cursor = app.draw_lines(screen, area.box_top, width, &lines, None);
        for (line, at, setting) in hits {
            app.panel_hit(area.box_top, width, lines.len(), line, move |app| {
                let top = app.0.state.borrow().overlays.top();
                let Some(top) = top else { return };
                let mut top = top.borrow_mut();
                if let Some(panel) = top.downcast_mut::<SettingsPanel>() {
                    if panel.rows(&app).get(at).is_some_and(|row| row.setting == setting) {
                        panel.at = at;
                        panel.change(&app, true);
                    }
                }
            });
        }
        cursor
    }
}
