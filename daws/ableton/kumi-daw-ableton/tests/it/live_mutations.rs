#[path = "../support/change_pictures.rs"]
mod change_pictures;
kumi_testkit::fixture_paths!();
use async_trait::async_trait;
use futures::FutureExt;
use kumi_agent::{
    core::{context::HostPolicy, contracts::Integration},
    mcp::{
        client::{McpEndpoint, StderrStatus},
        types::{CallToolResult, Implementation, ListToolsResult},
    },
};
use kumi_common::{
    abort::{Signal, SignalExt},
    js::json::stringify,
};
use kumi_daw_ableton::history::Audible;
use kumi_daw_ableton::{
    actions::ACTIONS,
    arrange::ArrangeHost,
    changes::{CHANGES, MAKES_A_DEVICE},
    connection::LiveConnection,
    integration::Ableton,
    mutations::Mutations,
    observation::ObservationHost,
    options::{AbletonOptions, HandsSetup, IntegrationContext},
    remember::CurrentProject,
    watch::Watch,
};
use kumi_types::{
    contracts::{ChangeState, JsonObject, ToolResult},
    errors::RuntimeError,
};
thread_local! { static FIXTURE_ROOT: RefCell<String> = const { RefCell::new(String::new()) }; }
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

struct Fixture {
    case: Value,
    tools: Value,
    calls: RefCell<Vec<Value>>,
    lists: Cell<usize>,
    original: RefCell<Signal>,
    connection: RefCell<Weak<LiveConnection>>,
}
#[async_trait(?Send)]
impl McpEndpoint for Fixture {
    fn pid(&self) -> Option<u32> {
        None
    }
    fn server_info(&self) -> Option<Implementation> {
        Some(
            serde_json::from_value(
                json!({"name":"fixture","version":self.case["config"].get("version").cloned().unwrap_or(json!("1.0.73"))}),
            )
            .unwrap(),
        )
    }
    async fn list(&self, _: Option<&str>, _: Signal) -> Result<ListToolsResult, RuntimeError> {
        self.lists.set(self.lists.get() + 1);
        let contains = |key: &str, name: &Value| self.case["config"][key].as_array().is_some_and(|a| a.contains(name));
        Ok(serde_json::from_value(json!({"tools":self.tools.as_array().unwrap().iter().filter(|name|!contains("missing",name)&&!(self.lists.get()==1&&contains("initiallyMissing",name))).map(|name|json!({"name":name,"inputSchema":self.case["config"]["schemas"].get(name.as_str().unwrap()).cloned().unwrap_or(json!({"type":"object"}))})).collect::<Vec<_>>()})).unwrap())
    }
    async fn call(&self, name: &str, args: JsonObject, signal: Signal) -> Result<CallToolResult, RuntimeError> {
        signal.check()?;
        let index = self.calls.borrow().len();
        let call = json!({"name":name,"args":args});
        eq(&call, &self.case["calls"][index], &format!("{} dispatch {index}", self.case["label"]));
        self.calls.borrow_mut().push(call);
        let response = &self.case["responses"][index];
        if response["cancel"] == true {
            self.original.borrow().cancel();
        }
        if response["bump"] == true {
            let connection = self.connection.borrow().upgrade().unwrap();
            connection.lease.set(connection.lease.get() + 1);
        }
        if let Some(error) = response["throw"].as_str() {
            return Err(RuntimeError::plain(error));
        }
        serde_json::from_value(response["reply"].clone()).map_err(|e| RuntimeError::plain(e.to_string()))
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
        v => v.clone(),
    }
}
/// A value with `save` set aside from what a watch says: save_recipe's input, given with what changed since #768, after
/// the port. Only that key is dropped, and only from a watch's answer (text holding an object that starts with `watched`).
/// Everything else compares exactly.
fn without_watch_save(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(map.iter().map(|(key, value)| (key.clone(), without_watch_save(value))).collect()),
        Value::Array(items) => Value::Array(items.iter().map(without_watch_save).collect()),
        Value::String(text) if text.starts_with("{\"watched\":") => match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(mut said)) => {
                said.shift_remove("save");
                Value::String(stringify(&Value::Object(said)))
            }
            _ => value.clone(),
        },
        other => other.clone(),
    }
}
fn normalized(value: &Value) -> String {
    let home = kumi_library::sources::homedir();
    let value = fixture_paths::map_strings(value, &|text| fixture_paths::normalize_root(text, &home, "<home>"));
    let value = FIXTURE_ROOT
        .with(|root| fixture_paths::map_strings(&value, &|text| fixture_paths::normalize_root(text, root.borrow().as_str(), "<fixture>")));
    let text = stringify(&canonical(&change_pictures::without_change_pictures(&without_watch_save(&value))));
    let text = regex::Regex::new(r"[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}").unwrap().replace_all(&text, "<uuid>");
    regex::Regex::new(r"\bc\d+\b").unwrap().replace_all(&text, "<change>").into_owned()
}
fn eq(actual: &Value, expected: &Value, label: &str) {
    assert_eq!(normalized(actual), normalized(expected).replace("npm run kumi --", &kumi_types::command::KUMI), "{label}");
}
fn tool_result(result: ToolResult) -> Value {
    let mut value = json!(result);
    value["isError"] = json!(result.is_error);
    value
}
async fn streaming(mutations: &Rc<Mutations>, operation: &Value, signal: Signal) -> Result<Value, RuntimeError> {
    let starts = Rc::new(Cell::new(0));
    let out = starts.clone();
    let stream = mutations.stream_changes(signal.clone(), Rc::new(move || out.set(out.get() + 1)));
    let mut progress = Vec::new();
    for chunk in operation["chunks"].as_array().into_iter().flatten() {
        stream.push(chunk.as_str().unwrap());
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        progress.push(json!({"started":stream.started()}));
    }
    if operation["cancel"] == true {
        signal.cancel();
    }
    if operation["abandon"] == true {
        stream.abandon().await;
        return Ok(json!({"abandoned":true,"started":stream.started(),"onStarts":starts.get(),"progress":progress}));
    }
    let result = stream.finish(operation["finish"].as_object().cloned()).await?;
    Ok(json!({"result":tool_result(result),"started":stream.started(),"onStarts":starts.get(),"progress":progress}))
}
#[tokio::test(flavor = "current_thread")]
async fn preview_apply_history_reference_retirement_and_actions_match_source() {
    tokio::task::LocalSet::new().run_until(replay()).await;
}
async fn replay() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("Set.als"), "last saved Set").unwrap();
    let root = directory.path().to_string_lossy().replace('\\', "/");
    FIXTURE_ROOT.with(|value| *value.borrow_mut() = root.clone());
    let fixture: Value = serde_json::from_str(&kumi_testkit::oracle("kumi-daw-ableton/mutations-oracle.json")).unwrap();
    for (case_index, original) in fixture["cases"].as_array().unwrap().iter().enumerate() {
        let mut case = original.clone();
        case["responses"] = json!(case["responses"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| fixture["values"][id.as_u64().unwrap() as usize].clone())
            .collect::<Vec<_>>());
        // The old fake represented a stopped transport with no rows. As in live_history,
        // supply the explicit flags the bridge now sends. An absent row can't confirm a stop.
        for (i, call) in original["calls"].as_array().unwrap().iter().enumerate() {
            if call["name"] == "live_discover" && call["args"]["kind"] == "session-playback" {
                let reply = &mut case["responses"][i]["reply"];
                assert_eq!(reply["structuredContent"], json!({"epoch":7,"items":[]}));
                let state = json!({"epoch":7,"items":[{"transport":{"playing":false,"sessionRecord":false,"arrangementRecord":false},
                    "firedTargets":[],"playingTargets":[]}]});
                reply["content"][0]["text"] = json!(stringify(&state));
                reply["structuredContent"] = state;
            }
        }
        let endpoint = Rc::new(Fixture {
            case: case.clone(),
            tools: fixture["toolNames"].clone(),
            calls: RefCell::new(Vec::new()),
            lists: Cell::new(0),
            original: RefCell::new(Signal::new()),
            connection: RefCell::new(Weak::new()),
        });
        let config = &case["config"];
        let events = Rc::new(RefCell::new(Vec::<Value>::new()));
        let actions = Rc::new(RefCell::new(Vec::<Value>::new()));
        let watch_events = Rc::new(RefCell::new(Vec::<Value>::new()));
        let disks = Rc::new(RefCell::new(Vec::<Value>::new()));
        let mut options = AbletonOptions::new(Rc::new(|_, _| {}));
        let out = endpoint.clone();
        options.connect = Some(Rc::new(move |_| {
            let endpoint: Rc<dyn McpEndpoint> = out.clone();
            async move { Ok(endpoint) }.boxed_local()
        }));
        options.now = Some(Rc::new(|| chrono::DateTime::parse_from_rfc3339("2026-10-03T12:00:00Z").unwrap().with_timezone(&chrono::Utc)));
        options.generation = Some("connection".into());
        options.fast = Some(config["fast"].as_bool().unwrap_or(false));
        options.change_timeout_ms = Some(50);
        let out = events.clone();
        options.on_change = Some(Rc::new(move |record| out.borrow_mut().push(json!(record))));
        let out = actions.clone();
        options.on_action = Some(Rc::new(move |event| out.borrow_mut().push(json!(event))));
        let out = watch_events.clone();
        options.on_watch = Some(Rc::new(move |on| out.borrow_mut().push(json!(on))));
        let out = disks.clone();
        let disk = config["disk"].as_str().map(str::to_owned);
        options.low_disk = Some(Rc::new(move |folder, bytes, what| {
            out.borrow_mut().push(json!([folder, bytes, what]));
            let result = disk.clone();
            async move { result }.boxed_local()
        }));
        let integration = Ableton::new(options);
        let connection = integration.connection.clone();
        *endpoint.connection.borrow_mut() = Rc::downgrade(&connection);
        connection.start(Signal::new()).await.unwrap();
        connection.tools().unwrap().refresh(Signal::new()).await.unwrap();
        connection.available.set(config["available"].as_bool().unwrap_or(true));
        connection.lost.set(config["lost"].as_bool().unwrap_or(false));
        connection.epoch.set((config["noEpoch"] != true).then_some(7.0));
        *connection.set.borrow_mut() = config["set"].as_str().map(str::to_owned);
        {
            let mut book = connection.references.borrow_mut();
            for row in config["refs"].as_array().into_iter().flatten() {
                book.refs.insert(row[0].as_str().unwrap().into(), row[1].as_str().unwrap().into());
            }
            for reference in config["shorts"].as_array().into_iter().flatten() {
                book.short_ref(reference.as_str().unwrap());
            }
            for row in config["known"].as_array().into_iter().flatten() {
                book.known.insert(row[0].as_str().unwrap().into(), serde_json::from_value(row[1].clone()).unwrap());
            }
            for row in config["cursors"].as_array().into_iter().flatten() {
                book.cursors.insert(row[0].as_str().unwrap().into(), row[1].as_str().unwrap().into());
            }
        }
        let history = integration.history.clone();
        let remember = history.remember.clone();
        if let Some(project) = config.get("project") {
            let path = project["path"].as_str().map(|s| s.replace("<fixture>", &root));
            *remember.current.borrow_mut() = Some(Rc::new(CurrentProject {
                identity: project["identity"].as_str().unwrap().into(),
                project: path.as_deref().map(kumi_daw_ableton::project::project_id_of),
                path,
                name: project["name"].as_str().unwrap().into(),
                unsaved: false,
            }));
        }
        history.changes_this_turn.set(config["count"].as_u64().unwrap_or(0) as usize);
        let parameters = integration.mutations.parameters.clone();
        let observer = integration.observer.clone();
        observer.tempo.set(Some(120.0));
        let mutations = integration.mutations.clone();
        let arrangement = mutations.arrange_host();
        let watcher = Watch::new(mutations.clone());
        for sample in config["samples"].as_array().into_iter().flatten() {
            mutations
                .samples
                .samples
                .borrow_mut()
                .insert(sample["path"].as_str().unwrap().into(), serde_json::from_value(sample.clone()).unwrap());
        }
        for (index, operation) in case["operations"].as_array().unwrap().iter().enumerate() {
            let signal = Signal::new();
            if operation["abort"] == true {
                signal.cancel();
            }
            *endpoint.original.borrow_mut() = signal.clone();
            if let Some(set) = operation["set"].as_str() {
                *connection.set.borrow_mut() = Some(set.into());
            }
            let work = async {
                let input = fixture_paths::map_strings(&operation["input"], &|text| text.replace("<fixture>", &root))
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                if let Some(service) = operation["service"].as_str() {
                    let result: Result<Value, RuntimeError> = match service {
                        "public" => match integration.definitions().into_iter().find(|t| Some(t.name()) == operation["tool"].as_str()) {
                            Some(tool) => tool.execute(input, signal).await.map(tool_result),
                            None => Err(RuntimeError::plain("Tool not offered")),
                        },
                        "plan" => mutations.make_changes(input, signal).await.map(tool_result),
                        "watch" => watcher.execute(input, signal).await.map(tool_result),
                        "stream" => streaming(&mutations, operation, signal).await,
                        "clip" => mutations.clip_file(operation["named"].as_str().unwrap(), signal).await.map(|v| json!(v)),
                        "copy" => mutations.keep_copy(signal).await.map(|v| json!(v)),
                        "step" => mutations.step(operation["tool"].as_str().unwrap(), input, signal).await.map(|v| json!(v)),
                        "arrange" => arrangement.change(operation["tool"].as_str().unwrap(), input, signal).await.map(|made| {
                            let mut value = json!({"id":made.id});
                            if let Some(reference) = made.reference {
                                value["ref"] = json!(reference);
                            }
                            value
                        }),
                        "offers" => Ok(json!(arrangement.offers(operation["tool"].as_str().unwrap()))),
                        "undoStep" => match arrangement.undo_step().await {
                            Err(e) => Err(e),
                            Ok(step) => {
                                let opened = step.opened;
                                (step.close)().await.map(|_| json!(opened))
                            }
                        },
                        "tell" => {
                            arrangement.tell(operation["title"].as_str().unwrap());
                            Ok(Value::Null)
                        }
                        _ => panic!("unknown service"),
                    };
                    return match result {
                        Ok(v) => v,
                        Err(RuntimeError::Aborted) => json!({"error":"cancelled"}),
                        Err(e) => json!({"error":e.to_string()}),
                    };
                }
                if operation["action"] == true {
                    let kind = ACTIONS.iter().find(|k| k.tool == operation["tool"].as_str().unwrap()).unwrap();
                    json!(mutations.act(kind, input, signal, operation["cleanup"] == true).await)
                } else {
                    let kind = CHANGES.iter().find(|k| k.tool == operation["tool"].as_str().unwrap()).unwrap();
                    json!(mutations.change(kind, input, signal, operation["settled"] == true).await)
                }
            };
            let value = if operation["quiet"] == true { history.quietly(Some(&mut Vec::new()), work).await } else { work.await };
            let changes: Vec<_> = history.entries.borrow().values().map(|entry| json!(*entry.borrow())).collect();
            let state = {
                let mut book = connection.references.borrow_mut();
                let names: Vec<_> = book
                    .named_references()
                    .into_iter()
                    .map(|reference| {
                        let short = book.short_ref(&reference);
                        json!([reference, short])
                    })
                    .collect();
                json!({"changes":changes,"changesThisTurn":history.changes_this_turn.get(),"refs":book.refs.iter().collect::<Vec<_>>(),"known":book.known.iter().collect::<Vec<_>>(),"names":names,"cursors":book.cursors.iter().collect::<Vec<_>>(),"tempo":observer.tempo.get(),"lease":connection.lease.get(),"found":parameters.fast_found.borrow().iter().collect::<Vec<_>>()})
            };
            let label = format!("{} case {case_index} step {index}", case["label"]);
            // What the comparison sets aside from a watch's answer: it's there when something changed, and only then.
            if let Some(text) = value["text"].as_str().filter(|text| text.starts_with("{\"watched\":")) {
                let said: Value = serde_json::from_str(text).unwrap();
                let changed = said["changes"].as_array().is_some_and(|changes| !changes.is_empty());
                assert_eq!(said["save"].is_string(), changed, "{label}: {text}");
            }
            // Since #1352 an explicit null list is a type error, distinct from zero steps.
            if case["label"] == "plan-input" && operation["input"].get("steps") == Some(&Value::Null) {
                assert_eq!(value, json!({"isError":true,"text":"`steps` must be a list."}), "{label}");
            } else {
                eq(&value, &case["results"][index]["value"], &label);
            }
            eq(&state, &case["results"][index]["state"], &format!("{label} state"));
        }
        let label = format!("{} case {case_index}", case["label"]);
        eq(&json!(*endpoint.calls.borrow()), &case["calls"], &format!("{label} calls"));
        eq(&json!(*events.borrow()), &case["events"], &format!("{label} events"));
        eq(&json!(*actions.borrow()), &case["actions"], &format!("{label} actions"));
        eq(&json!(*watch_events.borrow()), &case["watchEvents"], &format!("{label} watch events"));
        eq(&json!(*disks.borrow()), &case["disks"], &format!("{label} disk"));
        eq(&json!(endpoint.lists.get()), &case["listCalls"], &format!("{label} lists"));
        let keys: Vec<_> =
            endpoint.calls.borrow().iter().filter_map(|call| call["args"]["idempotencyKey"].as_str().map(str::to_owned)).collect();
        let unique: std::collections::HashSet<_> = keys.iter().collect();
        assert_eq!(keys.len(), unique.len(), "{label} reuses mutation keys");
        remember.cancel_timer();
        integration.close().await.unwrap();
    }
}

struct NativeGroupFixture {
    calls: RefCell<Vec<String>>,
}
#[async_trait(?Send)]
impl McpEndpoint for NativeGroupFixture {
    fn pid(&self) -> Option<u32> {
        None
    }
    fn server_info(&self) -> Option<Implementation> {
        Some(serde_json::from_value(json!({"name":"fixture","version":"1.0.87"})).unwrap())
    }
    async fn list(&self, _: Option<&str>, _: Signal) -> Result<ListToolsResult, RuntimeError> {
        Ok(serde_json::from_value(json!({"tools":(["live_status","live_native_editing_preview","live_native_editing_apply","live_mixer_preview","live_mixer_apply"].iter().map(|name|json!({"name":name,"inputSchema":{"type":"object"}})).collect::<Vec<_>>())})).unwrap())
    }
    async fn call(&self, name: &str, args: JsonObject, _: Signal) -> Result<CallToolResult, RuntimeError> {
        self.calls.borrow_mut().push(name.into());
        let body = match name {
            "live_status" => json!({"connected":true,"adapter":"real-live","epoch":7}),
            "live_native_editing_preview" => {
                assert_eq!(args["kind"], "group-tracks");
                assert_eq!(args["edit"], json!({"action":"group"}));
                json!({"transactionId":"group1","epoch":7,"confirmation":"apply","undoable":false,"proposed":{"action":"group"}})
            }
            "live_native_editing_apply" => json!({"state":"applied","undoable":false,"created":[{"kind":"track","ref":"7:track:0"}]}),
            _ => panic!("old reference must be refused before dispatch: {name}"),
        };
        Ok(serde_json::from_value(json!({"content":[{"type":"text","text":body.to_string()}],"structuredContent":body})).unwrap())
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
#[tokio::test(flavor = "current_thread")]
async fn native_group_make_changes_records_history_and_moves_track_names_into_the_group() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let endpoint = Rc::new(NativeGroupFixture { calls: RefCell::new(vec![]) });
            let out = endpoint.clone();
            let mut options = AbletonOptions::new(Rc::new(|_, _| {}));
            options.connect = Some(Rc::new(move |_| {
                let endpoint: Rc<dyn McpEndpoint> = out.clone();
                async move { Ok(endpoint) }.boxed_local()
            }));
            let integration = Ableton::new(options);
            let connection = integration.connection.clone();
            connection.start(Signal::new()).await.unwrap();
            connection.tools().unwrap().refresh(Signal::new()).await.unwrap();
            connection.available.set(true);
            connection.epoch.set(Some(7.));
            let old = {
                let mut book = connection.references.borrow_mut();
                for reference in ["7:track:0", "7:track:1"] {
                    book.refs.insert(reference.into(), "track".into());
                }
                book.short_ref("7:track:1")
            };
            let result = integration
                .mutations
                .make_changes(
                    json!({"steps":[{"tool":"group_tracks","input":{"trackRefs":["7:track:0","7:track:1"]}}]}).as_object().unwrap().clone(),
                    Signal::new(),
                )
                .await
                .unwrap();
            assert!(!result.is_error, "{}", result.text);
            assert_eq!(integration.history.entries.borrow().len(), 1);
            let entry = integration.history.entries.borrow().values().next().unwrap().borrow().clone();
            assert_eq!(entry.record.title, "Grouped 2 tracks");
            // The group track went in at the first one's place, and the grouped tracks moved down one: their refs and
            // names moved with them (#261), and the new group's ref is current.
            let book = connection.references.borrow();
            assert_eq!(book.refs.keys().cloned().collect::<Vec<_>>(), ["7:track:1", "7:track:2", "7:track:0"]);
            assert_eq!(book.lengthen(&json!({"trackRef":old}))["trackRef"], "7:track:2");
            assert!(!endpoint.calls.borrow().iter().any(|call| call == "live_mixer_preview"));
        })
        .await;
}
struct LoadFixture;
#[async_trait(?Send)]
impl McpEndpoint for LoadFixture {
    fn pid(&self) -> Option<u32> {
        None
    }
    fn server_info(&self) -> Option<Implementation> {
        Some(serde_json::from_value(json!({"name":"fixture","version":"1.0.89"})).unwrap())
    }
    async fn list(&self, _: Option<&str>, _: Signal) -> Result<ListToolsResult, RuntimeError> {
        // The preview offers what a bridge's preview takes from its host only (preserveSelection), as Live's does.
        let schema = |name: &str| {
            if name == "live_browser_load_preview" {
                json!({"type":"object","properties":{"itemId":{"type":"string"},"trackRef":{"type":"string"},"preserveSelection":{"type":"boolean"}}})
            } else {
                json!({"type":"object"})
            }
        };
        Ok(serde_json::from_value(json!({"tools":(["live_status","live_browser_load_preview","live_browser_load_apply"].iter().map(|name|json!({"name":name,"inputSchema":schema(name)})).collect::<Vec<_>>())})).unwrap())
    }
    async fn call(&self, name: &str, _: JsonObject, _: Signal) -> Result<CallToolResult, RuntimeError> {
        let body = match name {
            "live_status" => json!({"connected":true,"adapter":"real-live","epoch":7}),
            "live_browser_load_preview" => {
                json!({"transactionId":"load1","epoch":7,"confirmation":"apply","undoable":true,"proposed":{"itemId":"audio_effects/Reverb"}})
            }
            // The bridge's applied answer names Live's identity for the device it loaded.
            "live_browser_load_apply" => {
                json!({"state":"applied","undoable":true,"deviceObjectIdentity":"obj-42","loaded":{"name":"Reverb"}})
            }
            _ => panic!("unexpected call: {name}"),
        };
        Ok(serde_json::from_value(json!({"content":[{"type":"text","text":body.to_string()}],"structuredContent":body})).unwrap())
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
#[tokio::test(flavor = "current_thread")]
async fn a_loads_identity_and_its_tool_reach_history() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let mut options = AbletonOptions::new(Rc::new(|_, _| {}));
            options.connect = Some(Rc::new(move |_| {
                let endpoint: Rc<dyn McpEndpoint> = Rc::new(LoadFixture);
                async move { Ok(endpoint) }.boxed_local()
            }));
            let integration = Ableton::new(options);
            let connection = integration.connection.clone();
            connection.start(Signal::new()).await.unwrap();
            connection.tools().unwrap().refresh(Signal::new()).await.unwrap();
            connection.available.set(true);
            connection.epoch.set(Some(7.));
            connection.references.borrow_mut().refs.insert("7:track:0".into(), "track".into());
            // Keeping Live's selection is listening's own cleanup: the model's load_device never offers it.
            let load = integration.definitions().into_iter().find(|tool| tool.name() == "load_device").unwrap().input_schema();
            assert!(load["properties"].get("itemId").is_some() && load["properties"].get("preserveSelection").is_none(), "{load:?}");
            let result = integration
                .mutations
                .make_changes(
                    json!({"steps":[{"tool":"load_device","input":{"trackRef":"7:track:0","itemId":"audio_effects/Reverb"}}]})
                        .as_object()
                        .unwrap()
                        .clone(),
                    Signal::new(),
                )
                .await
                .unwrap();
            assert!(!result.is_error, "{}", result.text);
            let entry = integration.history.entries.borrow().values().next().unwrap().borrow().clone();
            // What a take-back may remove in its place if Live won't undo it, and a change that can be heard.
            assert_eq!(entry.created.as_deref(), Some("obj-42"));
            assert_eq!(entry.tool.as_deref(), Some("load_device"));
            assert!(entry.audible());
            // A rename can't be heard, whatever its family; one read back from disk goes by its family.
            let mut renamed = entry.clone();
            renamed.tool = Some("rename".into());
            assert!(!renamed.audible());
            renamed.tool = None;
            assert!(renamed.audible(), "a device change read back from disk counts as heard");
        })
        .await;
}

/// A bridge whose Browser lists a device only after it's been asked a few times, as Live's does a file just written.
struct BrowserFixture {
    calls: RefCell<Vec<String>>,
    listed_after: usize,
}
#[async_trait(?Send)]
impl McpEndpoint for BrowserFixture {
    fn pid(&self) -> Option<u32> {
        None
    }
    fn server_info(&self) -> Option<Implementation> {
        Some(serde_json::from_value(json!({"name":"fixture","version":"1.0.89"})).unwrap())
    }
    async fn list(&self, _: Option<&str>, _: Signal) -> Result<ListToolsResult, RuntimeError> {
        Ok(serde_json::from_value(json!({"tools":(["live_status","live_browser_load_preview","live_browser_load_apply","live_browser_inspect"].iter().map(|name|json!({"name":name,"inputSchema":{"type":"object"}})).collect::<Vec<_>>())})).unwrap())
    }
    async fn call(&self, name: &str, _: JsonObject, _: Signal) -> Result<CallToolResult, RuntimeError> {
        if name != "live_status" {
            self.calls.borrow_mut().push(name.into());
        }
        let inspected = self.calls.borrow().iter().filter(|call| *call == "live_browser_inspect").count();
        let (body, error) = match name {
            "live_status" => (json!({"connected":true,"adapter":"real-live","epoch":7}), false),
            "live_browser_inspect" if inspected <= self.listed_after => (json!({"error":"Item not found"}), true),
            "live_browser_inspect" => (json!({"itemId":"user_library/Kumi/Audio Effects/Tape Wobble"}), false),
            "live_browser_load_preview" => (
                json!({"transactionId":"load1","epoch":7,"confirmation":"apply","undoable":true,"proposed":{"itemId":"user_library/Kumi/Audio Effects/Tape Wobble"}}),
                false,
            ),
            "live_browser_load_apply" => {
                (json!({"state":"applied","undoable":true,"deviceObjectIdentity":"obj-43","loaded":{"name":"Tape Wobble"}}), false)
            }
            _ => panic!("unexpected call: {name}"),
        };
        Ok(serde_json::from_value(json!({"content":[{"type":"text","text":body.to_string()}],"structuredContent":body,"isError":error}))
            .unwrap())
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
#[tokio::test(flavor = "current_thread")]
async fn a_device_a_background_job_wrote_loads_once_lives_browser_lists_it() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let endpoint = Rc::new(BrowserFixture { calls: RefCell::default(), listed_after: 2 });
            let mut options = AbletonOptions::new(Rc::new(|_, _| {}));
            options.connect = Some(Rc::new({
                let endpoint = endpoint.clone();
                move |_| {
                    let endpoint: Rc<dyn McpEndpoint> = endpoint.clone();
                    async move { Ok(endpoint) }.boxed_local()
                }
            }));
            let integration = Ableton::new(options);
            let connection = integration.connection.clone();
            connection.start(Signal::new()).await.unwrap();
            connection.tools().unwrap().refresh(Signal::new()).await.unwrap();
            connection.available.set(true);
            connection.epoch.set(Some(7.));
            connection.references.borrow_mut().refs.insert("7:track:0".into(), "track".into());
            // A job wrote it, without waiting for the Browser; the answer loads it at once.
            let item = "user_library/Kumi/Audio Effects/Tape Wobble";
            integration.mutations.made.borrow_mut().written_unlisted(item);
            let result = integration
                .mutations
                .make_changes(
                    json!({"steps":[{"tool":"load_device","input":{"trackRef":"7:track:0","itemId":item}}]}).as_object().unwrap().clone(),
                    Signal::new(),
                )
                .await
                .unwrap();
            assert!(!result.is_error, "{}", result.text);
            assert_eq!(
                *endpoint.calls.borrow(),
                [
                    "live_browser_inspect",
                    "live_browser_inspect",
                    "live_browser_inspect",
                    "live_browser_load_preview",
                    "live_browser_load_apply"
                ]
            );
            assert!(!integration.mutations.made.borrow().unlisted(item));
            // Once listed, a later load doesn't ask again.
            integration.mutations.made.borrow_mut().listed(item);
            endpoint.calls.borrow_mut().clear();
            let again = integration
                .mutations
                .make_changes(
                    json!({"steps":[{"tool":"load_device","input":{"trackRef":"7:track:0","itemId":item}}]}).as_object().unwrap().clone(),
                    Signal::new(),
                )
                .await
                .unwrap();
            assert!(!again.is_error, "{}", again.text);
            assert_eq!(*endpoint.calls.borrow(), ["live_browser_load_preview", "live_browser_load_apply"]);
        })
        .await;
}

#[test]
fn oracle_comparisons_set_aside_only_a_change_records_picture() {
    let record = |title: &str| json!({"id":"c1","family":"tempo","title":title,"state":"applied","at":1});
    let mut pictured = record("Tempo 120 → 124 BPM");
    pictured["picture"] = json!({"kind":"values","values":[{"name":"Tempo","to":124}]});
    // The same record with and without its picture (or its plan's run) compares equal;
    assert_eq!(normalized(&json!([pictured.clone()])), normalized(&json!([record("Tempo 120 → 124 BPM")])));
    let mut batched = record("Tempo 120 → 124 BPM");
    batched["batch"] = json!("p1:set_tempo");
    assert_eq!(normalized(&batched), normalized(&record("Tempo 120 → 124 BPM")));
    // any other difference still fails, picture or not;
    let mut other = record("Tempo 120 → 130 BPM");
    other["picture"] = pictured["picture"].clone();
    assert_ne!(normalized(&pictured), normalized(&other));
    // and a "picture" that isn't on a change record stays.
    assert_ne!(normalized(&json!({"picture":1})), normalized(&json!({})));
}

#[test]
fn oracle_comparisons_set_aside_only_what_a_watch_says_to_save() {
    let watch = |added: &str, save: bool| {
        let mut said = json!({"watched":"0 s","changes":[{"added":added}]});
        if save {
            said["save"] = json!("save_recipe takes its steps");
        }
        json!({"isError":false,"text":stringify(&said)})
    };
    // The same watch with and without it compares equal;
    assert_eq!(normalized(&watch("track", true)), normalized(&watch("track", false)));
    // any other difference still fails, whether it's there or not;
    assert_ne!(normalized(&watch("track", true)), normalized(&watch("clip", false)));
    assert_ne!(normalized(&watch("track", true)), normalized(&watch("clip", true)));
    // and a "save" in anything but a watch's answer stays.
    assert_ne!(normalized(&json!({"save":1})), normalized(&json!({})));
    let answer = |said: Value| json!({"isError":false,"text":stringify(&said)});
    assert_ne!(normalized(&answer(json!({"made":"Arp","save":1}))), normalized(&answer(json!({"made":"Arp"}))));
}

/// A bridge that answers each preview and apply as the test says (`answer`), and lists the tools the test names: any other
/// it refuses.
struct PictureFixture {
    tools: Vec<&'static str>,
    answer: Box<dyn Fn(&str, &JsonObject) -> CallToolResult>,
    calls: Rc<RefCell<Vec<String>>>,
}
#[async_trait(?Send)]
impl McpEndpoint for PictureFixture {
    fn pid(&self) -> Option<u32> {
        None
    }
    fn server_info(&self) -> Option<Implementation> {
        Some(serde_json::from_value(json!({"name":"fixture","version":"1.0.99"})).unwrap())
    }
    async fn list(&self, _: Option<&str>, _: Signal) -> Result<ListToolsResult, RuntimeError> {
        let tools: Vec<Value> = self
            .tools
            .iter()
            .map(|name| {
                let schema = if *name == "live_drum_pad_preview" {
                    json!({"type":"object","properties":{"action":{"enum":["load-sample","load-samples"]}}})
                } else if *name == "live_device_parameter_preview" {
                    json!({"type":"object","properties":{"values":{"type":"array"}}})
                } else {
                    json!({"type":"object"})
                };
                json!({"name":name,"inputSchema":schema})
            })
            .collect();
        Ok(serde_json::from_value(json!({ "tools": tools })).unwrap())
    }
    async fn call(&self, name: &str, args: JsonObject, _: Signal) -> Result<CallToolResult, RuntimeError> {
        self.calls.borrow_mut().push(name.to_owned());
        if !self.tools.contains(&name) {
            return Ok(serde_json::from_value(json!({"content":[{"type":"text","text":"unknown tool"}],"isError":true})).unwrap());
        }
        if name == "live_status" {
            let body = json!({"connected":true,"adapter":"real-live","epoch":7});
            Ok(serde_json::from_value(json!({"content":[{"type":"text","text":body.to_string()}],"structuredContent":body})).unwrap())
        } else {
            Ok((self.answer)(name, &args))
        }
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

async fn pictured(
    tools: Vec<&'static str>,
    answer: impl Fn(&str, &JsonObject) -> Value + 'static,
    refs: &[(&str, &str)],
    calls: Rc<RefCell<Vec<String>>>,
) -> Rc<Ableton> {
    pictured_reply(
        HostPolicy::standalone(),
        tools,
        move |name, args| {
            let body = answer(name, args);
            serde_json::from_value(json!({"content":[{"type":"text","text":body.to_string()}],"structuredContent":body})).unwrap()
        },
        refs,
        calls,
    )
    .await
}

/// Live's integration on a `PictureFixture`, connected, with the refs a test's changes name.
/// The tools it was called with go to `calls`.
async fn pictured_reply(
    policy: HostPolicy,
    tools: Vec<&'static str>,
    answer: impl Fn(&str, &JsonObject) -> CallToolResult + 'static,
    refs: &[(&str, &str)],
    calls: Rc<RefCell<Vec<String>>>,
) -> Rc<Ableton> {
    let endpoint: Rc<dyn McpEndpoint> = Rc::new(PictureFixture { tools, answer: Box::new(answer), calls });
    let mut options = AbletonOptions::new(Rc::new(|_, _| {}));
    options.policy = policy;
    options.connect = Some(Rc::new(move |_| {
        let endpoint = endpoint.clone();
        async move { Ok(endpoint) }.boxed_local()
    }));
    let integration = Ableton::new(options);
    let connection = integration.connection.clone();
    connection.start(Signal::new()).await.unwrap();
    connection.tools().unwrap().refresh(Signal::new()).await.unwrap();
    connection.available.set(true);
    connection.epoch.set(Some(7.));
    for (reference, kind) in refs {
        connection.references.borrow_mut().refs.insert((*reference).into(), (*kind).into());
    }
    integration
}

fn plan(steps: Value) -> JsonObject {
    json!({ "steps": steps }).as_object().unwrap().clone()
}

/// The newest change's picture.
fn newest_picture(integration: &Ableton) -> Option<kumi_types::contracts::ChangePicture> {
    integration.history.entries.borrow().values().last().unwrap().borrow().record.picture.clone()
}

/// A lane is named, on its parameter's range, as the bridge's preview read the parameter; a bridge that doesn't say
/// leaves it to what discovery read. Live's points after the change are drawn as the apply answered them.
#[tokio::test(flavor = "current_thread")]
async fn a_lane_is_named_by_the_preview_or_else_by_discovery() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let (clip, parameter) = ("7:clip:0:0", "7:parameter:7:device:0:0:3");
            let says = Rc::new(Cell::new(true));
            let told = says.clone();
            let integration = pictured(
                vec!["live_status", "live_automation_preview", "live_automation_apply"],
                move |name, _| match name {
                    "live_automation_preview" => {
                        let mut preview = json!({"transactionId":"a1","epoch":7,"confirmation":"apply","action":"insert",
                            "current":{"exists":true,"points":[{"time":0,"value":0}]}});
                        if told.get() {
                            preview["parameter"] = json!({"name":"Filter Freq","min":-1,"max":135});
                        }
                        preview
                    }
                    "live_automation_apply" => json!({"transactionId":"a1","state":"applied","result":{},
                        "envelope":{"exists":true,"points":[{"time":0,"value":0},{"time":4,"value":0.75}]}}),
                    _ => json!({}),
                },
                &[(clip, "clip"), (parameter, "parameter")],
                Rc::default(),
            )
            .await;
            // Discovery read it by Live's own name, on 0–1.
            let discovered = kumi_agent::core::refs::KnownParameter { name: "Frequency".into(), min: 0., max: 1. };
            integration.connection.references.borrow_mut().parameters.insert(parameter.into(), discovered);
            let draw = json!([{"tool":"set_automation","input":{"action":"insert","clipRef":clip,"parameterRef":parameter,
                "points":[{"time":4,"value":0.8}]}}]);
            let lane = |integration: &Ableton| match newest_picture(integration) {
                Some(kumi_types::contracts::ChangePicture::Automation { parameter, min, max, after, .. }) => (parameter, min, max, after),
                other => panic!("{other:?}"),
            };
            let result = integration.mutations.make_changes(plan(draw.clone()), Signal::new()).await.unwrap();
            assert!(!result.is_error, "{}", result.text);
            assert_eq!(lane(&integration), ("Filter Freq".into(), -1., 135., vec![[0., 0.], [4., 0.75]]), "the preview's, not discovery's");
            says.set(false);
            let result = integration.mutations.make_changes(plan(draw), Signal::new()).await.unwrap();
            assert!(!result.is_error, "{}", result.text);
            assert_eq!(lane(&integration), ("Frequency".into(), 0., 1., vec![[0., 0.], [4., 0.75]]), "discovery's");
        })
        .await;
}

/// New tracks are drawn among the Set's; a plan's change across tracks marks each record with its run.
#[tokio::test(flavor = "current_thread")]
async fn new_tracks_have_their_picture_and_a_plans_run_is_marked() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let tools = vec![
                "live_status",
                "live_session_structure_preview",
                "live_session_structure_apply",
                "live_mixer_preview",
                "live_mixer_apply",
            ];
            let calls: Rc<RefCell<Vec<String>>> = Rc::default();
            let integration = pictured(
                tools,
                |name, args| match name {
                    "live_session_structure_preview" => json!({"transactionId":"s1","epoch":7,"confirmation":"apply",
                        "prior":{"tracks":[{"ref":"7:track:0","name":"Drums","kind":"midi","index":0},
                            {"ref":"7:track:1","name":"Bass","kind":"midi","index":1}],"scenes":[]},
                        "proposed":[{"kind":"track","trackKind":"midi","name":"Pad"}]}),
                    "live_session_structure_apply" => json!({"transactionId":"s1","state":"applied",
                        "created":[{"ref":"7:track:2","kind":"track","name":"Pad"}]}),
                    "live_mixer_preview" => json!({"transactionId":format!("m-{}", args["trackRef"]),"epoch":7,"confirmation":"apply",
                        "trackRef":args["trackRef"],"prior":{"mute":false},"proposed":{"mute":true}}),
                    "live_mixer_apply" => json!({"transactionId":args["transactionId"],"state":"applied"}),
                    _ => json!({}),
                },
                &[("7:track:0", "track"), ("7:track:1", "track")],
                calls.clone(),
            )
            .await;
            let add = json!([{"tool":"add_tracks_and_scenes","input":{"tracks":[{"type":"midi","name":"Pad"}]}}]);
            let result = integration.mutations.make_changes(plan(add), Signal::new()).await.unwrap();
            assert!(!result.is_error, "{} {:?}", result.text, calls.borrow());
            let Some(kumi_types::contracts::ChangePicture::Tracks { tracks, .. }) = newest_picture(&integration) else {
                panic!("{:?}", newest_picture(&integration))
            };
            let marks: Vec<(&str, bool)> = tracks.iter().map(|track| (track.name.as_str(), track.mark.is_some())).collect();
            assert_eq!(marks, [("Drums", false), ("Bass", false), ("Pad", true)], "among the Set's tracks as the preview read them");
            let mute = json!([{"tool":"set_mixer","input":{"trackRef":"7:track:0","mute":true}},
                {"tool":"set_mixer","input":{"trackRef":"7:track:1","mute":true}}]);
            let result = integration.mutations.make_changes(plan(mute), Signal::new()).await.unwrap();
            assert!(!result.is_error, "{}", result.text);
            let batches: Vec<Option<String>> =
                integration.history.entries.borrow().values().map(|entry| entry.borrow().record.batch.clone()).collect();
            let [Some(made), Some(first), Some(second)] = batches.as_slice() else { panic!("{batches:?}") };
            assert_eq!(first, second, "one run across the two tracks");
            assert!(first.ends_with(":set_mixer") && made.ends_with(":add_tracks_and_scenes") && made != first, "{batches:?}");
        })
        .await;
}

/// A bridge listing what Live's menus (Hands) are offered with.
struct MenusFixture;
#[async_trait(?Send)]
impl McpEndpoint for MenusFixture {
    fn pid(&self) -> Option<u32> {
        None
    }
    fn server_info(&self) -> Option<Implementation> {
        Some(serde_json::from_value(json!({"name":"fixture","version":"1.0.89"})).unwrap())
    }
    async fn list(&self, _: Option<&str>, _: Signal) -> Result<ListToolsResult, RuntimeError> {
        let tools = ["live_status", "live_selection_preview"].map(|name| json!({"name":name,"inputSchema":{"type":"object"}}));
        Ok(serde_json::from_value(json!({ "tools": tools })).unwrap())
    }
    async fn call(&self, name: &str, _: JsonObject, _: Signal) -> Result<CallToolResult, RuntimeError> {
        assert_eq!(name, "live_status", "only a look");
        let body = json!({"connected":true,"adapter":"real-live","epoch":7});
        Ok(serde_json::from_value(json!({"content":[{"type":"text","text":body.to_string()}],"structuredContent":body})).unwrap())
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
/// A plugin host never drives Live's menus: live_command isn't offered to it even with Hands able to open, as it is to
/// standalone Kumi.
#[tokio::test(flavor = "current_thread")]
async fn a_plugin_host_is_never_offered_lives_menus() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let temporary = std::env::temp_dir();
            let plugin = HostPolicy::plugin(
                temporary.join("kumi-menus-listen"),
                temporary.join("kumi-menus-quarantine"),
                temporary.join("kumi-menus-variations"),
            );
            for (policy, offered) in [(HostPolicy::standalone(), true), (plugin, false)] {
                let mut context = IntegrationContext::new(Rc::new(|_, _| {}));
                context.policy = policy;
                let mut options = AbletonOptions::with_context(context);
                options.connect = Some(Rc::new(|_| async { Ok(Rc::new(MenusFixture) as Rc<dyn McpEndpoint>) }.boxed_local()));
                options.hands = Some(HandsSetup::Open(Rc::new(|| async { Ok(None) }.boxed_local())));
                let integration = Ableton::new(options);
                let connection = integration.connection.clone();
                connection.start(Signal::new()).await.unwrap();
                connection.tools().unwrap().refresh(Signal::new()).await.unwrap();
                let names: Vec<String> = integration.definitions().iter().map(|tool| tool.name().to_string()).collect();
                assert_eq!(names.iter().any(|name| name == "live_command"), offered, "{names:?}");
            }
        })
        .await;
}

/// A bridge that loads a device and takes it out again, offering Live's undo steps or not, its undo working or failing:
/// the calls it was sent, in order.
struct UndoFixture {
    steps: bool,
    undo_fails: bool,
    calls: RefCell<Vec<String>>,
}
#[async_trait(?Send)]
impl McpEndpoint for UndoFixture {
    fn pid(&self) -> Option<u32> {
        None
    }
    fn server_info(&self) -> Option<Implementation> {
        Some(serde_json::from_value(json!({"name":"fixture","version":"1.0.89"})).unwrap())
    }
    async fn list(&self, _: Option<&str>, _: Signal) -> Result<ListToolsResult, RuntimeError> {
        let mut tools = vec!["live_status", "live_browser_load_preview", "live_browser_load_apply", "live_undo"];
        if self.steps {
            tools.extend(["live_undo_step_begin", "live_undo_step_end"]);
        }
        let tools: Vec<Value> = tools.iter().map(|name| json!({"name":name,"inputSchema":{"type":"object"}})).collect();
        Ok(serde_json::from_value(json!({ "tools": tools })).unwrap())
    }
    async fn call(&self, name: &str, _: JsonObject, _: Signal) -> Result<CallToolResult, RuntimeError> {
        self.calls.borrow_mut().push(name.to_string());
        let (body, error) = match name {
            "live_status" => (json!({"connected":true,"adapter":"real-live","epoch":7}), false),
            "live_browser_load_preview" => (
                json!({"transactionId":"load1","epoch":7,"confirmation":"apply","undoable":true,"proposed":{"itemId":"audio_effects/Reverb"}}),
                false,
            ),
            "live_browser_load_apply" => {
                (json!({"state":"applied","undoable":true,"deviceObjectIdentity":"obj-42","loaded":{"name":"Reverb"}}), false)
            }
            "live_undo" if self.undo_fails => (json!({"reason":"Live refused to remove the device"}), true),
            "live_undo" => (json!({"transactionId":"load1","state":"undone"}), false),
            "live_undo_step_begin" => (json!({"open":true,"stepId":"undo_step_1"}), false),
            "live_undo_step_end" => (json!({"closed":true,"stepId":"undo_step_1"}), false),
            _ => (json!({"reason":format!("{name} isn't this fixture's")}), true),
        };
        Ok(serde_json::from_value(json!({"content":[{"type":"text","text":body.to_string()}],"structuredContent":body,"isError":error}))
            .unwrap())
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

/// Kumi's undo of a device it loaded takes it out inside one Live undo step, closed even when the undo fails, so Live's
/// own undo after it stays sound (#1101); with no Live undo step to open, it removes nothing and says Live's undo will.
#[tokio::test(flavor = "current_thread")]
async fn kumis_undo_of_a_device_it_loaded_runs_inside_one_live_undo_step_or_not_at_all() {
    tokio::task::LocalSet::new()
        .run_until(async {
            for (steps, undo_fails) in [(true, false), (true, true), (false, false)] {
                let fixture = Rc::new(UndoFixture { steps, undo_fails, calls: RefCell::new(vec![]) });
                let endpoint = fixture.clone();
                let mut options = AbletonOptions::new(Rc::new(|_, _| {}));
                options.connect = Some(Rc::new(move |_| {
                    let endpoint: Rc<dyn McpEndpoint> = endpoint.clone();
                    async move { Ok(endpoint) }.boxed_local()
                }));
                let integration = Ableton::new(options);
                let connection = integration.connection.clone();
                connection.start(Signal::new()).await.unwrap();
                connection.tools().unwrap().refresh(Signal::new()).await.unwrap();
                connection.available.set(true);
                connection.epoch.set(Some(7.));
                connection.references.borrow_mut().refs.insert("7:track:0".into(), "track".into());
                let steps_in = json!({"steps":[{"tool":"load_device","input":{"trackRef":"7:track:0","itemId":"audio_effects/Reverb"}}]});
                let made = integration.mutations.make_changes(steps_in.as_object().unwrap().clone(), Signal::new()).await.unwrap();
                assert!(!made.is_error, "{}", made.text);
                let id = integration.history.entries.borrow().values().next().unwrap().borrow().record.id.clone();
                fixture.calls.borrow_mut().clear();
                let undone = integration.history.undo(&id, Signal::new(), false).await.unwrap();
                let calls = fixture.calls.borrow().clone();
                let sent = |name: &str| calls.iter().position(|call| call == name);
                match (steps, undo_fails) {
                    (true, false) => {
                        assert!(!undone.is_error, "{}", undone.text);
                        let (begin, undo, end) = (sent("live_undo_step_begin"), sent("live_undo"), sent("live_undo_step_end"));
                        assert!(begin.is_some() && begin < undo && undo < end, "{calls:?}");
                    }
                    (true, true) => {
                        assert!(
                            sent("live_undo").is_some() && sent("live_undo") < sent("live_undo_step_end"),
                            "closed after it failed: {calls:?}"
                        );
                    }
                    _ => {
                        assert!(undone.is_error && undone.text.contains("Cmd-Z"), "{}", undone.text);
                        assert_eq!(sent("live_undo"), None, "nothing removed: {calls:?}");
                    }
                }
            }
        })
        .await;
}

/// Every change that makes a device is one whose undo runs inside a Live undo step: a kind that produces a device is on
/// the list, and the list names only kinds Live has.
#[test]
fn every_change_that_makes_a_device_is_undone_inside_one_live_undo_step() {
    let applied =
        json!({"deviceRef":"7:device:0:1","created":{"ref":"7:device:0:1","deviceRef":"7:device:0:1"},"result":{"ref":"7:device:0:1"}});
    for kind in CHANGES.iter() {
        if kind.produces(applied.as_object().unwrap()).is_some_and(|made| made.kind == "device") {
            assert!(kind.makes_a_device(), "{} makes a device", kind.tool);
        }
    }
    for tool in MAKES_A_DEVICE {
        assert!(CHANGES.iter().any(|kind| kind.tool == tool), "{tool} isn't a change of Live's");
    }
}

/// A plugin never reaches the unguarded pad-clearing inverse (#1110); standalone keeps its existing undo,
/// inside #1112's Live undo step. Both the public single load and the internal batch obey the host policy.
#[tokio::test(flavor = "current_thread")]
async fn pad_loads_keep_standalone_undo_and_are_kept_only_for_a_plugin() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let dir = tempfile::tempdir().unwrap();
            let sample = dir.path().join("Pad.wav");
            std::fs::write(
                &sample,
                b"RIFF\x26\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x44\xac\x00\x00\x88\x58\x01\x00\x02\x00\x10\x00data\x02\x00\x00\x00\x00\x00",
            )
            .unwrap();
            for (policy, kept) in [
                (HostPolicy::standalone(), false),
                (
                    HostPolicy::plugin(
                        dir.path().join("listen"),
                        dir.path().join("quarantine"),
                        dir.path().join("variations"),
                    ),
                    true,
                ),
            ] {
                for tool in ["load_sample_to_pad", "load_samples_to_pads"] {
                    let calls = Rc::new(RefCell::new(Vec::new()));
                    let integration = pictured_reply(
                        policy.clone(),
                        vec![
                            "live_status",
                            "live_drum_pad_preview",
                            "live_drum_pad_apply",
                            "live_undo",
                            "live_undo_step_begin",
                            "live_undo_step_end",
                        ],
                        |name, args| {
                            let body = match name {
                                "live_drum_pad_preview" => {
                                    json!({"transactionId":"pad-load", "epoch":7, "confirmation":"apply", "undoable":true, "proposed":args})
                                }
                                "live_drum_pad_apply" => json!({"state":"applied", "undoable":true}),
                                "live_undo" => json!({"transactionId":"pad-load", "state":"undone"}),
                                "live_undo_step_begin" => json!({"open":true, "stepId":"undo-pad"}),
                                "live_undo_step_end" => json!({"closed":true, "stepId":"undo-pad"}),
                                _ => panic!("unexpected pad call: {name}"),
                            };
                            serde_json::from_value(json!({
                                "content":[{"type":"text", "text":body.to_string()}], "structuredContent":body
                            }))
                            .unwrap()
                        },
                        &[("7:device:0:0", "device")],
                        calls.clone(),
                    )
                    .await;
                    let mut input = json!({"deviceRef":"7:device:0:0"});
                    if tool == "load_sample_to_pad" {
                        input["note"] = json!(36);
                        input["sample"] = json!(sample);
                    } else {
                        input["pads"] = json!([{"note":36, "sample":sample}, {"note":38, "sample":sample}]);
                    }
                    let kind = CHANGES.iter().find(|kind| kind.tool == tool).unwrap();
                    let applied = integration.mutations.change(kind, input.as_object().unwrap().clone(), Signal::new(), true).await;
                    assert!(!applied.is_error, "{tool}: {}", applied.text);
                    assert_eq!(calls.borrow().iter().filter(|name| *name == "live_drum_pad_apply").count(), 1);
                    let id = {
                        let entries = integration.history.entries.borrow();
                        let entry = entries.values().next().unwrap().borrow();
                        assert_eq!(entry.record.state, if kept { ChangeState::Kept } else { ChangeState::Applied }, "{tool}");
                        entry.record.id.clone()
                    };
                    calls.borrow_mut().clear();
                    let result = integration.history.undo(&id, Signal::new(), false).await.unwrap();
                    if kept {
                        assert!(result.is_error, "{tool}: {}", result.text);
                        assert_eq!(result.record.unwrap().state, ChangeState::Kept, "{tool}");
                        assert!(calls.borrow().is_empty(), "no read, undo step or pad clear may reach Live: {tool}");
                    } else {
                        assert!(!result.is_error, "{tool}: {}", result.text);
                        assert_eq!(result.record.unwrap().state, ChangeState::Undone, "{tool}");
                        let calls = calls.borrow();
                        let sent = |name: &str| calls.iter().position(|call| call == name);
                        let (begin, undo, end) = (sent("live_undo_step_begin"), sent("live_undo"), sent("live_undo_step_end"));
                        assert!(begin.is_some() && begin < undo && undo < end, "{tool}: {calls:?}");
                    }
                }
            }
        })
        .await;
}

/// Explicit groups keep their own undo, with the single settings between them still applied together.
#[tokio::test(flavor = "current_thread")]
async fn parameter_batches_keep_the_values_the_plan_already_grouped() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let device = "7:device:0:0";
            let (drive, mix) = ("7:parameter:7:device:0:0:1", "7:parameter:7:device:0:0:2");
            let group =
                |a: f64, b: f64| json!({"deviceRef":device,"values":[{"parameterRef":drive,"value":a},{"parameterRef":mix,"value":b}]});
            for streamed in [false, true] {
                let previews = Rc::new(RefCell::new(Vec::new()));
                let seen = previews.clone();
                let integration = pictured(
                    vec!["live_status", "live_device_parameter_preview", "live_device_parameter_apply"],
                    move |name, args| match name {
                        "live_device_parameter_preview" => {
                            let mut seen = seen.borrow_mut();
                            seen.push(Value::Object(args.clone()));
                            json!({"transactionId":format!("tx{}",seen.len()),"epoch":7,"confirmation":"apply"})
                        }
                        "live_device_parameter_apply" => json!({"transactionId":args["transactionId"],"state":"applied"}),
                        _ => unreachable!(),
                    },
                    &[(device, "device"), (drive, "parameter"), (mix, "parameter")],
                    Rc::default(),
                )
                .await;
                let input = plan(json!([
                    {"tool":"set_device_parameter","input":group(0.1,0.2)},
                    {"tool":"set_device_parameter","input":{"deviceRef":device},"each":{"parameterRef":[drive,mix],"value":[0.3,0.4]}},
                    {"tool":"set_device_parameter","input":group(0.5,0.6)}
                ]));
                let result = if streamed {
                    let stream = integration.mutations.stream_changes(Signal::new(), Rc::new(|| {}));
                    stream.push(&serde_json::to_string(&input).unwrap());
                    stream.finish(Some(input)).await.unwrap()
                } else {
                    integration.mutations.make_changes(input, Signal::new()).await.unwrap()
                };
                assert!(!result.is_error, "{}", result.text);
                assert_eq!(*previews.borrow(), [group(0.1, 0.2), group(0.3, 0.4), group(0.5, 0.6)]);
                assert_eq!(integration.history.entries.borrow().len(), 3);
            }
            // Both refs are current, but the second belongs to a different device. Even with the
            // fast setter available, check the whole group before writing either parameter.
            let other = "7:parameter:7:device:0:1:2";
            let calls = Rc::new(RefCell::new(Vec::new()));
            let integration = pictured_reply(
                HostPolicy::standalone(),
                vec!["live_status", "live_run_python", "live_device_parameter_preview", "live_device_parameter_apply"],
                move |name, args| {
                    assert_eq!(name, "live_device_parameter_preview");
                    assert_eq!(args["values"][1]["parameterRef"], other);
                    serde_json::from_value(json!({"isError":true,"content":[{"type":"text","text":"not a child of this device"}]})).unwrap()
                },
                &[(device, "device"), (drive, "parameter"), (other, "parameter")],
                calls.clone(),
            )
            .await;
            let mut mixed = group(0.1, 0.2);
            mixed["values"][1]["parameterRef"] = json!(other);
            let input = plan(json!([{"tool":"set_device_parameter","input":mixed}]));
            let result = integration.mutations.make_changes(input, Signal::new()).await.unwrap();
            assert!(result.is_error, "{}", result.text);
            assert!(calls.borrow().iter().any(|call| call == "live_device_parameter_preview"));
            assert!(integration.history.entries.borrow().is_empty());
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn an_occupied_pad_refuses_a_whole_pad_batch_before_any_apply() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let dir = tempfile::tempdir().unwrap();
            let sample = dir.path().join("Pad.wav");
            std::fs::write(&sample, b"RIFF").unwrap();
            let calls = Rc::new(RefCell::new(Vec::new()));
            let previews = Rc::new(RefCell::new(Vec::new()));
            let seen = previews.clone();
            let integration = pictured_reply(
                HostPolicy::plugin(dir.path().join("listen"), dir.path().join("quarantine"), dir.path().join("variations")),
                vec!["live_status", "live_drum_pad_preview", "live_drum_pad_apply"],
                move |name, args| {
                    assert_eq!(name, "live_drum_pad_preview", "nothing may apply after an occupied pad was found");
                    seen.borrow_mut().push(args.clone());
                    serde_json::from_value(json!({
                        "content":[{"type":"text","text":"Pad D1 is occupied; load-samples needs empty pads."}],
                        "isError":true
                    }))
                    .unwrap()
                },
                &[("7:device:0:0", "device")],
                calls.clone(),
            )
            .await;
            let result = integration
                .mutations
                .make_changes(
                    plan(json!([
                        {"tool":"load_sample_to_pad", "input":{"deviceRef":"7:device:0:0", "note":36, "sample":sample}},
                        {"tool":"load_sample_to_pad", "input":{"deviceRef":"7:device:0:0", "note":38, "sample":sample}}
                    ])),
                    Signal::new(),
                )
                .await
                .unwrap();
            assert!(result.is_error, "{}", result.text);
            let previews = previews.borrow();
            assert_eq!(previews.len(), 1, "a refused batch must not be retried pad by pad");
            assert_eq!(previews[0]["action"], "load-samples");
            assert_eq!(
                previews[0]["pads"].as_array().unwrap().iter().map(|pad| pad["note"].as_u64().unwrap()).collect::<Vec<_>>(),
                [36, 38]
            );
            assert!(!calls.borrow().iter().any(|name| name == "live_drum_pad_apply"));
            assert!(integration.history.entries.borrow().is_empty(), "a refused batch must leave no applied pad");
        })
        .await;
}
