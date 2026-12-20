//! A theme that follows the terminal (`system`, the setting's default): light on a light background, dark on a dark
//! one or one not known, and turning as the terminal says its colours changed. A theme the producer chose stays.
#[path = "../support/tui_app.rs"]
mod support;
use kumi::tui::alerts::TerminalProfile;
use kumi::tui::style::{Theme, DARK, LIGHT};
use std::rc::Rc;
use support::*;
macro_rules! case {
    ($name:ident,$body:expr) => {
        #[tokio::test(flavor = "current_thread")]
        async fn $name() {
            tokio::task::LocalSet::new().run_until($body).await;
        }
    };
}

/// The app on a terminal whose background is `background`, in `theme` (None: the terminal's).
async fn on(background: Option<[u8; 3]>, theme: Option<&'static Theme>) -> Harness {
    let h = Harness::with(120, 36, Rc::new(Control::default()), move |o| {
        o.terminal = Some(TerminalProfile { background, ..TerminalProfile::quiet() });
        o.theme = theme;
    });
    h.start().await;
    h.connect();
    h
}

/// The ground under the header's "Kumi", as the terminal shows it.
fn ground_of(h: &Harness) -> String {
    h.styles_of("Kumi")[0].split('|').nth(1).unwrap().to_string()
}

fn ground(theme: &Theme) -> String {
    theme.ground.map(|c| c.to_string()).join(",")
}

/// OSC 11's question, as Kumi asks the terminal its background.
const ASKED: &str = "\x1b]11;?\x1b\\";

case!(a_theme_that_follows_the_terminal_is_light_on_a_light_one_and_turns_as_its_background_does, async {
    let h = on(Some([0xfa, 0xfa, 0xfa]), None).await;
    assert_eq!(ground_of(&h), ground(&LIGHT));
    // The terminal says its look turned dark (mode 2031's report): its background is asked for, and that decides, as
    // the report can be the system's light or dark rather than the terminal's colours.
    let before = h.output.text.borrow().matches(ASKED).count();
    h.type_text("\x1b[?997;1n").await;
    assert_eq!(h.output.text.borrow().matches(ASKED).count(), before + 1, "the background asked for");
    assert_eq!(ground_of(&h), ground(&LIGHT), "nothing switched on the report alone");
    h.type_text("\x1b]11;rgb:1e1e/1e1e/1e1e\x07").await;
    assert_eq!(ground_of(&h), ground(&DARK));
    // A report of light over a background still dark (one dark theme, the system turned light): it stays dark.
    h.type_text("\x1b[?997;2n").await;
    h.type_text("\x1b]11;rgb:1e1e/1e1e/1e1e\x07").await;
    assert_eq!(ground_of(&h), ground(&DARK));
    h.type_text("\x1b[?997;2n\x1b]11;rgb:fafa/fafa/fafa\x07").await;
    assert_eq!(ground_of(&h), ground(&LIGHT));
    // None of it typed.
    assert!(!has(&h.screen(), "997") && !has(&h.screen(), "rgb"), "{}", h.screen().join("\n"));
    h.close().await;
    // A dark background, or one not known: dark.
    for background in [Some([0x1e, 0x1e, 0x1e]), None] {
        let h = on(background, None).await;
        assert_eq!(ground_of(&h), ground(&DARK), "{background:?}");
        h.close().await;
    }
});

case!(a_terminal_that_said_no_background_is_taken_at_its_report, async {
    let h = on(None, None).await;
    assert_eq!(ground_of(&h), ground(&DARK));
    h.type_text("\x1b[?997;2n").await;
    assert_eq!(ground_of(&h), ground(&LIGHT));
    assert!(!h.output.text.borrow().contains(ASKED), "it said no background before: none asked for");
    h.close().await;
});

case!(a_picture_open_in_history_is_drawn_and_uploaded_again_in_another_theme, async {
    // On a terminal that shows images: the picture open in HISTORY (and NOW's) goes up again, under new ids.
    let h = Harness::with(120, 36, Rc::new(Control::default()), |o| {
        o.terminal = Some(TerminalProfile::quiet());
        o.graphics = Some(kumi::tui::pictures::Graphics::Kitty);
    });
    h.start().await;
    h.connect();
    let note = |start: f64, pitch: f64, duration: f64| serde_json::json!([start, pitch, duration, 100.0]);
    h.emit(
        serde_json::json!({"type":"change","change":{"id":"c1","family":"clip","title":"Chords · 3 notes moved","state":"applied","at":1,
        "picture":{"kind":"notes","length":8.0,"before":[note(0.,60.,2.),note(2.,62.,2.)],"after":[note(0.,60.,1.),note(1.,67.,1.)]}}}),
    );
    h.type_text("\x1b[Z").await;
    h.type_text("\r").await;
    h.screen();
    // HISTORY's own: a clip's notes are 6 rows tall only there (NOW's and the dock's are shorter), and each upload says
    // its rows once.
    let history_uploads = |h: &Harness| h.output.text.borrow().matches(",r=6,").count();
    let before = history_uploads(&h);
    assert!(before >= 1, "HISTORY's picture went up");
    h.type_text("\x1b[?997;2n").await;
    h.screen();
    assert_eq!(ground_of(&h), ground(&LIGHT));
    // Each taken down, and HISTORY's drawn and uploaded afresh in the new theme's colours.
    assert!(h.output.text.borrow().contains("\x1b_Ga=d,d=I,i=1,"), "taken down");
    assert!(history_uploads(&h) > before, "HISTORY's picture up again: {before} then {}", history_uploads(&h));
    h.close().await;
});

case!(a_theme_the_producer_chose_stays_as_the_terminals_colours_change, async {
    let h = on(Some([0xfa, 0xfa, 0xfa]), Some(&DARK)).await;
    assert_eq!(ground_of(&h), ground(&DARK));
    h.type_text("\x1b[?997;2n").await;
    assert_eq!(ground_of(&h), ground(&DARK));
    h.close().await;
});

case!(settings_keep_the_draft_and_save_only_the_changed_preference, async {
    use serde_json::{json, Value};
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("settings.json");
    let h = Harness::with(120, 36, Rc::new(Control::default()), |o| {
        o.terminal = Some(TerminalProfile { background: Some([250; 3]), ..TerminalProfile::quiet() });
        o.settings_file = Some(file.display().to_string());
        o.away.answer_after = 45;
    });
    h.start().await;
    h.connect();
    h.type_text("a softer snare").await;
    h.type_text("\x1bOQ").await;
    h.wait_for("Theme").await;
    // Another writer updated the file after the panel opened.
    let initial = json!({"model":"local/one","effort":"high","audioModels":{"future":false},"future":[1,2],"answerAfter":45});
    std::fs::write(&file, initial.to_string()).unwrap();
    let saved = || serde_json::from_slice::<Value>(&std::fs::read(&file).unwrap()).unwrap();
    h.type_text("\x1b[C").await;
    assert_eq!(ground_of(&h), ground(&DARK));
    assert_eq!(saved()["theme"], "dark");
    h.type_text("\x1b]11;rgb:1e1e/1e1e/1e1e\x07\x1b[D").await;
    assert_eq!(ground_of(&h), ground(&DARK), "system follows the latest terminal reply");
    assert_eq!(saved(), initial);
    h.type_text("no match").await;
    h.has("No matching settings");
    h.escape().await;
    h.has("Progress line");
    let lines = h.screen();
    let row = lines.iter().position(|line| line.contains("Progress line")).unwrap();
    h.type_text(&click(&lines, row, "Progress line")).await;
    assert_eq!(saved()["progressLine"], false);
    h.type_text("progressLine\r").await;
    assert_eq!(saved(), initial);
    h.type_text("\x15").await;
    h.has("› Progress line");
    // Words from an explanation still find the setting when the producer doesn't know its name.
    h.type_text("stray text").await;
    h.has("› Full repaint");
    h.type_text("\x7f".repeat(8).as_str()).await;
    h.has("› Full repaint");
    h.type_text("no-match").await;
    h.has("No matching settings");
    h.has("esc clear");
    assert!(!has(&h.screen(), "enter change"));
    h.type_text("\x15").await;
    h.has("› Full repaint");
    h.type_text(&format!("\x1b[200~{}private-token\x1b[201~", "x".repeat(68))).await;
    h.has("[redacted]");
    assert!(!has(&h.screen(), "private-toke"));
    h.type_text("\x15answerAfter\x1b[C\x1b[D").await;
    assert_eq!(saved(), initial, "a custom delay stays in the cycle");
    h.type_text("\x15mouse\r").await;
    h.has("Saved for next start");
    assert_eq!(saved()["mouse"], "off");
    h.escape().await;
    h.has("› Mouse controls");
    h.resize(24, 8);
    h.type_text("theme").await;
    h.has("› Theme");
    h.has("System");
    h.has("←→ set · esc clear");
    h.type_text("\x15mouse\r").await;
    h.has("Next start");
    assert_eq!(saved(), initial);
    h.type_text("\x15missing preference").await;
    h.has("No matches");
    h.has("…nce");
    h.has("esc clear");
    h.escape().await;
    h.escape().await;
    h.resize(120, 36);
    h.wait_for("a softer snare").await;
    assert!(!has(&h.screen(), "Settings"));
    h.close().await;
});

case!(a_failed_settings_save_keeps_the_file_and_screen_as_they_were, async {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("settings.json");
    std::fs::write(&file, "{unfinished").unwrap();
    let h = Harness::with(65, 20, Rc::new(Control::default()), |o| {
        o.terminal = Some(TerminalProfile { background: Some([250; 3]), ..TerminalProfile::quiet() });
        o.settings_file = Some(file.display().to_string());
    });
    h.start().await;
    h.connect();
    h.type_text("/settings THEME\r").await;
    h.wait_for("Theme").await;
    assert!(!has(&h.screen(), "Context meter"));
    h.type_text("\r").await;
    h.has("Couldn't save");
    assert_eq!(ground_of(&h), ground(&LIGHT));
    h.escape().await;
    h.escape().await;
    h.type_text("First line\x0asecond line").await;
    h.resize(48, 8);
    h.type_text("\x1bOQ").await;
    h.has("› Theme");
    h.type_text("\r").await;
    h.has("Save failed");
    assert_eq!(std::fs::read_to_string(file).unwrap(), "{unfinished");
    h.close().await;
});
