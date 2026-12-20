//! ctrl+o: the conversation in detail, as the session gives it for the full export, with search, jumps between
//! requests, the terminal's scrollback and the producer's editor.
#[path = "../support/tui_app.rs"]
mod support;
use futures::FutureExt;
use kumi_agent::core::contracts::{ConversationToExport, KernelCheckpoint, SavedConversation};
use serde_json::json;
use std::{cell::RefCell, path::PathBuf, rc::Rc};
use support::*;
macro_rules! case {
    ($name:ident,$body:expr) => {
        #[tokio::test(flavor = "current_thread")]
        async fn $name() {
            tokio::task::LocalSet::new().run_until($body).await;
        }
    };
}

const CTRL_O: &str = "\x0f";

/// Two requests and their answers, as the session gives them to export.
fn conversation() -> ConversationToExport {
    let said = |role: &str, text: &str| json!({"role": role, "content": [{"type": "text", "text": text}]});
    let messages = vec![
        said("user", "make the bass wider"),
        said("assistant", "The bass is wider, and its low end stays centred."),
        said("user", "and the pad"),
        said("assistant", "The pad sits back now."),
    ];
    ConversationToExport {
        id: "k3x9a1b2".into(),
        title: "make the bass wider".into(),
        set: Some("Night Drive".into()),
        created: 1_760_000_000_000,
        conversation: SavedConversation {
            saved_at: 1_760_000_100_000,
            checkpoint: KernelCheckpoint { version: 1, messages, origin: None, tools: None },
            changes: None,
            first: Some("make the bass wider".into()),
            turns: Some(2),
        },
        words: ("Live", "Set"),
    }
}

async fn opened(h: &Harness) {
    *h.control.export.borrow_mut() = Some(conversation());
    h.type_text(CTRL_O).await;
    h.wait_for("The pad sits back now.").await;
}

case!(ctrl_o_shows_the_conversation_in_detail_and_q_esc_or_ctrl_o_closes_it, async {
    let h = Harness::new(120, 36);
    h.start().await;
    h.connect();
    for close in ["q", "\x1b", CTRL_O] {
        opened(&h).await;
        h.has("make the bass wider");
        h.has("/ search · { } requests · [ scrollback · v editor · q closes");
        h.type_text(close).await;
        delay(30).await;
        assert!(!has(&h.screen(), "The pad sits back now."), "{close:?} closes it:\n{}", h.screen().join("\n"));
    }
    h.close().await;
});

case!(a_search_counts_its_matches_and_braces_go_from_request_to_request, async {
    let h = Harness::new(120, 36);
    h.start().await;
    h.connect();
    opened(&h).await;
    h.type_text("/pad").await;
    h.has("search: pad · 1 of 2");
    h.type_text("\r").await;
    h.has("n N matches · / searches again · { } requests · q closes");
    h.type_text("n").await;
    h.has("search: pad · 2 of 2");
    h.type_text("N").await;
    h.has("search: pad · 1 of 2");
    // Esc in the search drops it; the next Esc closes the view.
    h.type_text("/zzz").await;
    h.has("search: zzz · no match");
    h.type_text("\x1b").await;
    delay(30).await;
    assert!(!has(&h.screen(), "search:"));
    h.has("The pad sits back now.");
    h.close().await;
});

case!(a_bracket_prints_the_details_into_the_scrollback_until_a_key, async {
    let h = Harness::new(120, 36);
    h.start().await;
    h.connect();
    opened(&h).await;
    let before = h.output.text.borrow().len();
    h.type_text("[").await;
    delay(30).await;
    let printed = h.output.text.borrow()[before..].to_string();
    let left = printed.find("\x1b[?1049l").expect("the screen given back");
    assert!(printed[left..].contains("make the bass wider") && printed.contains("— Any key goes back to Kumi —"), "{printed:?}");
    // The key that brings Kumi back is the wait's: an arrow's bytes don't reach the box or the view.
    h.type_text("\x1b[A").await;
    delay(80).await;
    let back = h.output.text.borrow()[before..].to_string();
    assert!(back.rfind("\x1b[?1049h").is_some_and(|at| at > left), "the screen taken back");
    h.has("The pad sits back now.");
    h.close().await;
});

case!(v_opens_the_full_export_in_the_editor_and_its_file_stays_until_kumi_quits, async {
    let seen = Rc::new(RefCell::new(Vec::<(PathBuf, String)>::new()));
    let h = Harness::with(120, 36, Rc::new(Control::default()), |o| {
        o.editor = Some("fake-editor".into());
        let seen = seen.clone();
        o.run_editor = Some(Rc::new(move |path: PathBuf| {
            let seen = seen.clone();
            async move {
                seen.borrow_mut().push((path.clone(), std::fs::read_to_string(&path)?));
                Ok(2)
            }
            .boxed_local()
        }));
    });
    h.start().await;
    h.connect();
    h.type_text("check the mix\r").await;
    h.emit(json!({"type":"state","state":"running"}));
    h.emit(json!({"type":"text","text":"The snare is clipping."}));
    opened(&h).await;
    h.wait_for("The snare is clipping.").await;
    h.type_text("v").await;
    h.wait_for("Editor exited with code 2").await;
    let (path, text) = seen.borrow().first().cloned().expect("the editor ran");
    assert!(text.contains("## You") && text.contains("make the bass wider"), "{text}");
    assert!(text.contains("## Under way") && text.contains("The snare is clipping."), "{text}");
    assert!(path.exists(), "the file stays while Kumi runs");
    h.close().await;
    assert!(!path.exists(), "and goes when it quits");
});

case!(the_turn_under_way_shows_its_steps_under_the_saved_part, async {
    let h = Harness::new(120, 36);
    h.start().await;
    h.connect();
    h.type_text("look at the drums\r").await;
    h.emit(json!({"type":"state","state":"running"}));
    h.emit(json!({"type":"tool-start","id":"t1","name":"live_discover"}));
    *h.control.export.borrow_mut() = Some(conversation());
    h.type_text(CTRL_O).await;
    h.wait_for("Under way").await;
    let lines = h.screen();
    let under = lines.iter().position(|line| line.contains("Under way")).unwrap();
    assert!(lines[under + 1].contains("▸ "), "{}", lines.join("\n"));
    h.close().await;
});

case!(details_follow_public_progress_until_scrolled_or_searched_and_refresh_on_idle, async {
    let h = Harness::with(90, 16, Rc::new(Control::default()), |o| {
        o.redact = Some(Rc::new(|| {
            let redact: Rc<dyn Fn(&str) -> String> = Rc::new(|text| text.replace("Private Kit", "[redacted]"));
            async move { redact }.boxed_local()
        }));
    });
    h.start().await;
    h.connect();
    let mut saved = conversation();
    for n in 1..=20 {
        saved
            .conversation
            .checkpoint
            .messages
            .push(json!({"role":"user","content":[{"type":"text","text":format!("Earlier request {n}")}]}));
    }
    *h.control.export.borrow_mut() = Some(saved.clone());
    h.type_text("look at Private Kit\r").await;
    h.emit(json!({"type":"state","state":"running"}));
    h.type_text(CTRL_O).await;
    h.wait_for("Under way · look at [redacted]").await;
    h.emit(json!({"type":"text","text":"Found the drum bus."}));
    h.emit(json!({"type":"tool-start","id":"t1","name":"live_discover"}));
    h.emit(json!({"type":"doing","text":"checking Private Kit"}));
    h.wait_for("checking [redacted]").await;
    let lines = h.screen();
    assert!(!has(&lines, "Private Kit"));
    let update = lines.iter().position(|line| line.contains("Found the drum bus.")).unwrap();
    assert!(lines[update + 1].contains("checking [redacted]"), "{}", lines.join("\n"));
    h.type_text("\x1b[H").await;
    h.wait_for("make the bass wider").await;
    h.emit(json!({"type":"tool-end","id":"t1","name":"live_discover","isError":false,"elapsedMs":900}));
    h.emit(json!({"type":"tool-start","id":"t2","name":"live_discover"}));
    h.emit(json!({"type":"doing","text":"checking the returns"}));
    h.has("make the bass wider");
    h.has("follow live");
    h.type_text("/pad").await;
    h.wait_for("search: pad · 1 of 2").await;
    h.type_text("\r").await;
    h.type_text("n").await;
    h.wait_for("search: pad · 2 of 2").await;
    h.emit(json!({"type":"doing","text":"checking the pads"}));
    h.wait_for("search: pad · 2 of 3").await;
    h.has("The pad sits back now.");
    h.type_text("/").await;
    h.escape().await;
    h.type_text("\x1b[F").await;
    h.wait_for("checking the pads").await;
    h.emit(json!({"type":"doing","text":"checking the kick"}));
    h.wait_for("checking the kick").await;
    h.emit(json!({"type":"steer","text":"also check Private Kit"}));
    h.wait_for("also check [redacted]").await;
    h.has("Found the drum bus.");
    h.has("checking the kick");
    assert_eq!(h.calls().iter().filter(|s| s.as_str() == "export").count(), 1);
    saved.conversation.checkpoint.messages.push(json!({"role":"assistant","content":[{"type":"text","text":"The returns are quiet."}]}));
    *h.control.export.borrow_mut() = Some(saved);
    h.emit(json!({"type":"turn-complete","result":{"stopReason":"completed"},"elapsedMs":3000}));
    h.emit(json!({"type":"state","state":"idle"}));
    h.wait_for("The returns are quiet.").await;
    assert!(!has(&h.screen(), "Under way"));
    h.close().await;
});

case!(what_the_view_covers_cant_be_clicked_through_it, async {
    // At 80 columns the drawer sits under the conversation, NOW's undo in it; the view covers both.
    let h = Harness::new(80, 30);
    h.start().await;
    h.connect();
    h.emit(json!({"type":"change","change":{"id":"c1","family":"mixer","title":"Bass width 100% → 140%","state":"applied","at":1}}));
    let lines = h.screen();
    let row = lines.iter().position(|line| framed(line).ends_with("undo")).expect("NOW's undo");
    let column = lines[row][..lines[row].rfind("undo").unwrap()].chars().count();
    opened(&h).await;
    h.type_text(&format!("\x1b[<0;{};{}M\x1b[<0;{};{}m", column + 1, row + 1, column + 1, row + 1)).await;
    delay(30).await;
    assert!(!h.calls().iter().any(|call| call.starts_with("undo")), "a click through the view: {:?}", h.calls());
    h.has("The pad sits back now.");
    h.close().await;
});

case!(an_answer_given_while_kumi_ran_shows_its_time_and_cost_under_it, async {
    let h = Harness::new(120, 36);
    h.start().await;
    h.connect();
    h.type_text("and the pad\r").await;
    h.emit(json!({"type":"state","state":"running"}));
    h.emit(json!({"type":"text","text":"The pad sits back now."}));
    h.emit(json!({"type":"turn-complete","result":{"stopReason":"completed"},"elapsedMs":900}));
    h.emit(json!({"type":"state","state":"idle"}));
    opened(&h).await;
    let lines = h.screen();
    let answer = lines.iter().rposition(|line| line.contains("The pad sits back now.")).unwrap();
    let under = &lines[answer + 1];
    let clock = under.split_whitespace().any(|word| word.len() == 5 && word.as_bytes()[2] == b':');
    assert!(under.contains("0.9") && clock, "its time and when it started:\n{}", lines.join("\n"));
    // The answer from before this run of Kumi has no line under it.
    let older = lines.iter().position(|line| line.contains("The bass is wider")).unwrap();
    assert!(lines[older + 1].trim().is_empty() || !lines[older + 1].contains("0.9"), "{}", lines.join("\n"));
    h.close().await;
});
