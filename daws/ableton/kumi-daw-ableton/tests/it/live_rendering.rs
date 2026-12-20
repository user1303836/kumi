#[path = "../support/change_pictures.rs"]
mod change_pictures;
kumi_testkit::fixture_paths!();
use async_trait::async_trait;
use futures::FutureExt;
use kumi_agent::{
    core::contracts::*,
    mcp::{
        client::{McpEndpoint, StderrStatus},
        types::{CallToolResult, Implementation, ListToolsResult},
    },
};
use kumi_common::{
    abort::{Signal, SignalExt},
    js::json::stringify,
};
use kumi_daw_ableton::ears::link::{Armed, EarsError, EarsLink, Tap, Transport, Written};
use kumi_daw_ableton::history::LiveHistory;
use kumi_daw_ableton::{
    connection::LiveConnection,
    history::History,
    mutations::Mutations,
    observation::Observer,
    options::{AbletonOptions, EarsSetup},
    parameters::Parameters,
    remember::{CurrentProject, Remember},
    rendering::Rendering,
};
use kumi_types::contracts::*;
use kumi_types::errors::RuntimeError;
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
};
struct Fixture {
    case: Value,
    calls: Cell<usize>,
    original: RefCell<Signal>,
    cancelled: Cell<bool>,
    tag: RefCell<String>,
    releases: RefCell<Vec<Value>>,
    held_apply: Option<Rc<HeldApply>>,
    /// A test's look at each call as it comes (the call, and what the case expects of it).
    on_call: RefCell<Option<Box<dyn Fn(&Value, &mut Value)>>>,
}
/// The oracle's case that keeps a best while its goal isn't tidied, and keeps a second over the first (see `Fixture::call`).
const KEEPS_BEFORE_TIDYING: &str = "held-goal-cache-settle-best";
/// The oracle's case whose goal never opens, with a safety limiter on its candidate (see `Fixture::call`).
const NEVER_OPENS: &str = "goal-screen-reference-gone-before-snippet";
impl Fixture {
    /// The reply the case recorded for its call `at`.
    fn answer(&self, at: usize) -> Result<CallToolResult, RuntimeError> {
        let body = serde_json::to_string(&self.case["responses"][at]["reply"]).unwrap().replace("<tag>", &self.tag.borrow());
        let mut result: CallToolResult = serde_json::from_str(&body).map_err(|e| RuntimeError::plain(e.to_string()))?;
        // A recording has stable track identities. Today's pass asks for those as well as arm.
        if self.case["calls"][at]["args"]["fields"] == json!(["ref", "name", "color", "armed"]) {
            let mut page = kumi_daw_ableton::context::payload(&result).unwrap();
            for row in page.get_mut("items").unwrap().as_array_mut().unwrap() {
                if row["objectIdentity"].is_null() {
                    row["objectIdentity"] = json!(format!("live:{}", row["ref"]));
                }
            }
            result.structured_content = Some(page);
        }
        Ok(result)
    }
}
struct HeldApply {
    dispatched: tokio::sync::Notify,
    reply: RefCell<Option<tokio::sync::oneshot::Receiver<()>>>,
}
#[async_trait(?Send)]
impl McpEndpoint for Fixture {
    fn pid(&self) -> Option<u32> {
        None
    }
    fn server_info(&self) -> Option<Implementation> {
        Some(
            serde_json::from_value(
                json!({"name":"kumi-synthetic-bridge","version":self.case["config"].get("version").cloned().unwrap_or(json!("1.0.73"))}),
            )
            .unwrap(),
        )
    }
    async fn list(&self, _: Option<&str>, _: Signal) -> Result<ListToolsResult, RuntimeError> {
        let mut tools = self.case["tools"].clone();
        // (see `call`: what a keep reads the best with, which this case's recording didn't need)
        if self.case["label"] == KEEPS_BEFORE_TIDYING {
            let python = json!({"name":"live_run_python","description":"Run Python","inputSchema":{"type":"object","properties":{},"additionalProperties":true}});
            tools.as_array_mut().unwrap().push(python);
        }
        Ok(serde_json::from_value(json!({ "tools": tools })).unwrap())
    }
    async fn call(&self, name: &str, args: JsonObject, signal: Signal) -> Result<CallToolResult, RuntimeError> {
        signal.check()?;
        if name == "live_transaction_release" {
            self.releases.borrow_mut().push(json!({"name":name,"args":args}));
            return Ok(serde_json::from_value(json!({"content":[],"structuredContent":{}})).unwrap());
        }
        if let Some(name) = args.get("tracks").and_then(Value::as_array).and_then(|v| v.first()).and_then(|v| v["name"].as_str()) {
            if let Some(tag) = name.split(' ').next_back() {
                *self.tag.borrow_mut() = tag.into();
            }
        }
        let index = self.calls.get();
        let actual = json!({"name":name,"args":args});
        let mut expected = self.case["calls"][index].clone();
        if name == "live_discover"
            && actual["args"]["kind"] == "track"
            && actual["args"]["fields"] == json!(["ref", "name", "color", "armed", "objectIdentity"])
        {
            // The old capture immediately armed the track. It is now checked again
            // against the page that led to disarming it, before the same change.
            if expected["name"] == "live_routing_preview" && expected["args"]["arm"] == true {
                let at = (0..index)
                    .rev()
                    .find(|&at| self.case["calls"][at]["args"]["fields"] == json!(["ref", "name", "color", "armed"]))
                    .unwrap();
                let mut reply = self.answer(at)?;
                for row in reply.structured_content.as_mut().unwrap().get_mut("items").unwrap().as_array_mut().unwrap() {
                    if row["ref"] == expected["args"]["trackRef"] {
                        row["armed"] = json!(false);
                    }
                }
                return Ok(reply);
            }
            if expected["args"]["fields"] == json!(["ref", "name", "color", "armed"]) {
                expected["args"]["fields"] = actual["args"]["fields"].clone();
            }
        }
        if name == "live_discover"
            && actual["args"]["kind"] == "track"
            && expected["args"]["fields"] == json!(["ref", "name", "color"])
            && actual["args"]["fields"] == json!(["ref", "name", "color", "objectIdentity"])
        {
            expected["args"]["fields"] = actual["args"]["fields"].clone();
        }
        // Goals now read the immutable product name and enabled state before reusing a limiter, and each device's identity, to
        // find it again however the chain moves (#399).
        // Adapt only that exact read projection; keep the frozen oracle's data, mutations and
        // every other dispatch unchanged. The rename/bypass cases have their own regression test.
        let current_fields = json!(["ref", "parentRef", "name", "className", "classDisplayName", "enabled", "objectIdentity"]);
        if name == "live_discover"
            && actual["args"]["kind"] == "device"
            && expected["args"]["fields"] == json!(["ref", "parentRef", "name", "className"])
            && actual["args"]["fields"] == current_fields
        {
            expected["args"]["fields"] = current_fields.clone();
        }
        if self.case["label"] == KEEPS_BEFORE_TIDYING {
            // (#399) A goal not tidied yet keeps its best muted beside its candidates, as REAPER's and Renoise's do; the
            // TypeScript Kumi played it. This case keeps its best twice before it tidies.
            if name == "live_mixer_preview" && expected["args"]["mute"] == false {
                expected["args"]["mute"] = json!(true);
            }
            // (#399) Kumi reads a best whole as it keeps it, and again before taking it back, because Live's undo of a duplicated
            // track deletes it whatever the producer did to it since; the TypeScript Kumi never looked. The case's bridge says the
            // same each time, so the best is as it was kept, and this uses up no recorded call.
            if name == "live_run_python" {
                let body = json!({"ok":true,"result":{"devices":"d","clips":"c","mixer":"m"},"stdout":"","error":null});
                return Ok(
                    serde_json::from_value(json!({"content":[{"type":"text","text":stringify(&body)}],"structuredContent":body})).unwrap()
                );
            }
        }
        // (#399) A held pass waits for Live to have stopped playing, which shows its take: the TypeScript Kumi read for it at once.
        // The fake Live behind these cases has stopped by then, and this uses up no recorded call.
        if name == "live_discover"
            && actual["args"]["kind"] == "set"
            && actual["args"]["fields"] == json!(["ref", "objectIdentity", "playing"])
        {
            let body = json!({"epoch":7,"kind":"set","items":[{"ref":"7:set:song","objectIdentity":"song","playing":false}],"revision":"r1","truncated":false});
            return Ok(
                serde_json::from_value(json!({"content":[{"type":"text","text":stringify(&body)}],"structuredContent":body})).unwrap()
            );
        }
        // (#399) A goal that never opens takes off the safety limiter it added; the TypeScript Kumi left it on. In this case the
        // reference goes away before its screen is heard, so the calls past its recording are that: the chain, read as the case
        // last answered that very read, then a look at Live's status, as this case's bridge has no delete. (`live_goal` takes
        // it off for real.)
        if self.case["label"] == NEVER_OPENS && expected.is_null() {
            if name == "live_status" {
                let body = json!({"connected":true,"adapter":"remote-script","provenance":"fake-live","epoch":7});
                return Ok(
                    serde_json::from_value(json!({"content":[{"type":"text","text":stringify(&body)}],"structuredContent":body})).unwrap()
                );
            }
            let read = (0..index).rev().find(|at| {
                let mut call = self.case["calls"][*at].clone();
                if call["args"]["kind"] == "device" {
                    call["args"]["fields"] = current_fields.clone();
                }
                canonical(&call) == canonical(&actual)
            });
            return self.answer(read.unwrap_or_else(|| panic!("only the limiter's chain is read past the recording, not {actual}")));
        }
        if let Some(on_call) = &*self.on_call.borrow() {
            on_call(&actual, &mut expected);
        }
        eq(&actual, &expected, &format!("{} dispatch {index}", self.case["label"]));
        self.calls.set(index + 1);
        // A file that goes away just as this call is answered (moved or deleted while Kumi works).
        if let Some(gone) = self.case["config"]["removeAt"].as_object().filter(|at| at["call"].as_u64() == Some(index as u64)) {
            let _ = std::fs::remove_file(gone["path"].as_str().unwrap());
        }
        if self.case["config"]["cancelOn"].as_str() == Some(name) && !self.cancelled.replace(true) {
            if let Some(held) = &self.held_apply {
                let reply = held.reply.borrow_mut().take().expect("one held apply");
                held.dispatched.notify_one();
                reply.await.expect("release the dispatched apply");
            }
            self.original.borrow().cancel();
        }
        let response = &self.case["responses"][index];
        if let Some(message) = response["throw"].as_str() {
            return Err(if message == "cancelled" { RuntimeError::Aborted } else { RuntimeError::plain(message) });
        }
        tokio::task::yield_now().await;
        self.answer(index)
    }
    fn on_catalog_changed(&self, _: Rc<dyn Fn()>) -> Box<dyn Fn()> {
        Box::new(|| {})
    }
    fn on_disconnect(&self, _: Rc<dyn Fn()>) -> Box<dyn Fn()> {
        Box::new(|| {})
    }
    fn stderr_status(&self) -> StderrStatus {
        StderrStatus { bytes: 0, truncated: false }
    }
    async fn close(&self) -> Result<(), RuntimeError> {
        Ok(())
    }
}
fn canonical(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|key| (key.clone(), canonical(&map[key]))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(canonical).collect()),
        other => other.clone(),
    }
}
thread_local! {
    /// The folder this thread's renders go to, which the oracle calls $EARS.
    static EARS: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}
fn normalized(value: &Value) -> String {
    let root = EARS.with(|ears| ears.borrow().clone());
    let value = change_pictures::without_change_pictures(value);
    let value = fixture_paths::map_strings(&value, &|text| fixture_paths::normalize_root(text, root.to_str().unwrap(), "$EARS"));
    let mut text = stringify(&canonical(&value));
    for (pattern, replace) in [
        (r"Kumi · render (\d+) [a-f0-9]{4}", "Kumi · render $1 <tag>"),
        (r"Kumi · Goal best [a-f0-9]{3}", "Kumi · Goal best <tag>"),
        (r"[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}", "<uuid>"),
        (r#""a[0-9a-f]{8}""#, r#""<audition>""#),
        (r"\bc\d+\b", "<change>"),
    ] {
        text = regex::Regex::new(pattern).unwrap().replace_all(&text, replace).into_owned();
    }
    text
}
fn eq(actual: &Value, expected: &Value, label: &str) {
    assert_eq!(normalized(actual), normalized(expected), "{label}");
}
/// A goal's slot as the oracle has it: who its devices are came after the port (for what Kumi remembers of a search);
/// the rest compares exactly.
fn as_ported(mut slot: GoalSlotInfo) -> GoalSlotInfo {
    slot.devices.clear();
    slot
}
fn wav(folder: &Path, kind: &str) {
    let frames = 48000 * 12;
    let mut bytes = vec![0u8; 44 + frames * 4];
    bytes[..4].copy_from_slice(b"RIFF");
    bytes[4..8].copy_from_slice(&((frames * 4 + 36) as u32).to_le_bytes());
    bytes[8..16].copy_from_slice(b"WAVEfmt ");
    bytes[16..20].copy_from_slice(&16u32.to_le_bytes());
    bytes[20..22].copy_from_slice(&1u16.to_le_bytes());
    bytes[22..24].copy_from_slice(&2u16.to_le_bytes());
    bytes[24..28].copy_from_slice(&48000u32.to_le_bytes());
    bytes[28..32].copy_from_slice(&192000u32.to_le_bytes());
    bytes[32..34].copy_from_slice(&4u16.to_le_bytes());
    bytes[34..36].copy_from_slice(&16u16.to_le_bytes());
    bytes[36..40].copy_from_slice(b"data");
    bytes[40..44].copy_from_slice(&((frames * 4) as u32).to_le_bytes());
    let mut seed = 7u32;
    for i in 0..frames {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let value = match kind {
            "silence" => 0,
            "noise" => (seed % 16001) as i16 - 8000,
            _ => {
                if i % 436 < 218 {
                    8000
                } else {
                    -8000
                }
            }
        };
        bytes[44 + i * 4..46 + i * 4].copy_from_slice(&value.to_le_bytes());
        bytes[46 + i * 4..48 + i * 4].copy_from_slice(&value.to_le_bytes());
    }
    std::fs::write(folder.join(format!("{kind}.wav")), bytes).unwrap();
}
/// What a case runs on: its endpoint, and Kumi's side of its Set, as the oracle's cases have them.
struct Bench {
    endpoint: Rc<Fixture>,
    ears: Rc<EarsReplay>,
    connection: Rc<LiveConnection>,
    observer: Rc<Observer>,
    rendering: Rc<Rendering>,
}
impl Bench {
    async fn new(case: &Value, generation: &str, folder: &Path) -> Self {
        let config = &case["config"];
        let endpoint = Rc::new(Fixture {
            case: case.clone(),
            calls: Cell::new(0),
            original: RefCell::new(Signal::new()),
            cancelled: Cell::new(false),
            tag: RefCell::new("tag".into()),
            releases: RefCell::new(vec![]),
            held_apply: None,
            on_call: RefCell::new(None),
        });
        let events = Rc::new(RefCell::new(vec![]));
        let actions = Rc::new(RefCell::new(vec![]));
        let auditions = Rc::new(RefCell::new(vec![]));
        let mut options = AbletonOptions::new(Rc::new(|_, _| {}));
        let out = endpoint.clone();
        options.connect = Some(Rc::new(move |_| {
            let out: Rc<dyn McpEndpoint> = out.clone();
            async move { Ok(out) }.boxed_local()
        }));
        options.now = Some(Rc::new(|| chrono::DateTime::from_timestamp_millis(0).unwrap()));
        options.generation = Some(generation.to_owned());
        options.change_timeout_ms = Some(2000);
        options.fast = Some(false);
        options.ears = Some(EarsSetup::Disabled);
        options.low_disk = Some(Rc::new(|_, _, _| async { None }.boxed_local()));
        // The plugin host's listening (`kumi serve`): Kumi Ears alone, never a record pass.
        if config["policy"] == "plugin" {
            options.policy =
                kumi_agent::core::context::HostPolicy::plugin(folder.join("scratch"), folder.join("quarantine"), folder.join("variations"));
        }
        let ears = Rc::new(EarsReplay {
            calls: case["earsCalls"].as_array().cloned().unwrap_or_default(),
            at: Cell::new(0),
            folder: folder.into(),
        });
        // Ears that can't be set up (no Max for Live, say): each try is counted.
        let opened = Rc::new(Cell::new(0));
        if config["ears"] == "unopenable" {
            let opens = opened.clone();
            options.ears = Some(EarsSetup::Open(Rc::new(move || {
                opens.set(opens.get() + 1);
                async { Err::<Rc<dyn EarsLink>, _>(RuntimeError::plain("Max for Live isn't in this Live")) }.boxed_local()
            })));
        } else if config.get("ears").is_some() {
            let link = ears.clone();
            options.ears = Some(EarsSetup::Open(Rc::new(move || {
                let link: Rc<dyn EarsLink> = link.clone();
                async move { Ok(link) }.boxed_local()
            })));
        }
        let restore = folder.join("restore.json");
        let _ = std::fs::remove_file(&restore);
        let _ = std::fs::remove_dir(&restore);
        // A journal that can't be written (as on a full disk): a folder stands in its place.
        if config["restoreBlocked"] == true {
            std::fs::create_dir(&restore).unwrap();
        }
        options.restore_file = Some(restore.to_string_lossy().into_owned());
        if let Some(pending) = config.get("pending") {
            std::fs::write(&restore, stringify(pending)).unwrap();
        }
        let out = events.clone();
        options.on_change = Some(Rc::new(move |event| out.borrow_mut().push(json!(event))));
        let out = actions.clone();
        options.on_action = Some(Rc::new(move |event| out.borrow_mut().push(json!(event))));
        let out = auditions.clone();
        options.on_audition = Some(Rc::new(move |event| {
            let mut event = json!(event);
            event.as_object_mut().unwrap().insert("type".into(), json!("auditioned"));
            out.borrow_mut().push(event);
        }));
        let options = Rc::new(options);
        let connection = LiveConnection::new(options.connection_options());
        connection.start(Signal::new()).await.unwrap();
        connection.tools().unwrap().refresh(Signal::new()).await.unwrap();
        connection.available.set(config["available"] != false);
        connection.lost.set(config["lost"] == true);
        connection.epoch.set((config["noEpoch"] != true).then_some(7.));
        *connection.set.borrow_mut() = Some("fixture".into());
        let remember = Remember::new(connection.clone(), None, None);
        *remember.current.borrow_mut() = Some(Rc::new(CurrentProject {
            identity: "fixture".into(),
            path: config["path"].as_str().map(str::to_owned),
            name: "Fixture Set".into(),
            project: config["path"].as_str().map(kumi_daw_ableton::project::project_id_of),
            unsaved: false,
        }));
        let history = Rc::new(History::new(connection.clone(), remember.clone(), options.change_timeout_ms, options.on_change.clone()));
        let observer = Rc::new(Observer::new(connection.clone(), remember));
        observer.tempo.set((config["noTempo"] != true).then_some(120.));
        let mutations = Rc::new(Mutations::new(Rc::new(Parameters::new(history.clone(), options.fast)), observer.clone(), options.clone()));
        let step = mutations.clone();
        let files = mutations.clone();
        let rendering = Rendering::new(
            history.clone(),
            observer.clone(),
            &options,
            Rc::new(move |tool, args, signal| {
                let step = step.clone();
                async move { step.step(&tool, args, signal).await }.boxed_local()
            }),
            Rc::new(move |file, signal| {
                let files = files.clone();
                async move { files.clip_file(&file, signal).await }.boxed_local()
            }),
        );
        Self { endpoint, ears, connection, observer, rendering }
    }
    /// One of a case's operations; what it comes to.
    async fn run(&self, goal: &mut Option<Rc<dyn GoalRig>>, op: &Value, signal: Signal) -> Result<Value, RuntimeError> {
        let (connection, rendering) = (&self.connection, &self.rendering);
        let result:Result<Value,RuntimeError>=async{Ok(match op["type"].as_str().unwrap(){
    "reset"=>{rendering.reset_turn(op["continuing"].as_bool().unwrap_or(false));Value::Null},
    "bump"=>{connection.lease.set(connection.lease.get()+1);Value::Null},
    "audition"=>match rendering.audition(&serde_json::from_value(op["request"].clone()).unwrap(),signal).await?{Ok(mut value)=>{value.seconds=0.;json!(value)},Err(message)=>json!(message)},
    "hear"=>match rendering.hear_in_set(&serde_json::from_value(op["request"].clone()).unwrap(),signal).await?{Ok(value)=>json!(value),Err(message)=>json!(message)},
    "restore"=>json!(rendering.restore_after_crash(op["identity"].as_str().unwrap(),op["path"].as_str(),signal).await?),
    "open"=>match rendering.open_goal(&serde_json::from_value(op["request"].clone()).unwrap(),signal).await?{Ok(value)=>{let result=json!({"slots":value.slots().into_iter().map(as_ported).collect::<Vec<_>>(),"screens":value.screens()});*goal=Some(value);result},Err(message)=>json!(message)},
    "generation"=>{let trials=op["trials"].as_array().unwrap().iter().map(|trial|GenerationTrial{slot:trial["slot"].as_str().unwrap().into(),knobs:serde_json::from_value(trial["knobs"].clone()).unwrap(),values:serde_json::from_value(trial["values"].clone()).unwrap(),fresh:trial["fresh"].as_bool()}).collect::<Vec<_>>();let v=goal.as_ref().unwrap().generation(&trials,signal,Some(GenerationOptions{screen:op["options"]["screen"].as_bool()})).await?;json!({"scores":v.scores,"gaps":v.gaps,"silent":v.silent,"frozen":v.frozen,"structural":v.structural,"screened":v.screened,"cached":v.cached})},
    "add"=>match goal.as_ref().unwrap().add(&serde_json::from_value(op["candidate"].clone()).unwrap(),signal).await?{Ok(value)=>json!(as_ported(value)),Err(error)=>json!(error)},
    "settle"=>json!(goal.as_ref().unwrap().settle(op["slot"].as_str().unwrap(),&serde_json::from_value::<Vec<_>>(op["knobs"].clone()).unwrap(),&serde_json::from_value::<Vec<_>>(op["values"].clone()).unwrap(),signal).await?),
    "keep"=>json!(goal.as_ref().unwrap().keep_best(op["slot"].as_str().unwrap(),&serde_json::from_value::<Vec<_>>(op["knobs"].clone()).unwrap(),&serde_json::from_value::<Vec<_>>(op["values"].clone()).unwrap(),signal).await?),
    "tidy"=>json!(goal.as_ref().unwrap().tidy(&serde_json::from_value::<Vec<_>>(op.get("top").cloned().unwrap_or(json!([]))).unwrap(),signal).await?),
    "close"=>json!(goal.as_ref().unwrap().close().await?),other=>panic!("unknown {other}")})}.await;
        result
    }
}
/// One of the oracle's goal cases, with its audio in `folder`, for a test of its own on a paused clock.
fn goal_case(folder: &Path, label: &str, generation: &str) -> Value {
    EARS.with(|ears| *ears.borrow_mut() = std::env::temp_dir().join("kumi-ears").join(generation));
    for kind in ["square", "noise", "silence", "vanishing"] {
        wav(folder, kind);
    }
    let source: Value = serde_json::from_str(&kumi_testkit::oracle("kumi-daw-ableton/rendering-oracle.json")).unwrap();
    let case = source["cases"].as_array().unwrap().iter().find(|case| case["label"] == label).unwrap();
    fixture_paths::map_strings(case, &|text| text.replace("$AUDIO", folder.to_str().unwrap()))
}
fn on_a_paused_clock(work: impl std::future::Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap();
    runtime.block_on(tokio::task::LocalSet::new().run_until(work));
}
/// (#399) An older best stays in the Set (kept in another session): the new one goes by a name of its own, and that's the
/// name the goal says, not the older one's.
#[test]
fn a_best_kept_beside_an_older_one_is_told_by_the_name_it_was_given() {
    const BEST: &str = "Kumi · Goal best";
    on_a_paused_clock(async {
        let folder = tempfile::tempdir().unwrap();
        let mut case = goal_case(folder.path(), "held-goal-cache-settle-best", "goal-nam");
        // This synthetic variant has a previous best from the outset, not a
        // second insertion racing the duplicate. Carry its identity, the shifted
        // render track and the new name through the reads up to confirmation.
        let duplicate = case["calls"].as_array().unwrap().iter().position(|call| call["args"]["action"] == "duplicate-track").unwrap();
        for offset in [-9, -1, 2, 7, 8, 14] {
            let i = duplicate.checked_add_signed(offset).unwrap();
            assert_eq!(case["calls"][i]["args"]["kind"], "track");
            case["calls"][i]["args"]["fields"] = json!(["ref", "name", "color", "objectIdentity"]);
            let reply = &mut case["responses"][i]["reply"];
            let tracks = reply["structuredContent"]["items"].as_array_mut().unwrap();
            for (at, track) in tracks.iter_mut().enumerate() {
                track["objectIdentity"] = json!(match (offset, at) {
                    // Match the identities from the earlier arm reads in Fixture::answer.
                    (-9 | -1, 3) | (_, 4) => "live:7:track:3".into(),
                    (_, 3) => "live:copy".into(),
                    _ => format!("live:7:track:{at}"),
                });
                if track["name"] == BEST {
                    track["name"] = json!(format!("{BEST} 2"));
                }
            }
            tracks.push(json!({"ref":format!("7:track:{}",tracks.len()),"parentRef":"7:set:song","name":BEST,"objectIdentity":"live:old"}));
            reply["content"][0]["text"] = json!(stringify(&reply["structuredContent"]));
        }
        // Kumi verifies the renamed copy before changing its mixer. Move only
        // that look earlier in this synthetic case, keeping both mixer calls.
        assert_eq!(case["calls"][duplicate + 5]["name"], "live_mixer_preview");
        assert_eq!(case["calls"][duplicate + 6]["name"], "live_mixer_apply");
        for part in ["calls", "responses"] {
            case[part].as_array_mut().unwrap()[duplicate + 5..=duplicate + 7].rotate_right(1);
        }
        let bench = Bench::new(&case, "goal-nam", folder.path()).await;
        // Check the actual name Kumi asked Live to assign.
        let renamed = Rc::new(RefCell::new(String::new()));
        let kept = renamed.clone();
        *bench.endpoint.on_call.borrow_mut() = Some(Box::new(move |actual, expected| {
            let given = actual["args"]["name"].as_str().unwrap_or_default();
            if expected["args"]["name"] == BEST && given.starts_with(&format!("{BEST} ")) {
                expected["args"]["name"] = given.into();
                *kept.borrow_mut() = given.to_owned();
            }
        }));
        let mut goal = None;
        for op in case["operations"].as_array().unwrap() {
            let value = bench.run(&mut goal, op, Signal::new()).await.unwrap();
            if op["type"] == "keep" {
                assert!(!renamed.borrow().is_empty(), "the copy needed its own name, got {value}");
                assert_eq!(value.as_str().unwrap(), *renamed.borrow());
                return;
            }
        }
        panic!("the case keeps a best");
    });
}
/// (#399) A trial or a winner for a slot the goal doesn't hold is a caller's bug: refused in plain words, and nothing is asked
/// of Live.
#[test]
fn a_trial_or_a_winner_outside_the_goal_is_refused_in_words_before_live_is_asked() {
    on_a_paused_clock(async {
        let folder = tempfile::tempdir().unwrap();
        let case = goal_case(folder.path(), "held-goal-cache-settle-best", "goal-slo");
        let bench = Bench::new(&case, "goal-slo", folder.path()).await;
        let mut goal = None;
        bench.run(&mut goal, &case["operations"][0], Signal::new()).await.unwrap();
        let goal = goal.unwrap();
        let asked = bench.endpoint.calls.get();
        let trial = GenerationTrial { slot: "Nobody".into(), knobs: vec![], values: vec![], fresh: None };
        let refused = goal.generation(&[trial], Signal::new(), None).await.unwrap_err();
        assert_eq!(refused.to_string(), "“Nobody” isn't in the search");
        assert_eq!(goal.settle("Nobody", &[], &[], Signal::new()).await.unwrap().as_deref(), Some("“Nobody” isn't in the search"));
        assert_eq!(bench.endpoint.calls.get(), asked, "nothing was asked of Live");
    });
}
/// (#399) A look during the pass can't say the Set's tempo: the render is still heard for its part, at the tempo the goal
/// opened with, and tells what the case recorded (never NaN seconds, which would hear the whole file).
#[test]
fn a_render_is_heard_for_its_part_when_a_look_loses_the_tempo() {
    on_a_paused_clock(async {
        let folder = tempfile::tempdir().unwrap();
        let case = goal_case(folder.path(), "held-goal-cache-settle-best", "goal-tem");
        let bench = Bench::new(&case, "goal-tem", folder.path()).await;
        let mut goal = None;
        bench.run(&mut goal, &case["operations"][0], Signal::new()).await.unwrap();
        // (the pass has read the tempo it records by when it reads which tracks are armed)
        let observer = bench.observer.clone();
        *bench.endpoint.on_call.borrow_mut() = Some(Box::new(move |actual, _| {
            if actual["args"]["fields"].as_array().is_some_and(|fields| fields.contains(&json!("armed"))) {
                observer.tempo.set(None);
            }
        }));
        let value = bench.run(&mut goal, &case["operations"][1], Signal::new()).await.unwrap();
        assert_eq!(bench.observer.tempo.get(), None, "the look lost it");
        eq(&value, &case["results"][1]["value"], "heard for its part");
    });
}

/// (#789) A look before the pass can't say the Set's tempo: the pass records at the tempo its rig opened with, as the case did.
#[test]
fn a_pass_records_at_the_tempo_its_rig_opened_with_when_a_look_lost_it() {
    on_a_paused_clock(async {
        let folder = tempfile::tempdir().unwrap();
        let case = goal_case(folder.path(), "held-goal-cache-settle-best", "goal-pas");
        let bench = Bench::new(&case, "goal-pas", folder.path()).await;
        let mut goal = None;
        bench.run(&mut goal, &case["operations"][0], Signal::new()).await.unwrap();
        bench.observer.tempo.set(None);
        let value = bench.run(&mut goal, &case["operations"][1], Signal::new()).await.unwrap();
        eq(&value, &case["results"][1]["value"], "recorded and heard as the case did");
    });
}

/// The plugin host's listening never falls back to a record pass: where Kumi Ears can't be opened, the listen is refused
/// before Kumi adds a track, arms one or records, and says to run setup again.
#[test]
fn the_plugin_hosts_listening_without_kumi_ears_is_refused_and_never_records() {
    on_a_paused_clock(async {
        let folder = tempfile::tempdir().unwrap();
        let mut case = goal_case(folder.path(), "ears-unopenable", "ears-plg");
        case["config"]["policy"] = json!("plugin");
        let bench = Bench::new(&case, "ears-plg", folder.path()).await;
        let mut goal = None;
        let said = bench.run(&mut goal, &case["operations"][0], Signal::new()).await;
        let said = match said {
            Ok(value) => value.to_string(),
            Err(error) => error.to_string(),
        };
        assert!(said.contains("Kumi Ears device is missing or didn't start") && said.contains("run setup again"), "{said}");
        let asked = bench.endpoint.calls.get();
        let made: Vec<&str> = case["calls"].as_array().unwrap()[..asked].iter().map(|call| call["name"].as_str().unwrap()).collect();
        assert!(
            !made.iter().any(|name| name.contains("track_add") || name.contains("routing") || name.contains("record")),
            "nothing added, armed or recorded: {made:?}"
        );
    });
}

/// A tap loaded but never came online. Undoing it must precede any fallback to recording.
/// When Live refuses, no recording tracks are added and the report names what needs attention.
#[test]
fn a_failed_listen_cannot_leave_ears_and_start_a_recording_pass_too() {
    on_a_paused_clock(async {
        let folder = tempfile::tempdir().unwrap();
        let mut case = goal_case(folder.path(), "ears-silent-fallback", "failed-tap");
        let older = Bench::new(&case, "failed-tap", folder.path()).await;
        let said = older.run(&mut None, &case["operations"][0], Signal::new()).await;
        assert!(said.map(|v| v.to_string()).unwrap_or_else(|e| e.to_string()).contains("safely remove Kumi Ears"));
        assert_eq!(older.endpoint.calls.get(), 1, "only the transport was read");
        let playing = goal_case(folder.path(), "ears-hear-device-left", "failed-tap");
        for key in ["calls", "responses"] {
            // The listen's initial transport read, the attempted tap, its undo and transport restore.
            let mut part = vec![playing[key][0].clone()];
            part.extend_from_slice(&case[key].as_array().unwrap()[..5]);
            part.extend_from_slice(&case[key].as_array().unwrap()[33..36]);
            case[key] = json!(part);
        }
        // The old bridge recorded here didn't have guarded device removal. Today's bridge
        // requires the load's undo inside a step, closed even on a lost reply.
        for (at, name, args, reply) in [
            (6, "live_undo_step_begin", json!({"label":"Kumi: undo","timeoutMs":30000}), json!({"open":true,"stepId":"u1"})),
            (8, "live_undo_step_end", json!({"stepId":"u1"}), json!({"closed":true,"stepId":"u1"})),
        ] {
            case["tools"].as_array_mut().unwrap().push(json!({"name":name,"inputSchema":{"type":"object"}}));
            case["calls"].as_array_mut().unwrap().insert(at, json!({"name":name,"args":args}));
            case["responses"].as_array_mut().unwrap().insert(at, json!({"reply":{"content":[],"structuredContent":reply}}));
        }
        case["responses"][7] = json!({"throw":"Live couldn't take it back"});
        let bench = Bench::new(&case, "failed-tap", folder.path()).await;
        let heard = bench
            .rendering
            .hear_in_set(
                &HearRequest { tracks: vec!["Fixture Bass".into()], from_beat: Some(8.), beats: Some(2.), ..Default::default() },
                Signal::new(),
            )
            .await
            .unwrap()
            .unwrap_err();
        assert!(heard.contains("Kumi Ears") && heard.contains("Fixture Bass"), "{heard}");
        assert_eq!(bench.endpoint.calls.get(), case["calls"].as_array().unwrap().len());
    });
}

/// A missing recording reply is ambiguous. If Live cannot confirm a stop,
/// do not route the recording onto the original tracks or move the playhead.
#[test]
fn an_unconfirmed_stop_never_rearms_the_producers_tracks() {
    on_a_paused_clock(async {
        for refused in [true, false] {
            let folder = tempfile::tempdir().unwrap();
            let mut case = goal_case(folder.path(), "two-candidates-and-second-round", "unknown-stop");
            let playing = goal_case(folder.path(), "ears-hear-device-left", "unknown-stop");
            let emergency = goal_case(folder.path(), "cancel-live_recording_apply", "unknown-stop");
            for key in ["calls", "responses"] {
                let mut part = vec![playing[key][0].clone()];
                part.extend_from_slice(&case[key].as_array().unwrap()[..=24]);
                if refused {
                    for _ in 0..2 {
                        part.extend_from_slice(&emergency[key].as_array().unwrap()[23..=24]);
                    }
                } else {
                    part.push(emergency[key][23].clone());
                }
                case[key] = json!(part);
            }
            case["responses"][25] = json!({"throw":"Lost the recording reply"});
            if refused {
                for i in [27, 29] {
                    case["responses"][i] = json!({"reply":{"isError":true,"content":[{"type":"text","text":"Can't stop"}]}});
                }
            } else {
                case["responses"][26]["reply"]["structuredContent"]["items"] = json!([]);
            }
            let bench = Bench::new(&case, "unknown-stop", folder.path()).await;
            let heard = bench
                .rendering
                .hear_in_set(
                    &HearRequest {
                        tracks: vec!["Fixture Bass".into(), "Fixture Drums".into()],
                        from_beat: Some(8.),
                        beats: Some(2.),
                        ..Default::default()
                    },
                    Signal::new(),
                )
                .await
                .unwrap()
                .unwrap_err();
            assert!(heard.contains("Stop") && heard.contains("Fixture Drums") && heard.contains("Kumi · render"), "{heard}");
            assert_eq!(bench.endpoint.calls.get(), case["calls"].as_array().unwrap().len());
            assert!(folder.path().join("restore.json").is_file());
        }
    });
}

/// The bridge can lose a reply after disarming a producer's track. Restore only
/// the same track, even when another one has since taken its name and position.
#[test]
fn a_lost_disarm_reply_checks_the_track_again_before_rearming() {
    on_a_paused_clock(async {
        for replaced in [false, true] {
            let folder = tempfile::tempdir().unwrap();
            let mut case = goal_case(folder.path(), "two-candidates-and-second-round", "lost-arm");
            let playing = goal_case(folder.path(), "ears-hear-device-left", "lost-arm");
            for key in ["calls", "responses"] {
                let mut part = vec![playing[key][0].clone()];
                let recorded = case[key].as_array().unwrap();
                part.extend_from_slice(&recorded[..13]);
                part.push(recorded[10].clone());
                if !replaced {
                    part.extend_from_slice(&recorded[35..37]);
                }
                part.extend_from_slice(&recorded[37..40]);
                case[key] = json!(part);
            }
            case["responses"][13] = json!({"throw":"No reply to disarm"});
            let track = &mut case["responses"][14]["reply"]["structuredContent"]["items"][1];
            track["armed"] = json!(false);
            if replaced {
                track["objectIdentity"] = json!("live:replacement");
            }
            let bench = Bench::new(&case, "lost-arm", folder.path()).await;
            let heard = bench
                .rendering
                .hear_in_set(
                    &HearRequest {
                        tracks: vec!["Fixture Bass".into(), "Fixture Drums".into()],
                        from_beat: Some(8.),
                        beats: Some(2.),
                        ..Default::default()
                    },
                    Signal::new(),
                )
                .await
                .unwrap()
                .unwrap_err();
            assert_eq!(heard.contains("armed again"), replaced, "{heard}");
            assert_eq!(bench.endpoint.calls.get(), case["calls"].as_array().unwrap().len());
        }
    });
}

/// Refuse before touching the Set if we know we cannot take a recording
/// pass back or leave a reliable record of its temporary tracks.
#[test]
fn recording_requires_undo_and_a_writable_recovery_journal() {
    on_a_paused_clock(async {
        for blocked in [true, false] {
            let folder = tempfile::tempdir().unwrap();
            let mut case = goal_case(folder.path(), "scratch-undo-refused", "blocked-recovery");
            let playing = goal_case(folder.path(), "ears-hear-device-left", "blocked-recovery");
            for key in ["calls", "responses"] {
                let mut part = vec![playing[key][0].clone()];
                let end = if blocked { 2 } else { 1 };
                part.extend_from_slice(&case[key].as_array().unwrap()[..end]);
                case[key] = json!(part);
            }
            case["config"]["restoreBlocked"] = json!(blocked);
            if !blocked {
                case["tools"].as_array_mut().unwrap().retain(|t| t["name"] != "live_undo");
            }
            let bench = Bench::new(&case, "blocked-recovery", folder.path()).await;
            let heard = bench
                .rendering
                .hear_in_set(
                    &HearRequest { tracks: vec!["Fixture Bass".into()], from_beat: Some(8.), beats: Some(2.), ..Default::default() },
                    Signal::new(),
                )
                .await
                .unwrap()
                .unwrap_err();
            assert!(heard.contains(if blocked { "recovery journal" } else { "remove render tracks" }), "{heard}");
            assert_eq!(bench.endpoint.calls.get(), case["calls"].as_array().unwrap().len());
            assert_eq!(bench.endpoint.tag.borrow().as_str(), "tag");
        }
    });
}

/// A record pass can fail while setting up, before it ever gets to record. Its recovery
/// notice must survive that error and the journal must still identify any tracks left behind.
#[test]
fn a_failed_recording_setup_says_which_tracks_live_would_not_take_back() {
    on_a_paused_clock(async {
        let folder = tempfile::tempdir().unwrap();
        let mut case = goal_case(folder.path(), "scratch-undo-refused", "failed-record");
        let playing = goal_case(folder.path(), "ears-hear-device-left", "failed-record");
        for key in ["calls", "responses"] {
            let mut part = vec![playing[key][0].clone()];
            part.extend_from_slice(&case[key].as_array().unwrap()[..7]);
            part.extend_from_slice(&case[key].as_array().unwrap()[33..]);
            case[key] = json!(part);
        }
        case["responses"][7] = json!({"throw":"The input is gone"});
        let bench = Bench::new(&case, "failed-record", folder.path()).await;
        let heard = bench
            .rendering
            .hear_in_set(
                &HearRequest {
                    tracks: vec!["Fixture Bass".into(), "Fixture Drums".into()],
                    from_beat: Some(8.),
                    beats: Some(2.),
                    ..Default::default()
                },
                Signal::new(),
            )
            .await
            .unwrap()
            .unwrap_err();
        assert!(heard.contains("set_routing"), "{heard}");
        let tag = bench.endpoint.tag.borrow().clone();
        let scratch = [format!("Kumi · render 1 {tag}"), format!("Kumi · render 2 {tag}")];
        assert!(scratch.iter().all(|name| heard.contains(name)), "{heard}");
        let journal: Value = serde_json::from_slice(&std::fs::read(folder.path().join("restore.json")).unwrap()).unwrap();
        assert_eq!(journal["scratch"], json!(scratch));
    });
}

/// (#789) The same in a pass Kumi Ears hears.
#[test]
fn an_ears_pass_goes_by_the_tempo_its_rig_opened_with_when_a_look_lost_it() {
    on_a_paused_clock(async {
        let folder = tempfile::tempdir().unwrap();
        let mut case = goal_case(folder.path(), "goal-ears-held", "goal-ear");
        for name in ["live_undo_step_begin", "live_undo_step_end"] {
            case["tools"].as_array_mut().unwrap().push(json!({"name":name,"inputSchema":{"type":"object"}}));
        }
        let bench = Bench::new(&case, "goal-ear", folder.path()).await;
        let mut goal = None;
        bench.run(&mut goal, &case["operations"][0], Signal::new()).await.unwrap();
        bench.observer.tempo.set(None);
        let value = bench.run(&mut goal, &case["operations"][1], Signal::new()).await.unwrap();
        eq(&value, &case["results"][1]["value"], "heard as the case did");
        assert!(bench.ears.at.get() > 0, "Kumi Ears heard it");
    });
}

/// (#789) A winner's knob on a device that went since the search began: said, and nothing is set.
#[test]
fn a_winner_whose_device_went_is_refused_in_words_and_nothing_is_set() {
    on_a_paused_clock(async {
        let folder = tempfile::tempdir().unwrap();
        let case = goal_case(folder.path(), "held-goal-cache-settle-best", "goal-wen");
        let bench = Bench::new(&case, "goal-wen", folder.path()).await;
        let operations = case["operations"].as_array().unwrap();
        let settling = operations.iter().position(|op| op["type"] == "settle").unwrap();
        let mut goal = None;
        for op in &operations[..settling] {
            bench.run(&mut goal, op, Signal::new()).await.unwrap();
        }
        let knob: kumi_agent::core::evolve::Knob = serde_json::from_value(
            json!({"ref": "7:parameter:2:9:0", "device": "9:Gone", "name": "Tone", "min": 0, "max": 1, "value": 0.5}),
        )
        .unwrap();
        let said = goal.unwrap().settle("Candidate", &[knob], &[0.7], Signal::new()).await.unwrap().unwrap();
        assert!(said.starts_with("“Gone” moved or went on “Candidate”"), "{said}");
        let asked = bench.endpoint.calls.get();
        assert!(
            case["calls"].as_array().unwrap()[..asked].iter().skip(asked - 4).all(|call| call["name"] == "live_discover"),
            "it only read the chain"
        );
    });
}

struct EarsReplay {
    calls: Vec<Value>,
    at: Cell<usize>,
    folder: std::path::PathBuf,
}
impl EarsReplay {
    fn next(&self, method: &str, args: Value) -> Value {
        let index = self.at.get();
        let call = &self.calls[index];
        assert_eq!(call["method"], method, "Ears call {index}");
        eq(&args, &call["args"], &format!("Ears {method} {index}"));
        self.at.set(index + 1);
        call.clone()
    }
    fn capture(&self, file: &str, recipe: &Value) {
        let pcm = std::fs::read(self.folder.join(format!("{}.wav", recipe["kind"].as_str().unwrap()))).unwrap();
        let samples = (pcm.len() - 44) / 4;
        let stopped = if recipe["playing"] == true { 0 } else { 2000 };
        let jump = recipe["jump"].as_f64();
        let before = if jump.is_some() { 18000 } else { 0 };
        let length = stopped + before + samples;
        let mut bytes = Vec::with_capacity(length * 16);
        let beat = |i: usize| {
            if i < stopped {
                None
            } else if i < stopped + before {
                Some(200.25 + (i - stopped) as f64 / 24000.)
            } else {
                Some(jump.unwrap_or(recipe["position"].as_f64().unwrap()) + (i - stopped - before) as f64 / 24000.)
            }
        };
        for i in 0..length {
            let sample = if i < stopped + before {
                0.
            } else {
                let offset = 44 + (i - stopped - before) * 4;
                i16::from_le_bytes([pcm[offset], pcm[offset + 1]]) as f32 / 32768.
            };
            let phase = beat(i).map(|beat| 1. + beat % 1.).unwrap_or(1.) as f32;
            let position = beat(i.saturating_sub(400)).unwrap_or(0.) as f32;
            for value in [sample, sample, phase, position] {
                bytes.extend(value.to_be_bytes());
            }
        }
        std::fs::write(file, bytes).unwrap();
    }
}
#[async_trait(?Send)]
impl EarsLink for EarsReplay {
    fn port(&self) -> u16 {
        47299
    }
    fn taps(&self) -> Vec<Tap> {
        serde_json::from_value(self.next("taps", json!([]))["result"].clone()).unwrap()
    }
    async fn wait_for(&self, accept: Rc<dyn for<'a> Fn(&'a Tap) -> bool>, timeout: u64, _: Option<Signal>) -> Option<Tap> {
        let call = self.next("waitFor", json!([timeout]));
        let tap: Option<Tap> = serde_json::from_value(call["result"].clone()).unwrap();
        if let Some(tap) = &tap {
            assert!(accept(tap), "Ears predicate must accept the source tap");
        }
        tap
    }
    async fn arm(&self, tap: &Tap, seconds: f64, quiet: bool, _: Option<Signal>) -> Result<Armed, EarsError> {
        // A tap held back while it records says so; one that passes the sound on is armed as before.
        let call = self.next("arm", if quiet { json!([tap, seconds, "quiet"]) } else { json!([tap, seconds]) });
        tokio::task::yield_now().await;
        Ok(serde_json::from_value(call["result"].clone()).unwrap())
    }
    async fn write(&self, tap: &Tap, file: &str, _: Option<Signal>) -> Result<Written, EarsError> {
        let call = self.next("write", json!([tap, file]));
        self.capture(file, &call["capture"]);
        tokio::task::yield_now().await;
        let mut result: Written = serde_json::from_value(call["result"].clone()).unwrap();
        result.file = file.into();
        Ok(result)
    }
    fn stop(&self, tap: &Tap) {
        self.next("stop", json!([tap]));
    }
    async fn ping(&self, tap: &Tap, _: Option<Signal>) -> Option<Tap> {
        Some(tap.clone())
    }
    async fn transport(&self, tap: &Tap, _: Option<Signal>) -> Result<Option<Transport>, EarsError> {
        let call = self.next("transport", json!([tap]));
        tokio::task::yield_now().await;
        Ok(serde_json::from_value(call["result"].clone()).unwrap())
    }
    async fn close(&self) {
        self.next("close", json!([]));
    }
}

/// The source cleanup oracle, reached through the real kernel and public audition tool.
#[tokio::test(flavor = "current_thread")]
async fn cancelled_kernel_audition_removes_scratch_tracks_and_clears_its_journal_after_close() {
    use futures::StreamExt;
    use kumi_agent::kernel::agent::{create_agent_kernel, AgentKernelOptions};
    use kumi_ai::{
        binding::{LanguageModel, ModelBinding},
        error::LanguageModelError,
        types::{CallOptions, FinishReason, FinishReasonUnified, StreamPart, StreamParts, ToolCall},
    };
    use kumi_daw_ableton::{integration::Ableton, observation::ObservationHost};
    use std::time::Duration;
    struct Model {
        input: String,
    }
    #[async_trait(?Send)]
    impl LanguageModel for Model {
        async fn do_stream(&self, _: CallOptions) -> Result<StreamParts, LanguageModelError> {
            Ok(futures::stream::iter(vec![
                StreamPart::ToolCall(ToolCall {
                    tool_call_id: "audition-call".into(),
                    tool_name: "audition".into(),
                    input: self.input.clone(),
                    provider_executed: None,
                    dynamic: None,
                    provider_metadata: None,
                }),
                StreamPart::Finish {
                    usage: Default::default(),
                    finish_reason: FinishReason { unified: FinishReasonUnified::ToolCalls, raw: None },
                    provider_metadata: None,
                },
            ])
            .boxed_local())
        }
    }
    tokio::task::LocalSet::new()
        .run_until(async {
            let folder = tempfile::tempdir().unwrap();
            wav(folder.path(), "square");
            let source: Value = serde_json::from_str(&kumi_testkit::oracle("kumi-daw-ableton/rendering-oracle.json")).unwrap();
            let source_case =
                source["cases"].as_array().unwrap().iter().find(|case| case["label"] == "cancel-live_recording_apply").unwrap();
            let case = fixture_paths::map_strings(source_case, &|text| text.replace("$AUDIO", folder.path().to_str().unwrap()));
            let (acknowledge, reply) = tokio::sync::oneshot::channel();
            let held = Rc::new(HeldApply { dispatched: tokio::sync::Notify::new(), reply: RefCell::new(Some(reply)) });
            let controller = Signal::new();
            let endpoint = Rc::new(Fixture {
                case: case.clone(),
                calls: Cell::new(0),
                original: RefCell::new(controller.clone()),
                cancelled: Cell::new(false),
                tag: RefCell::new("tag".into()),
                releases: RefCell::new(vec![]),
                held_apply: Some(held.clone()),
                on_call: RefCell::new(None),
            });
            let finished = Rc::new(tokio::sync::Notify::new());
            let completed = finished.clone();
            let mut options = AbletonOptions::new(Rc::new(|_, _| {}));
            let connect = endpoint.clone();
            options.connect = Some(Rc::new(move |_| {
                let connect = connect.clone();
                async move { Ok(connect as Rc<dyn McpEndpoint>) }.boxed_local()
            }));
            options.ears = Some(EarsSetup::Disabled);
            options.fast = Some(false);
            options.low_disk = Some(Rc::new(|_, _, _| async { None }.boxed_local()));
            let restore = folder.path().join("restore.json");
            options.restore_file = Some(restore.to_string_lossy().into_owned());
            options.on_action = Some(Rc::new(move |event| {
                if event.title == "Auditioned" {
                    completed.notify_one();
                }
            }));
            let integration = Ableton::new(options);
            integration.start(Signal::new()).await.unwrap();
            integration.connection.tools().unwrap().refresh(Signal::new()).await.unwrap();
            integration.connection.epoch.set(Some(7.0));
            *integration.connection.set.borrow_mut() = Some("fixture".into());
            *integration.history.remember.current.borrow_mut() = Some(Rc::new(CurrentProject {
                identity: "fixture".into(),
                path: None,
                name: "Fixture Set".into(),
                project: None,
                unsaved: false,
            }));
            integration.observer.tempo.set(Some(120.0));
            let audition = integration.definitions().into_iter().find(|tool| tool.name() == "audition").unwrap();
            let mut input = case["operations"][0]["request"].as_object().unwrap().clone();
            let from = input.remove("fromBeat").unwrap();
            input.insert("from_beat".into(), from);
            let kernel = Rc::new(
                create_agent_kernel(AgentKernelOptions {
                    conversation: None,
                    instructions: "fixture".into(),
                    tools: vec![audition],
                    signal: Signal::new(),
                    checkpoint: None,
                    max_steps: None,
                    budget: None,
                    binding: ModelBinding {
                        id: "test/fixture".into(),
                        model: Rc::new(Model { input: stringify(&json!(input)) }),
                        budget: None,
                        prepare: Box::new(|request| CallOptions {
                            prompt: request.messages,
                            tools: Some(request.tools),
                            ..Default::default()
                        }),
                    },
                })
                .unwrap(),
            );
            let events = Rc::new(RefCell::new(vec![]));
            let sink = events.clone();
            let active_kernel = kernel.clone();
            let run_signal = controller.clone();
            let running = tokio::task::spawn_local(async move {
                active_kernel
                    .run(
                        "audition",
                        run_signal,
                        Rc::new(move |event| {
                            sink.borrow_mut().push(event);
                            Ok(())
                        }),
                    )
                    .await
            });
            tokio::time::timeout(Duration::from_secs(2), held.dispatched.notified()).await.unwrap();
            assert!(restore.is_file(), "the render tracks are journaled before Live records");
            controller.cancel();
            let result = tokio::time::timeout(Duration::from_secs(1), running).await.unwrap().unwrap().unwrap();
            assert_eq!(result.stop_reason, StopReason::Cancelled);
            tokio::time::timeout(Duration::from_secs(1), kernel.close()).await.unwrap();
            drop(kernel);
            assert!(acknowledge.send(()).is_ok(), "cancelling the kernel dropped audition before its cleanup");
            tokio::time::timeout(Duration::from_secs(2), finished.notified()).await.unwrap();
            assert_eq!(endpoint.calls.get(), case["calls"].as_array().unwrap().len(), "all source stop/undo/transport calls finish");
            assert!(!restore.exists(), "closing the rig clears the crash journal");
            assert!(integration.history.entries.borrow().is_empty(), "scratch changes are removed after cleanup");
            // (each call's thinking and tokens aside: the kernel's own tests have those)
            let flow: Vec<KernelEvent> = events
                .borrow()
                .iter()
                .filter(|event| !matches!(event, KernelEvent::Reasoning { .. } | KernelEvent::Usage(_)))
                .cloned()
                .collect();
            assert!(matches!(flow.as_slice(), [KernelEvent::ToolStart { .. }]), "late cleanup must not deliver a model result");
            integration.close().await.unwrap();
        })
        .await;
}
