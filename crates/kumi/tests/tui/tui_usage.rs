//! What the model thinks and what each answer costs: while it thinks, its reasoning's headline (in NOW, "thinking · 31s",
//! and on a step row of its own) until the answer speaks, never in the answer or what /copy takes; the header's
//! context meter from half full (or always, or never); and the quiet line under each finished answer: its time, its
//! changes and its tokens on an API key, or its share of the plan on a subscription.
#[path = "../support/models.rs"]
mod models;
#[path = "../support/tui_app.rs"]
mod support;
use kumi::tui::app::ContextMeter;
use models::FakeModels;
use serde_json::{json, Value};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use support::*;
macro_rules! case {
    ($name:ident,$body:expr) => {
        #[tokio::test(flavor = "current_thread")]
        async fn $name() {
            tokio::task::LocalSet::new().run_until($body).await;
        }
    };
}

/// The catalog's models, `model` chosen, each reading 200k tokens at once.
fn models(model: &str) -> Rc<FakeModels> {
    let models = FakeModels::catalog();
    for list in models.lists.borrow_mut().values_mut() {
        for info in list.iter_mut() {
            info.context = Some(200_000.);
        }
    }
    *models.model.borrow_mut() = Some(model.into());
    models.signed_in.borrow_mut().insert(kumi_ai::providers::ProviderId::parse("anthropic").unwrap());
    models
}

fn usage(input: f64, output: f64) -> Value {
    json!({"type":"usage","inputTokens":input,"outputTokens":output,"cacheReadTokens":0.0,"cacheWriteTokens":0.0})
}

async fn asked(h: &Harness, text: &str) {
    h.type_text(&format!("{text}\r")).await;
    h.emit(json!({"type":"state","state":"running"}));
}

case!(a_long_think_shows_its_headline_in_now_and_on_its_row_until_the_answer_speaks, async {
    let copied = Rc::new(RefCell::new(Vec::<String>::new()));
    let copy = copied.clone();
    let h = Harness::with(120, 36, Rc::new(Control::default()), move |o| {
        o.copy = Some(Rc::new(move |text| {
            copy.borrow_mut().push(text.into());
            true
        }));
    });
    h.start().await;
    h.connect();
    asked(&h, "make the kick punch through the bass").await;
    h.emit(json!({"type":"reasoning","text":"**Weighing kick against bass**\n\nThe sub rings"}));
    h.emit(json!({"type":"reasoning","text":" 60 ms past each hit."}));
    let lines = h.screen();
    // NOW: "thinking" and its time, the headline beneath; the answer's own row says it too, as a step at work.
    assert!(lines.iter().any(|line| line.contains("NOW") && line.contains("● thinking · 0s")), "{}", lines.join("\n"));
    assert_eq!(lines.iter().filter(|line| line.contains("Weighing kick against bass")).count(), 2, "{}", lines.join("\n"));
    assert!(lines.iter().any(|line| line.contains("│") && line.contains("Weighing kick against bass")), "{}", lines.join("\n"));
    assert!(!has(&lines, "The sub rings") && !has(&lines, "**"), "one line, its title, without its Markdown");
    // The answer's first words end it: the headline goes, and it's never part of the answer.
    h.emit(json!({"type":"text","text":"Sidechain the bass to the kick."}));
    assert!(!has(&h.screen(), "Weighing"), "{}", h.screen().join("\n"));
    h.emit(json!({"type":"turn-complete","result":{"stopReason":"completed"},"elapsedMs":3100}));
    h.emit(json!({"type":"state","state":"idle"}));
    h.type_text("/copy\r").await;
    assert_eq!(copied.borrow().last().map(String::as_str), Some("Sidechain the bass to the kick."));
    h.close().await;
});

case!(a_think_after_a_step_has_its_own_headline_and_time, async {
    let h = Harness::new(120, 36);
    h.start().await;
    h.connect();
    asked(&h, "check the low end").await;
    h.emit(json!({"type":"reasoning","text":"**Looking at the Set first**"}));
    h.emit(json!({"type":"tool-start","id":"t1","name":"live_discover"}));
    // A step at work: its own row, not the headline.
    assert!(!has(&h.screen(), "Looking at the Set first"), "{}", h.screen().join("\n"));
    h.emit(json!({"type":"tool-end","id":"t1","name":"live_discover","isError":false,"elapsedMs":300}));
    h.emit(json!({"type":"reasoning","text":"**Checking the sidechain**\n\nThe ratio"}));
    let lines = h.screen();
    assert!(lines.iter().any(|line| line.contains("│ ✓ looked at your Set")), "{}", lines.join("\n"));
    assert!(lines.iter().any(|line| line.contains("│") && line.contains("Checking the sidechain")), "{}", lines.join("\n"));
    assert!(!has(&lines, "Looking at the Set first"), "{}", lines.join("\n"));
    h.close().await;
});

case!(updates_and_the_answer_stay_in_order_even_after_the_steps_fill_the_screen, async {
    let copied = Rc::new(RefCell::new(String::new()));
    let copy = copied.clone();
    let h = Harness::with(76, 16, Rc::new(Control::default()), move |o| {
        o.copy = Some(Rc::new(move |text| {
            *copy.borrow_mut() = text.to_owned();
            true
        }));
    });
    h.start().await;
    h.connect();
    asked(&h, "balance the drums").await;
    h.emit(json!({"type":"text","text":"I'll check the levels."}));
    for id in 0..16 {
        let name = if id % 2 == 0 { "live_discover" } else { "listen" };
        h.emit(json!({"type":"tool-start","id":id.to_string(),"name":name}));
        h.emit(json!({"type":"tool-end","id":id.to_string(),"name":name,"isError":false,"elapsedMs":1000}));
    }
    let before = h.screen();
    assert!(has(&before, "16 steps"), "{}", before.join("\n"));
    h.emit(json!({"type":"text","text":"The **snare** peaks first."}));
    h.has("The snare peaks first.");
    h.emit(json!({"type":"tool-start","id":"last","name":"live_discover"}));
    h.emit(json!({"type":"tool-end","id":"last","name":"live_discover","isError":false,"elapsedMs":220}));
    h.emit(json!({"type":"text","text":"I brought the snare "}));
    h.emit(json!({"type":"text","text":"down 2 dB."}));
    h.emit(json!({"type":"turn-complete","result":{"stopReason":"completed"},"elapsedMs":37000}));
    h.emit(json!({"type":"state","state":"idle"}));
    let lines = h.screen().join("\n");
    let update = lines.find("The snare peaks first.").unwrap();
    let step = lines.rfind("looked at your Set").unwrap();
    let answer = lines.find("I brought the snare down 2 dB.").unwrap();
    assert!(update < step && step < answer && !lines.contains("working"), "{lines}");
    h.type_text("/copy\r").await;
    assert_eq!(&*copied.borrow(), "I brought the snare down 2 dB.");
    // Even calls the screen doesn't list separate the model's replies. A secret held by the
    // streaming redactor across that break stays out of both replies.
    asked(&h, "find the bass").await;
    h.emit(json!({"type":"text","text":"Looking for private-"}));
    h.emit(json!({"type":"tool-start","id":"find","name":"find_tools"}));
    h.emit(json!({"type":"tool-end","id":"find","name":"find_tools","isError":false,"elapsedMs":20}));
    h.emit(json!({"type":"text","text":"token\n\nBass is on track 3."}));
    h.emit(json!({"type":"tool-start","id":"note","name":"remember"}));
    h.emit(json!({"type":"tool-end","id":"note","name":"remember","isError":false,"elapsedMs":20}));
    h.emit(json!({"type":"text","text":"\n"}));
    h.emit(json!({"type":"turn-complete","result":{"stopReason":"completed"},"elapsedMs":2150}));
    h.emit(json!({"type":"state","state":"idle"}));
    h.has("Looking for [redacted]");
    h.has("Bass is on track 3.");
    assert!(!has(&h.screen(), "private-") && !has(&h.screen(), "find_tools"));
    h.type_text("/copy\r").await;
    assert_eq!(&*copied.borrow(), "Bass is on track 3.");
    h.close().await;
});

case!(long_requests_report_the_last_outcome_and_still_running_work_with_remapped_keys, async {
    let ctrl = Rc::new(Control::default());
    ctrl.set("jobs", json!(true));
    ctrl.set("can-background", json!(true));
    let h = Harness::with(120, 26, ctrl, |o| {
        o.keys = Some(Ok(json!({"app.background":"f8", "conversation.details":"f7", "app.stop":"f9"})));
    });
    h.start().await;
    h.connect();
    asked(&h, "check these layers").await;
    h.emit(json!({"type":"tool-start","id":"long","name":"listen"}));
    h.emit(json!({"type":"doing","text":"hearing bar 17"}));
    // Other calls can finish first. NOW should keep following the outstanding step.
    for id in 1..=4 {
        h.emit(json!({"type":"tool-start","id":id.to_string(),"name":"live_discover"}));
        h.emit(json!({"type":"tool-end","id":id.to_string(),"name":"live_discover","isError":false,"elapsedMs":280}));
    }
    h.has("✓ looked at your Set → hearing bar 17");
    h.has("f7 live details · f8 background · f9 to stop");
    let screen = h.screen();
    assert!(screen.iter().any(|row| row.rsplit('│').nth(1).is_some_and(|right| right.contains("hearing bar 17"))), "{}", screen.join("\n"));
    h.emit(json!({"type":"tool-end","id":"long","name":"listen","isError":true,"elapsedMs":5200}));
    h.has("listening failed → waiting for the model");
    h.resize(32, 16);
    h.wait_for("1 failed").await;
    h.resize(120, 26);
    // Reusing a previous call ID must close the new call. A tool handed to a job is still at work.
    h.emit(json!({"type":"tool-start","id":"long","name":"search_web"}));
    h.emit(json!({"type":"job","id":2,"kind":"tool","moved":true,"tool":"search_web","title":"Sound design","state":"running","whenDone":"tell","startedAt":0,"steps":0,"sources":0}));
    h.emit(json!({"type":"tool-end","id":"long","name":"search_web","isError":false,"elapsedMs":100}));
    h.has("moved to job 2 → waiting for the model");
    h.emit(json!({"type":"job","id":2,"kind":"tool","moved":true,"title":"Sound design","state":"failed","whenDone":"tell","startedAt":0,"endedAt":4000,"steps":1,"sources":0,"line":"no results"}));
    h.has("moved to job 2 → waiting for the model");
    assert!(!h.screen().iter().any(|line| line.contains('✓') && line.contains("→ waiting for the model")));
    h.has("1 failed");
    h.emit(json!({"type":"retry","reason":"busy","waitMs":60000}));
    h.has("retrying in");
    assert!(!has(&h.screen(), "waiting for the model"));
    h.resize(32, 16);
    h.wait_for("f9 to stop").await;
    h.type_text("more bass").await;
    h.has("enter now · tab after");
    h.emit(json!({"type":"text","text":"I'll check the source track."}));
    assert!(!has(&h.screen(), "Progress ·"));
    h.close().await;
});

case!(the_context_meter_shows_from_half_full_or_as_set, async {
    for (meter, input, shown) in [
        (ContextMeter::Auto, 81_000., None),
        (ContextMeter::Auto, 165_000., Some("context ▰▰▰▰▰▰▰▰▱▱ 83%")),
        (ContextMeter::Always, 81_000., Some("context ▰▰▰▰▱▱▱▱▱▱ 41%")),
        (ContextMeter::Off, 165_000., None),
    ] {
        let fake = models("anthropic/claude-sonnet-5-5");
        let h = Harness::with(120, 36, Control::with_models(fake.clone()), |o| {
            o.context_meter = meter;
        });
        h.start().await;
        h.connect();
        asked(&h, "tighten the hats").await;
        assert!(!has(&h.screen(), "context"), "nothing before a call");
        h.emit(usage(input, 1_000.));
        let header = h.screen()[0].clone();
        match shown {
            Some(meter) => assert!(header.contains(meter), "{meter:?} in {header:?}"),
            None => assert!(!header.contains("context"), "{header:?}"),
        }
        // Past 80%, in the warning colour; below it, dim.
        if let Some(meter) = shown {
            let [r, g, b] = if input > 160_000. { kumi::tui::style::palette::WARN } else { kumi::tui::style::palette::DIM };
            let percent = &meter[meter.len() - 3..];
            assert!(h.styles_of(percent)[0].starts_with(&format!("{r},{g},{b}|")), "{:?}", h.styles_of(percent));
        }
        // A fresh conversation fills the context anew: the meter waits for its next call.
        h.emit(json!({"type":"turn-complete","result":{"stopReason":"completed"},"elapsedMs":900}));
        h.emit(json!({"type":"state","state":"idle"}));
        h.type_text("/new\r").await;
        assert!(!h.screen()[0].contains("context"), "{}", h.screen()[0]);
        h.close().await;
    }
});

case!(an_answer_on_an_api_key_ends_with_its_time_changes_and_tokens, async {
    let fake = models("anthropic/claude-sonnet-5-5");
    let h = Harness::with(120, 36, Control::with_models(fake.clone()), |_| {});
    h.start().await;
    h.connect();
    asked(&h, "tighten the hats").await;
    for id in ["c1", "c2"] {
        h.emit(json!({"type":"change","change":{"id":id,"family":"tempo","title":format!("Tempo change {id}"),"state":"applied","at":1}}));
    }
    h.emit(json!({"type":"text","text":"Nudged the hats."}));
    h.emit(json!({"type":"turn-complete","result":{"stopReason":"completed","usage":{"inputTokens":18_400.0,"outputTokens":1_200.0,"cacheReadTokens":16_100.0,"cacheWriteTokens":0.0}},"elapsedMs":6200}));
    h.emit(json!({"type":"state","state":"idle"}));
    h.has("6.2s · 2 changes · 18.4k in · 1.2k out");
    h.close().await;
});

case!(an_answer_on_a_subscription_ends_with_its_share_of_the_plan, async {
    let headers = |used: &str| -> BTreeMap<String, String> {
        [("x-codex-primary-used-percent", used), ("x-codex-primary-window-minutes", "300")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    };
    kumi_ai::providers::usage::forget();
    kumi_ai::providers::usage::record("openai-codex", &headers("40"));
    let fake = models("openai-codex/gpt-6-astra");
    let h = Harness::with(120, 36, Control::with_models(fake.clone()), |_| {});
    h.start().await;
    h.connect();
    asked(&h, "tighten the hats").await;
    h.emit(json!({"type":"text","text":"Nudged the hats."}));
    kumi_ai::providers::usage::record("openai-codex", &headers("43"));
    h.emit(json!({"type":"turn-complete","result":{"stopReason":"completed","usage":{"inputTokens":18_400.0,"outputTokens":1_200.0,"cacheReadTokens":0.0,"cacheWriteTokens":0.0}},"elapsedMs":4000}));
    h.emit(json!({"type":"state","state":"idle"}));
    // No tokens on a subscription: what share of the plan's window it took.
    h.has("4.0s · 3% of your plan");
    assert!(!has(&h.screen(), "18.4k"), "{}", h.screen().join("\n"));
    h.close().await;
});

case!(a_window_not_known_yet_is_read_from_its_providers_list_once, async {
    // A local server's list comes only when asked: the meter reads it once a call has finished, and shows.
    let fake = models("anthropic/claude-sonnet-5-5");
    fake.unread.borrow_mut().insert("anthropic".into());
    let h = Harness::with(120, 36, Control::with_models(fake.clone()), |_| {});
    h.start().await;
    h.connect();
    asked(&h, "tighten the hats").await;
    h.emit(usage(165_000., 1_000.));
    h.wait_for("context ▰▰▰▰▰▰▰▰▱▱ 83%").await;
    h.emit(usage(170_000., 1_000.));
    h.has("context ▰▰▰▰▰▰▰▰▰▱ 86%");
    assert_eq!(fake.calls.borrow().iter().filter(|call| *call == "list:anthropic").count(), 1, "{:?}", fake.calls.borrow());
    h.close().await;
});
