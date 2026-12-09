//! Replay full source-host file/transaction workflows against real native file staging.
#[path = "../support/drum_sampler.rs"]
mod drum_sampler;
#[path = "../support/kept_sent_files.rs"]
mod kept_sent_files;
kumi_testkit::fixture_paths!();
use ableton_mcp_server::{
    host::{helpers::canonical_mutation_identity, McpHost, McpHostOptions},
    live::*,
};
use kumi_common::abort::Signal;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::VecDeque,
    fs,
    io::{Read, Write},
    path::Path,
    rc::Rc,
    sync::LazyLock,
};
fn same(a: &Value, b: &Value, label: &str) {
    assert_eq!(canonical_mutation_identity(a).unwrap(), canonical_mutation_identity(b).unwrap(), "{label}");
}
fn clean(mut value: Value, root: &str) -> Value {
    if let Some(text) = value["result"]["content"][0]["text"].as_str() {
        if let Ok(body) = serde_json::from_str::<Value>(text) {
            value["result"]["content"][0]["text"] = body;
        }
    }
    fn walk(value: &mut Value, key: &str, root: &str) {
        static STAGE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"\$stage/[^/"\\\s]+/"#).unwrap());
        static PRESET: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r" [0-9a-f]{8}\.adv").unwrap());
        static MODIFIED: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"(<LastModDate Value=")[0-9]+"#).unwrap());
        if key == "expiresAt" && *value != 0 {
            *value = json!("$time");
            return;
        }
        if key == "mtimeMs" {
            *value = json!("$mtime");
            return;
        }
        match value {
            Value::String(text) => {
                if let Ok(mut inner @ (Value::Object(_) | Value::Array(_))) = serde_json::from_str::<Value>(text) {
                    let original = inner.clone();
                    walk(&mut inner, "", root);
                    if inner != original {
                        *text = kumi_common::js::json::stringify(&inner);
                    }
                    return;
                }
                if text.starts_with("drumpad_") {
                    *text = "$transaction".into();
                    return;
                }
                *text = fixture_paths::normalize_root(text, root, "$root");
                *text = text.replace("$root/managed", "$stage");
                *text = STAGE.replace_all(text, "$$stage/$$copy/").into_owned();
                *text = PRESET.replace_all(text, " $$nonce.adv").into_owned();
                *text = MODIFIED.replace_all(text, "${1}$$mtime").into_owned();
            }
            Value::Array(items) => {
                for item in items {
                    walk(item, "", root)
                }
            }
            Value::Object(items) => {
                for (key, item) in items {
                    walk(item, key, root)
                }
            }
            _ => {}
        }
    }
    walk(&mut value, "", root);
    value
}
#[test]
fn windows_staged_paths_inside_json_fences_are_normalized_after_decoding() {
    let root = r"C:\Users\fixture\Temp\drum";
    let payload = json!({"samplePath":format!(r"{root}\managed\nonce\demo.wav"),"name":r"quoted \ name"});
    let actual = clean(json!({"payload":payload,"fence":kumi_common::js::json::stringify(&payload)}), root);
    let expected = json!({"samplePath":"$stage/$copy/demo.wav","name":r"quoted \ name"});
    assert_eq!(actual, json!({"payload":expected,"fence":kumi_common::js::json::stringify(&expected)}));
}
fn expand(value: &Value, root: &str) -> Value {
    match value {
        Value::String(s) => json!(s.replace("$root", root)),
        Value::Array(a) => Value::Array(a.iter().map(|v| expand(v, root)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), expand(v, root))).collect()),
        _ => value.clone(),
    }
}
fn context(context: Option<&LiveOperationContext>) -> Value {
    let Some(c) = context else { return Value::Null };
    let mut out = json!({"deadline":c.deadline_ms.is_some()});
    if let Some(key) = &c.idempotency_key {
        out["idempotencyKey"] = json!(key)
    }
    if let Some(key) = &c.transaction_id {
        out["transactionId"] = json!(key)
    }
    out
}
struct Replay {
    root: String,
    status: RefCell<LiveStatus>,
    calls: RefCell<VecDeque<Value>>,
    label: RefCell<String>,
}
impl Replay {
    fn call(&self, method: &str, args: Value, c: Option<&LiveOperationContext>) -> Result<Value, LiveError> {
        let want = self.calls.borrow_mut().pop_front().unwrap_or_else(|| panic!("{}: unexpected {method}", self.label.borrow()));
        let actual = clean(json!({"method":method,"args":args,"context":context(c)}), &self.root);
        same(&actual, &json!({"method":want["method"],"args":want["args"],"context":want["context"]}), &self.label.borrow());
        if let Some(error) = want.get("error") {
            let text = error["message"].as_str().unwrap().to_string();
            Err(if error["kind"] == "not-dispatched" { LiveError::MutationNotDispatched(text) } else { LiveError::error(text) })
        } else {
            Ok(want["result"].clone())
        }
    }
}
impl LiveAdapter for Replay {
    fn status(&self) -> Result<LiveStatus, LiveError> {
        Ok(self.status.borrow().clone())
    }
    fn snapshot(&self) -> Result<LiveSnapshot, LiveError> {
        panic!("unexpected sync snapshot")
    }
    fn get(&self, _: &LiveRef) -> Result<Option<Value>, LiveError> {
        panic!("unexpected sync get")
    }
    fn invoke(&self, _: &LiveInvocation) -> Result<Value, LiveError> {
        panic!("unexpected sync invoke")
    }
    fn subscribe(&self, _: LiveListener) -> Result<Unsubscribe, LiveError> {
        Ok(Box::new(|| {}))
    }
    fn reconnect(&self) -> Result<LiveStatus, LiveError> {
        self.status()
    }
}
#[async_trait::async_trait(?Send)]
impl AsyncLiveAdapter for Replay {
    async fn snapshot_async(&self, c: Option<&LiveOperationContext>, r: Option<&LiveSnapshotRequest>) -> Result<LiveSnapshot, LiveError> {
        serde_json::from_value(self.call("snapshot", json!(r), c)?).map_err(|e| LiveError::error(e.to_string()))
    }
    async fn discover_async(&self, r: &LiveDiscoveryRequest, c: Option<&LiveOperationContext>) -> Result<LiveDiscoveryResult, LiveError> {
        serde_json::from_value(self.call("discover", json!(r), c)?).map_err(|e| LiveError::error(e.to_string()))
    }
    async fn get_async(&self, r: &LiveRef, c: Option<&LiveOperationContext>) -> Result<Option<Value>, LiveError> {
        self.call("get", json!(r), c).map(|v| (!v.is_null()).then_some(v))
    }
    async fn invoke_async(&self, i: &LiveInvocation, c: Option<&LiveOperationContext>) -> Result<Value, LiveError> {
        self.call("invoke", json!(i), c)
    }
    async fn reconnect_async(&self, _: Option<&LiveOperationContext>) -> Result<LiveStatus, LiveError> {
        self.status()
    }
    async fn close(&self) -> Result<(), LiveError> {
        Ok(())
    }
    fn has_refresh_status_async(&self) -> bool {
        true
    }
    async fn refresh_status_async(&self, c: Option<&LiveOperationContext>) -> Result<LiveStatus, LiveError> {
        serde_json::from_value(self.call("status", Value::Null, c)?).map_err(|e| LiveError::error(e.to_string()))
    }
}
fn mode(path: &Path) -> Value {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        json!(fs::metadata(path).unwrap().permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Value::Null
    }
}
fn writable(path: &Path) {
    let mut permissions = fs::metadata(path).unwrap().permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(0o600);
    }
    #[cfg(not(unix))]
    permissions.set_readonly(false);
    fs::set_permissions(path, permissions).unwrap();
}
fn staged_files(root: &Path) -> Value {
    fn visit(root: &Path, output: &mut Vec<Value>) {
        for entry in fs::read_dir(root).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                visit(&path, output)
            } else {
                let bytes = fs::read(&path).unwrap();
                output.push(json!({"name":entry.file_name().to_string_lossy(),"size":bytes.len(),"sha256":hex::encode(Sha256::digest(bytes)),"mode":mode(&path)}));
            }
        }
    }
    let mut values = vec![];
    visit(root, &mut values);
    values.sort_by_key(|v| v["name"].as_str().unwrap().to_string());
    json!(values)
}
fn presets(library: &Path, root: &str) -> Value {
    let folder = library.join("Kumi");
    if !folder.exists() {
        return json!({"exists":false,"files":[]});
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        let bytes = fs::read(entry.path()).unwrap();
        let mut xml = String::new();
        flate2::read::MultiGzDecoder::new(bytes.as_slice()).read_to_string(&mut xml).unwrap();
        files.push(clean(json!({"name":entry.file_name().to_string_lossy(),"xml":xml,"mode":mode(&entry.path())}), root));
    }
    files.sort_by_key(|v| v["name"].as_str().unwrap().to_string());
    json!({"exists":true,"files":files})
}
fn is_sha256_hex(value: &Value) -> bool {
    value.as_str().is_some_and(|s| s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}
fn strip_recorded_pad_fingerprints(record: &mut Value, at: &str) {
    let Some(object) = record.as_object_mut() else {
        return;
    };
    let action = object.get("payload").and_then(|p| p.get("action")).and_then(Value::as_str);
    let created = object.get("created").is_some();
    match (action, created) {
        (Some("load-sample" | "sample-chain"), true) => {
            let fp = object.remove("chainFingerprint").unwrap_or_else(|| panic!("{at}: missing chainFingerprint"));
            assert!(is_sha256_hex(&fp), "{at}: invalid chainFingerprint {fp}");
            assert!(!object.contains_key("chainFingerprints"), "{at}: unexpected chainFingerprints");
        }
        (Some("load-samples"), true) => {
            let fps = object.remove("chainFingerprints").unwrap_or_else(|| panic!("{at}: missing chainFingerprints"));
            let count = object["payload"]["pads"].as_array().map(Vec::len).unwrap_or(0);
            assert_eq!(fps.as_array().map(Vec::len), Some(count), "{at}: wrong chainFingerprints count");
            assert!(fps.as_array().unwrap().iter().all(is_sha256_hex), "{at}: invalid chainFingerprints {fps}");
            assert!(!object.contains_key("chainFingerprint"), "{at}: unexpected chainFingerprint");
        }
        _ => {
            assert!(!object.contains_key("chainFingerprint"), "{at}: unexpected chainFingerprint");
            assert!(!object.contains_key("chainFingerprints"), "{at}: unexpected chainFingerprints");
        }
    }
}
#[tokio::test(flavor = "current_thread")]
async fn drum_pad_workflows_preserve_source_loading_file_authority_and_recovery() {
    tokio::task::LocalSet::new()
        .run_until(async {
            // Unpacked whole, then parsed: serde_json reads a reader a byte at a time.
            let mut bytes = Vec::new();
            flate2::read::MultiGzDecoder::new(kumi_testkit::oracle_bytes("ableton-mcp-server/host-drum-pad-oracle.json.gz").as_slice())
                .read_to_end(&mut bytes)
                .unwrap();
            let fixture: Value = serde_json::from_slice(&bytes).unwrap();
            for case in fixture["cases"].as_array().unwrap() {
                let label = case["label"].as_str().unwrap();
                if std::env::var("KUMI_DRUM_PAD_CASE").ok().is_some_and(|v| v != label) {
                    continue;
                }
                let folder = tempfile::tempdir().unwrap();
                let root = folder.path().canonicalize().unwrap();
                #[cfg(windows)]
                let root = std::path::PathBuf::from(root.to_string_lossy().strip_prefix(r"\\?\").unwrap_or(&root.to_string_lossy()));
                let root_text = root.to_string_lossy().into_owned();
                let stage = root.join("managed");
                fs::create_dir(&stage).unwrap();
                let library = root.join("library");
                fs::create_dir(&library).unwrap();
                let resources = root.join("resources");
                if let Some(template) = case["template"].as_str() {
                    let destination = resources.join("Core Library/Defaults/Instruments");
                    fs::create_dir_all(&destination).unwrap();
                    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
                    encoder.write_all(template.as_bytes()).unwrap();
                    fs::write(destination.join("Drum Sampler.adv"), encoder.finish().unwrap()).unwrap();
                }
                for file in case["files"].as_array().unwrap() {
                    let path = root.join(file["name"].as_str().unwrap());
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    if let Some(link) = file["link"].as_str() {
                        #[cfg(unix)]
                        std::os::unix::fs::symlink(root.join(link), path).unwrap();
                        #[cfg(windows)]
                        std::os::windows::fs::symlink_file(root.join(link), path).unwrap();
                    } else if file["directory"] == true {
                        fs::create_dir_all(path).unwrap()
                    } else {
                        fs::write(&path, hex::decode(file["hex"].as_str().unwrap_or("")).unwrap()).unwrap();
                        if let Some(size) = file["size"].as_u64() {
                            fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(size).unwrap();
                        }
                    }
                }
                let adapter = Rc::new(Replay {
                    root: root_text.clone(),
                    status: RefCell::new(serde_json::from_value(case["steps"][0]["status"].clone()).unwrap()),
                    calls: Default::default(),
                    label: RefCell::new(label.into()),
                });
                let host = Rc::new(
                    McpHost::new(
                        adapter.clone(),
                        McpHostOptions {
                            import_staging_dir: Some(stage.to_string_lossy().into_owned()),
                            user_library_dir: Some(library.to_string_lossy().into_owned()),
                            live_resources_dir: Some(resources.to_string_lossy().into_owned()),
                            ..Default::default()
                        },
                    )
                    .unwrap(),
                );
                let mut tx = None::<String>;
                let mut kept = kept_sent_files::Kept::default();
                for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
                    let at = format!("{label} step {index}");
                    *adapter.label.borrow_mut() = at.clone();
                    *adapter.status.borrow_mut() = serde_json::from_value(step["status"].clone()).unwrap();
                    *adapter.calls.borrow_mut() = step["calls"].as_array().unwrap().clone().into();
                    if let Some(change) = step["change"].as_str() {
                        let record = host.transaction_record(tx.as_ref().unwrap()).unwrap();
                        let path = record.borrow()["payload"]["samplePath"]
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| record.borrow()["payload"]["pads"][0]["samplePath"].as_str().unwrap_or("").to_string());
                        match change {
                            "source-edit" => fs::write(root.join("demo.wav"), b"unauthorized changed source").unwrap(),
                            "staged-edit" => {
                                writable(Path::new(&path));
                                fs::write(&path, b"tampered bytes").unwrap()
                            }
                            "staged-remove" => fs::remove_file(path).unwrap(),
                            "staged-asd" => {
                                let asd = format!("{path}.asd");
                                fs::write(&asd, b"analysis").unwrap();
                                let name = Path::new(&asd).file_name().unwrap().to_string_lossy().into_owned();
                                let sha256 = hex::encode(Sha256::digest(b"analysis"));
                                kept.beside(json!({"name":name,"size":8,"sha256":sha256,"mode":mode(Path::new(&asd))}));
                            }
                            "expire" | "expire-sweep" => record.borrow_mut()["expiresAt"] = json!(0),
                            _ => panic!("unknown change"),
                        }
                    }
                    let action = step["action"].as_str().unwrap();
                    let mut params = expand(&step["args"], &root_text);
                    if matches!(action, "apply" | "undo" | "finalize") {
                        params["transactionId"] = json!(tx.as_ref().unwrap())
                    }
                    let signal = Signal::new();
                    if step["abort"] == true {
                        signal.cancel()
                    }
                    let result = match action {
                        "preview" => host.live_drum_pad_preview_async(&json!(1), &params).await,
                        "project" => host.live_project_import_async(&json!(1), &params).await,
                        "apply" => host.live_drum_pad_apply_async(&json!(1), &params, Some(&signal)).await.unwrap_or(Value::Null),
                        "undo" => host
                            .with_undo_watch(&json!(1), &params, async {
                                Ok(host.undo_drum_pad_async(&json!(1), &params, Some(&signal)).await)
                            })
                            .await
                            .unwrap(),
                        "finalize" => host.live_recovery_finalize_async(&json!(1), &params).await.unwrap(),
                        _ => panic!("unknown action"),
                    };
                    if action == "preview" {
                        tx = result["result"]["content"][0]["text"]
                            .as_str()
                            .and_then(|s| serde_json::from_str::<Value>(s).ok())
                            .and_then(|v| v["transactionId"].as_str().map(str::to_string));
                    }
                    same(&clean(result, &root_text), &step["result"], &at);
                    let mut record =
                        tx.as_ref().and_then(|tx| host.transaction_record(tx)).map(|t| t.borrow().clone()).unwrap_or(Value::Null);
                    strip_recorded_pad_fingerprints(&mut record, &at);
                    same(&clean(record, &root_text), &step["record"], &format!("{at} record"));
                    assert!(adapter.calls.borrow().is_empty(), "{at}: {} remaining adapter calls", adapter.calls.borrow().len());
                    let expected_files = kept.files(&step["files"], &step["record"]["state"]);
                    #[cfg(windows)]
                    let expected_files = {
                        let mut files = expected_files;
                        for file in files.as_array_mut().unwrap() {
                            file["mode"] = Value::Null;
                        }
                        files
                    };
                    same(&staged_files(&stage), &expected_files, &format!("{at} files"));
                    let expected_presets = step["presets"].clone();
                    #[cfg(windows)]
                    let expected_presets = {
                        let mut presets = expected_presets;
                        for file in presets["files"].as_array_mut().unwrap() {
                            file["mode"] = Value::Null;
                        }
                        presets
                    };
                    same(&presets(&library, &root_text), &expected_presets, &format!("{at} presets"));
                    #[cfg(unix)]
                    same(&mode(&stage), &step["stageMode"], &format!("{at} managed root mode"));
                }
                let retained = staged_files(&stage);
                drop(host);
                same(&staged_files(&stage), &retained, &format!("{label}: managed media survives host shutdown"));
                for entry in fs::read_dir(&stage).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        for file in fs::read_dir(path).unwrap() {
                            writable(&file.unwrap().path())
                        }
                    }
                }
            }
        })
        .await
}

fn reply_body(answer: &Value) -> Value {
    serde_json::from_str(answer["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

struct PadGuardAdapter {
    snapshot: RefCell<Value>,
    invokes: RefCell<Vec<String>>,
    next_id: RefCell<u64>,
    fail_delete_for: RefCell<Option<String>>,
}

impl PadGuardAdapter {
    fn new() -> Self {
        let pads = (0..16)
            .map(|i| {
                json!({
                    "ref": format!("1:drum_pad:0:0:{i}"),
                    "parentRef": "1:device:0:0",
                    "index": i,
                    "name": format!("Pad {}", i + 1),
                    "mute": false,
                    "solo": false,
                    "note": 36 + i,
                    "objectIdentity": format!("live:pad:{i}"),
                    "chains": []
                })
            })
            .collect::<Vec<_>>();
        let snapshot = json!({
            "epoch": 1,
            "revision": "rev-1",
            "tempo": 120.0,
            "tracks": [{
                "ref": "1:track:0",
                "objectIdentity": "live:track:0",
                "name": "Drums",
                "kind": "midi",
                "volume": 0.85,
                "pan": 0.0,
                "mute": false,
                "solo": false,
                "armed": false,
                "monitoringState": "auto",
                "playingSlotIndex": null,
                "firedSlotIndex": null,
                "clips": [],
                "devices": [{
                    "ref": "1:device:0:0",
                    "parentRef": "1:track:0",
                    "name": "Drum Rack",
                    "kind": "rack",
                    "className": "DrumGroupDevice",
                    "objectIdentity": "live:rack:0",
                    "enabled": true,
                    "canHaveChains": true,
                    "canHaveDrumPads": true,
                    "parameters": [],
                    "chains": [],
                    "drumPads": pads
                }]
            }],
            "scenes": []
        });
        Self {
            snapshot: RefCell::new(snapshot),
            invokes: RefCell::new(Vec::new()),
            next_id: RefCell::new(100),
            fail_delete_for: RefCell::new(None),
        }
    }

    fn status_value() -> LiveStatus {
        let ops: Vec<String> = [
            "snapshot",
            "discover",
            "get",
            "session.playback",
            "browser.inspect",
            "drum-pad.load-sample",
            "drum-pad.load-samples",
            "drum-pad.sample-chain",
            "drum-pad.delete-all-chains",
            "drum-pad.set",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        LiveStatus {
            connected: true,
            adapter: LiveAdapterKind::RemoteScript,
            epoch: Some(1),
            protocol: LIVE_PROTOCOL_VERSION.into(),
            capabilities: live_capabilities_for_operations(&ops),
            reason: None,
            registry_hash: Some((*LIVE_REGISTRY_HASH).into()),
            operations: Some(ops),
            provenance: Some(LiveProvenance::FakeLive),
            willington_kinds: None,
            environment: None,
            extra: Default::default(),
        }
    }

    fn next_identity(&self, prefix: &str) -> String {
        let mut id = self.next_id.borrow_mut();
        *id += 1;
        format!("live:{prefix}:{}", *id)
    }

    fn delete_calls(&self) -> usize {
        self.invokes.borrow().iter().filter(|op| op.as_str() == "drum-pad.delete-all-chains").count()
    }

    fn pad_index_by_ref<'a>(snap: &'a Value, pad_ref: &str) -> usize {
        snap["tracks"][0]["devices"][0]["drumPads"].as_array().unwrap().iter().position(|p| p["ref"] == pad_ref).unwrap()
    }

    fn pad_index_by_note(snap: &Value, note: i64) -> usize {
        snap["tracks"][0]["devices"][0]["drumPads"].as_array().unwrap().iter().position(|p| p["note"].as_i64() == Some(note)).unwrap()
    }

    fn with_pad_mut<F: FnOnce(&mut Value)>(&self, pad_index: usize, f: F) {
        let mut snap = self.snapshot.borrow_mut();
        f(&mut snap["tracks"][0]["devices"][0]["drumPads"][pad_index]);
    }

    fn pad_chain_count(&self, pad_index: usize) -> usize {
        self.snapshot.borrow()["tracks"][0]["devices"][0]["drumPads"][pad_index]["chains"].as_array().unwrap().len()
    }

    fn build_chain(&self, pad_ref: &str, pad_note: i64, sample_path: &str, name: &str, drum_sampler: bool) -> (Value, String, String) {
        let chain_id = self.next_identity("chain");
        let device_id = self.next_identity("device");
        let mixer_id = self.next_identity("mixer");
        let chain_ref = format!("1:chain:0:0:{pad_note}");
        let device_ref = format!("1:device:0:0:{pad_note}:0");
        let mut device = if drum_sampler {
            json!({
                "ref": device_ref,
                "parentRef": chain_ref,
                "chainPosition": 0,
                "name": name,
                "kind": "instrument",
                "className": "DrumCell",
                "objectIdentity": device_id,
                "enabled": true,
                "drumCell": {"gain": 1.0},
                "samplePath": sample_path,
                "view": {"isCollapsed": false},
                "deviceIo": {
                    "availableRoutingTypes": [],
                    "routingType": null,
                    "routingChannel": null,
                    "defaultExternalRoutingChannelIsNone": null
                },
                "parameters": [
                    {
                        "ref": format!("1:parameter:{device_ref}:0"),
                        "parentRef": device_ref,
                        "objectIdentity": self.next_identity("param"),
                        "name": "Device On",
                        "value": 1.0,
                        "min": 0.0,
                        "max": 1.0,
                        "automatable": true,
                        "enabled": true,
                        "automationState": "none",
                        "displayValue": "On",
                        "revision": 1
                    },
                    {
                        "ref": format!("1:parameter:{device_ref}:1"),
                        "parentRef": device_ref,
                        "objectIdentity": self.next_identity("param"),
                        "name": "Decay",
                        "value": 0.5,
                        "min": 0.0,
                        "max": 1.0,
                        "automatable": true,
                        "enabled": true,
                        "automationState": "none",
                        "displayValue": "250 ms",
                        "revision": 1
                    }
                ]
            })
        } else {
            json!({
                "ref": device_ref,
                "parentRef": chain_ref,
                "chainPosition": 0,
                "name": "Simpler",
                "kind": "instrument",
                "className": "OriginalSimpler",
                "objectIdentity": device_id,
                "enabled": true,
                "samplePath": sample_path,
                "sample": {
                    "filePath": sample_path,
                    "length": 44100,
                    "sampleRate": 44100,
                    "warping": false,
                    "warpMode": 0,
                    "slices": []
                },
                "simpler": {
                    "playbackMode": 0,
                    "retrigger": true,
                    "slicingPlaybackMode": 0,
                    "voices": 6,
                    "padSlicing": false,
                    "notePitchBendRange": 48
                },
                "view": {"isCollapsed": false},
                "deviceIo": {
                    "availableRoutingTypes": [],
                    "routingType": null,
                    "routingChannel": null,
                    "defaultExternalRoutingChannelIsNone": null
                },
                "parameters": [
                    {
                        "ref": format!("1:parameter:{device_ref}:0"),
                        "parentRef": device_ref,
                        "objectIdentity": self.next_identity("param"),
                        "name": "Device On",
                        "value": 1.0,
                        "min": 0.0,
                        "max": 1.0,
                        "automatable": true,
                        "enabled": true,
                        "automationState": "none",
                        "displayValue": "On",
                        "revision": 1
                    },
                    {
                        "ref": format!("1:parameter:{device_ref}:1"),
                        "parentRef": device_ref,
                        "objectIdentity": self.next_identity("param"),
                        "name": "Transpose",
                        "value": 0.0,
                        "min": -48.0,
                        "max": 48.0,
                        "automatable": true,
                        "enabled": true,
                        "automationState": "none",
                        "displayValue": "0 st",
                        "revision": 1
                    },
                    {
                        "ref": format!("1:parameter:{device_ref}:2"),
                        "parentRef": device_ref,
                        "objectIdentity": self.next_identity("param"),
                        "name": "Ve Decay",
                        "value": 0.581428050994873,
                        "min": 0.0,
                        "max": 1.0,
                        "automatable": true,
                        "enabled": true,
                        "automationState": "none",
                        "displayValue": "600 ms",
                        "revision": 1
                    },
                    {
                        "ref": format!("1:parameter:{device_ref}:3"),
                        "parentRef": device_ref,
                        "objectIdentity": self.next_identity("param"),
                        "name": "Filter Freq",
                        "value": 1.0,
                        "min": 0.0,
                        "max": 1.0,
                        "automatable": true,
                        "enabled": true,
                        "automationState": "none",
                        "displayValue": "22.0 kHz",
                        "revision": 1
                    }
                ]
            })
        };
        device["canHaveChains"] = json!(false);
        device["canHaveDrumPads"] = json!(false);
        let chain = json!({
            "ref": chain_ref,
            "parentRef": pad_ref,
            "index": 0,
            "objectIdentity": chain_id,
            "name": name,
            "mute": false,
            "solo": false,
            "mutedViaSolo": false,
            "colorIndex": 12,
            "autoColor": true,
            "inNote": pad_note,
            "outNote": 60,
            "chokeGroup": 0,
            "mixer": {
                "mixerIdentity": mixer_id,
                "chainActivator": true,
                "volume": 0.85,
                "pan": 0.0,
                "sends": [0.0, 0.25],
                "volumeRef": format!("1:parameter:{chain_ref}:volume"),
                "panningRef": format!("1:parameter:{chain_ref}:panning"),
                "sendRefs": [format!("1:parameter:{chain_ref}:sends:0"), format!("1:parameter:{chain_ref}:sends:1")],
                "chainActivatorRef": format!("1:parameter:{chain_ref}:activator")
            },
            "devices": [device]
        });
        (chain, chain_id, device_id)
    }

    fn load_one(&self, args: &serde_json::Map<String, Value>) -> Result<Value, LiveError> {
        let drum_sampler = args.get("instrument") == Some(&json!("Drum Sampler"));
        let pad_ref = args["ref"].as_str().unwrap();
        let sample = if drum_sampler { args["presetItemId"].as_str().unwrap() } else { args["samplePath"].as_str().unwrap() };
        let name = args.get("name").and_then(Value::as_str).unwrap_or("Kick");
        let (pad_index, pad_id, note) = {
            let snap = self.snapshot.borrow();
            let idx = Self::pad_index_by_ref(&snap, pad_ref);
            let pad = &snap["tracks"][0]["devices"][0]["drumPads"][idx];
            (idx, pad["objectIdentity"].as_str().unwrap().to_owned(), pad["note"].as_i64().unwrap())
        };
        let (chain, chain_id, device_id) = self.build_chain(pad_ref, note, sample, name, drum_sampler);
        self.with_pad_mut(pad_index, |pad| {
            pad["chains"] = json!([chain]);
        });
        Ok(json!({
            "ref": pad_ref,
            "objectIdentity": pad_id,
            "chainIdentity": chain_id,
            "deviceIdentity": device_id,
            "samplePath": sample,
            "route": if drum_sampler { "preset" } else { "hotswap" },
            "tried": []
        }))
    }
}

impl LiveAdapter for PadGuardAdapter {
    fn status(&self) -> Result<LiveStatus, LiveError> {
        Ok(Self::status_value())
    }
    fn snapshot(&self) -> Result<LiveSnapshot, LiveError> {
        serde_json::from_value(self.snapshot.borrow().clone()).map_err(|e| LiveError::error(e.to_string()))
    }
    fn get(&self, _: &LiveRef) -> Result<Option<Value>, LiveError> {
        Ok(None)
    }
    fn invoke(&self, invocation: &LiveInvocation) -> Result<Value, LiveError> {
        self.invokes.borrow_mut().push(invocation.operation.clone());
        match invocation.operation.as_str() {
            "browser.inspect" => Ok(json!({"id": invocation.args["itemId"], "isDevice": true})),
            "drum-pad.load-sample" => self.load_one(&invocation.args),
            "drum-pad.load-samples" => {
                let mut loaded = Vec::new();
                for pad in invocation.args["pads"].as_array().unwrap() {
                    loaded.push(self.load_one(pad.as_object().unwrap())?);
                }
                Ok(json!({"pads": loaded}))
            }
            "drum-pad.sample-chain" => {
                let note = invocation.args["note"].as_i64().unwrap();
                let sample = invocation.args["samplePath"].as_str().unwrap();
                let name = invocation.args.get("name").and_then(Value::as_str).unwrap_or("Kick");
                let (pad_index, pad_ref) = {
                    let snap = self.snapshot.borrow();
                    let idx = Self::pad_index_by_note(&snap, note);
                    let pad_ref = snap["tracks"][0]["devices"][0]["drumPads"][idx]["ref"].as_str().unwrap().to_owned();
                    (idx, pad_ref)
                };
                let (chain, _, _) = self.build_chain(&pad_ref, note, sample, name, false);
                self.with_pad_mut(pad_index, |pad| {
                    pad["chains"] = json!([chain]);
                });
                Ok(json!({"ok": true}))
            }
            "drum-pad.delete-all-chains" => {
                let pad_ref = invocation.args["ref"].as_str().unwrap();
                if self.fail_delete_for.borrow().as_deref() == Some(pad_ref) {
                    *self.fail_delete_for.borrow_mut() = None;
                    return Err(LiveError::error("injected connection drop before pad delete"));
                }
                let pad_index = Self::pad_index_by_ref(&self.snapshot.borrow(), pad_ref);
                let expected_rev = invocation.args["expectedStateRevision"].as_str().unwrap();
                let deleted = {
                    let mut snap = self.snapshot.borrow_mut();
                    let pad = &mut snap["tracks"][0]["devices"][0]["drumPads"][pad_index];
                    let chain_ids: Vec<Value> = pad["chains"].as_array().unwrap().iter().map(|c| c["objectIdentity"].clone()).collect();
                    let actual_rev = hex::encode(Sha256::digest(canonical_mutation_identity(&json!(chain_ids)).unwrap()));
                    assert_eq!(expected_rev, actual_rev, "delete-all-chains expectedStateRevision must match wire chain_revision");
                    let count = chain_ids.len();
                    pad["chains"] = json!([]);
                    count
                };
                Ok(json!({"deleted": deleted}))
            }
            other => Err(LiveError::error(format!("unexpected invoke {other}"))),
        }
    }
    fn subscribe(&self, _: LiveListener) -> Result<Unsubscribe, LiveError> {
        Ok(Box::new(|| {}))
    }
    fn reconnect(&self) -> Result<LiveStatus, LiveError> {
        self.status()
    }
}

#[async_trait::async_trait(?Send)]
impl AsyncLiveAdapter for PadGuardAdapter {
    async fn snapshot_async(&self, _: Option<&LiveOperationContext>, _: Option<&LiveSnapshotRequest>) -> Result<LiveSnapshot, LiveError> {
        self.snapshot()
    }
    async fn discover_async(&self, _: &LiveDiscoveryRequest, _: Option<&LiveOperationContext>) -> Result<LiveDiscoveryResult, LiveError> {
        Err(LiveError::error("unexpected discover"))
    }
    async fn get_async(&self, r: &LiveRef, _: Option<&LiveOperationContext>) -> Result<Option<Value>, LiveError> {
        self.get(r)
    }
    async fn invoke_async(&self, i: &LiveInvocation, _: Option<&LiveOperationContext>) -> Result<Value, LiveError> {
        self.invoke(i)
    }
    async fn reconnect_async(&self, _: Option<&LiveOperationContext>) -> Result<LiveStatus, LiveError> {
        self.status()
    }
    async fn close(&self) -> Result<(), LiveError> {
        Ok(())
    }
    fn has_refresh_status_async(&self) -> bool {
        true
    }
    async fn refresh_status_async(&self, _: Option<&LiveOperationContext>) -> Result<LiveStatus, LiveError> {
        self.status()
    }
}

struct PadGuardRig {
    _dir: tempfile::TempDir,
    _resources: tempfile::TempDir,
    stage: std::path::PathBuf,
    root: String,
    kick_path: String,
    snare_path: String,
    adapter: Rc<PadGuardAdapter>,
    host: McpHost,
}

impl Drop for PadGuardRig {
    fn drop(&mut self) {
        if let Ok(entries) = fs::read_dir(&self.stage) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if let Ok(files) = fs::read_dir(path) {
                        for file in files.flatten() {
                            writable(&file.path());
                        }
                    }
                }
            }
        }
    }
}

impl PadGuardRig {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path().canonicalize().unwrap();
        #[cfg(windows)]
        let root_path = std::path::PathBuf::from(root_path.to_string_lossy().strip_prefix(r"\\?\").unwrap_or(&root_path.to_string_lossy()));
        let stage = root_path.join("managed");
        let library = root_path.join("library");
        fs::create_dir_all(&stage).unwrap();
        fs::create_dir_all(&library).unwrap();
        let wav = |sample: [u8; 4]| {
            let mut bytes = Vec::with_capacity(48);
            bytes.extend_from_slice(b"RIFF");
            bytes.extend_from_slice(&40u32.to_le_bytes());
            bytes.extend_from_slice(b"WAVEfmt ");
            bytes.extend_from_slice(&16u32.to_le_bytes());
            bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
            bytes.extend_from_slice(&1u16.to_le_bytes()); // mono
            bytes.extend_from_slice(&44100u32.to_le_bytes());
            bytes.extend_from_slice(&88200u32.to_le_bytes());
            bytes.extend_from_slice(&2u16.to_le_bytes());
            bytes.extend_from_slice(&16u16.to_le_bytes());
            bytes.extend_from_slice(b"data");
            bytes.extend_from_slice(&4u32.to_le_bytes());
            bytes.extend_from_slice(&sample);
            bytes
        };
        let kick = root_path.join("kick.wav");
        let snare = root_path.join("snare.wav");
        fs::write(&kick, wav([0x10, 0x00, 0x20, 0x00])).unwrap();
        fs::write(&snare, wav([0x30, 0x00, 0x40, 0x00])).unwrap();
        let resources = drum_sampler::live_resources();
        let adapter = Rc::new(PadGuardAdapter::new());
        let host = McpHost::new(
            adapter.clone(),
            McpHostOptions {
                import_staging_dir: Some(stage.to_string_lossy().into_owned()),
                user_library_dir: Some(library.to_string_lossy().into_owned()),
                live_resources_dir: Some(resources.path().to_string_lossy().into_owned()),
                ..Default::default()
            },
        )
        .unwrap();
        Self {
            _dir: dir,
            _resources: resources,
            stage,
            root: root_path.to_string_lossy().into_owned(),
            kick_path: kick.to_string_lossy().into_owned(),
            snare_path: snare.to_string_lossy().into_owned(),
            adapter,
            host,
        }
    }

    async fn apply_load(&self, preview_args: Value, key: &str) -> String {
        let preview = self.host.live_drum_pad_preview_async(&json!(1), &preview_args).await;
        assert_eq!(preview["result"]["isError"], false, "preview failed: {preview}");
        let tx = reply_body(&preview)["transactionId"].as_str().unwrap().to_owned();
        let applied = self
            .host
            .live_drum_pad_apply_async(&json!(2), &json!({"transactionId": tx, "confirmation": "apply", "idempotencyKey": key}), None)
            .await
            .unwrap();
        assert_eq!(applied["result"]["isError"], false, "apply failed: {applied}");
        assert_eq!(reply_body(&applied)["state"], "applied");
        tx
    }

    async fn undo(&self, tx: &str, key: &str) -> Value {
        let params = json!({"transactionId": tx, "confirmation": "undo", "idempotencyKey": key});
        self.host
            .with_undo_watch(&json!(3), &params, async { Ok(self.host.undo_drum_pad_async(&json!(3), &params, None).await) })
            .await
            .unwrap()
    }
}

#[tokio::test(flavor = "current_thread")]
async fn untouched_pad_loads_undo_cleanly_even_after_volatile_and_positional_shifts() {
    tokio::task::LocalSet::new()
        .run_until(async {
            for mode in ["simpler", "drum-sampler", "sample-chain", "batch"] {
                let rig = PadGuardRig::new();
                let tx = match mode {
                    "simpler" => {
                        rig.apply_load(
                            json!({"action": "load-sample", "deviceRef": "1:device:0:0", "note": 36, "filePath": rig.kick_path, "allowedRoot": rig.root}),
                            "apply-simpler-1",
                        )
                        .await
                    }
                    "drum-sampler" => {
                        rig.apply_load(
                            json!({"action": "load-sample", "deviceRef": "1:device:0:0", "note": 36, "filePath": rig.kick_path, "allowedRoot": rig.root, "instrument": "Drum Sampler"}),
                            "apply-ds-1",
                        )
                        .await
                    }
                    "sample-chain" => {
                        rig.apply_load(
                            json!({"action": "sample-chain", "deviceRef": "1:device:0:0", "note": 36, "filePath": rig.kick_path, "allowedRoot": rig.root}),
                            "apply-chain-1",
                        )
                        .await
                    }
                    "batch" => {
                        rig.apply_load(
                            json!({
                                "action": "load-samples",
                                "deviceRef": "1:device:0:0",
                                "pads": [
                                    {"note": 36, "filePath": rig.kick_path, "allowedRoot": rig.root},
                                    {"note": 38, "filePath": rig.snare_path, "allowedRoot": rig.root}
                                ]
                            }),
                            "apply-batch-1",
                        )
                        .await
                    }
                    _ => unreachable!(),
                };
                // Simulate unrelated Set/UI activity: another pad shifted rack chain index/refs, another pad was soloed
                // (mutedViaSolo), device UI collapsed, parameter revision counter incremented, and a track was added.
                let pad_indices: &[usize] = if mode == "batch" { &[0, 2] } else { &[0] };
                for &pad_index in pad_indices {
                    rig.adapter.with_pad_mut(pad_index, |pad| {
                        let chain = &mut pad["chains"][0];
                        chain["index"] = json!(5);
                        chain["ref"] = json!("1:chain:0:0:99");
                        chain["parentRef"] = json!("1:device:0:0");
                        chain["mutedViaSolo"] = json!(true);
                        chain["mixer"]["volumeRef"] = json!("1:parameter:1:chain:0:0:99:volume");
                        chain["mixer"]["panningRef"] = json!("1:parameter:1:chain:0:0:99:panning");
                        chain["mixer"]["sendRefs"] = json!(["1:parameter:1:chain:0:0:99:sends:0", "1:parameter:1:chain:0:0:99:sends:1"]);
                        chain["mixer"]["chainActivatorRef"] = json!("1:parameter:1:chain:0:0:99:activator");
                        let dev = &mut chain["devices"][0];
                        dev["ref"] = json!("1:device:0:0:99:0");
                        dev["parentRef"] = json!("1:chain:0:0:99");
                        dev["view"]["isCollapsed"] = json!(true);
                        dev["deviceIo"]["availableRoutingTypes"] = json!(["Audio 2"]);
                        for (i, param) in dev["parameters"].as_array_mut().unwrap().iter_mut().enumerate() {
                            param["ref"] = json!(format!("1:parameter:1:device:0:0:99:0:{i}"));
                            param["parentRef"] = json!("1:device:0:0:99:0");
                            param["revision"] = json!(42);
                        }
                    });
                }
                let undone = rig.undo(&tx, "undo-clean-1").await;
                assert_eq!(undone["result"]["isError"], false, "{mode} undo should succeed: {undone}");
                assert_eq!(reply_body(&undone)["state"], "undone", "{mode}");
                assert_eq!(rig.adapter.delete_calls(), pad_indices.len(), "{mode}");
                for &pad_index in pad_indices {
                    assert_eq!(rig.adapter.pad_chain_count(pad_index), 0, "{mode} pad {pad_index} should be cleared");
                }
            }
        })
        .await
}

#[tokio::test(flavor = "current_thread")]
async fn pad_undo_refuses_when_sample_is_swapped_in_place() {
    tokio::task::LocalSet::new()
        .run_until(async {
            // Single pad: Live sample.filePath swapped, simulator samplePath swapped, sample warp/slices edited, and sample-chain swap.
            for case in ["live-sample-swap", "sim-sample-path-swap", "sample-warp-and-slices", "sample-chain-swap"] {
                let rig = PadGuardRig::new();
                let action = if case == "sample-chain-swap" { "sample-chain" } else { "load-sample" };
                let tx = rig
                    .apply_load(
                        json!({"action": action, "deviceRef": "1:device:0:0", "note": 36, "filePath": rig.kick_path, "allowedRoot": rig.root}),
                        "apply-swap-1",
                    )
                    .await;
                rig.adapter.with_pad_mut(0, |pad| {
                    let dev = &mut pad["chains"][0]["devices"][0];
                    match case {
                        "live-sample-swap" | "sample-chain-swap" => {
                            dev["sample"]["filePath"] = json!("/Users/producer/Library/other-kick.wav");
                            dev["sample"]["length"] = json!(88200);
                        }
                        "sim-sample-path-swap" => {
                            dev["samplePath"] = json!("/Users/producer/Library/other-kick.wav");
                        }
                        "sample-warp-and-slices" => {
                            dev["sample"]["warping"] = json!(true);
                            dev["sample"]["slices"] = json!([0, 4410]);
                        }
                        _ => unreachable!(),
                    }
                });
                let res = rig.undo(&tx, "undo-swap-1").await;
                assert_eq!(res["result"]["isError"], true, "{case} should refuse undo: {res}");
                let reason = reply_body(&res)["reason"].as_str().unwrap().to_owned();
                assert!(reason.contains("undo refused"), "{case}: unexpected reason {reason}");
                assert_eq!(rig.adapter.delete_calls(), 0, "{case}: must never clear pad");
                assert_eq!(rig.adapter.pad_chain_count(0), 1, "{case}: pad chain must stay intact");
                assert_eq!(rig.host.transaction_record(&tx).unwrap().borrow()["state"], "applied", "{case}");
            }

            // Batch load-samples: pad 0 untouched, pad 1 sample swapped in place -> refuses whole batch, clearing neither pad.
            let rig = PadGuardRig::new();
            let tx = rig
                .apply_load(
                    json!({
                        "action": "load-samples",
                        "deviceRef": "1:device:0:0",
                        "pads": [
                            {"note": 36, "filePath": rig.kick_path, "allowedRoot": rig.root},
                            {"note": 38, "filePath": rig.snare_path, "allowedRoot": rig.root}
                        ]
                    }),
                    "apply-batch-swap-1",
                )
                .await;
            rig.adapter.with_pad_mut(2, |pad| {
                pad["chains"][0]["devices"][0]["sample"]["filePath"] = json!("/Users/producer/Library/new-snare.wav");
            });
            let res = rig.undo(&tx, "undo-batch-swap-1").await;
            assert_eq!(res["result"]["isError"], true, "batch should refuse undo: {res}");
            assert!(reply_body(&res)["reason"].as_str().unwrap().contains("undo refused"));
            assert_eq!(rig.adapter.delete_calls(), 0, "batch refusal must clear zero pads");
            assert_eq!(rig.adapter.pad_chain_count(0), 1, "untouched pad 0 must stay intact");
            assert_eq!(rig.adapter.pad_chain_count(2), 1, "edited pad 1 must stay intact");
        })
        .await
}

#[tokio::test(flavor = "current_thread")]
async fn pad_undo_refuses_when_device_parameters_devices_mixer_or_pad_settings_changed() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let cases: Vec<(&str, bool, Box<dyn Fn(&mut Value)>)> = vec![
                (
                    "simpler-transpose",
                    false,
                    Box::new(|pad| {
                        let p = &mut pad["chains"][0]["devices"][0]["parameters"][1];
                        p["value"] = json!(5.0);
                        p["displayValue"] = json!("+5 st");
                    }),
                ),
                (
                    "simpler-envelope-decay",
                    false,
                    Box::new(|pad| {
                        let p = &mut pad["chains"][0]["devices"][0]["parameters"][2];
                        p["value"] = json!(0.25);
                        p["displayValue"] = json!("120 ms");
                    }),
                ),
                (
                    "simpler-filter-freq",
                    false,
                    Box::new(|pad| {
                        let p = &mut pad["chains"][0]["devices"][0]["parameters"][3];
                        p["value"] = json!(0.42);
                        p["displayValue"] = json!("1.2 kHz");
                    }),
                ),
                (
                    "simpler-playback-mode",
                    false,
                    Box::new(|pad| {
                        pad["chains"][0]["devices"][0]["simpler"]["playbackMode"] = json!(1);
                    }),
                ),
                (
                    "drum-sampler-gain",
                    true,
                    Box::new(|pad| {
                        pad["chains"][0]["devices"][0]["drumCell"]["gain"] = json!(0.75);
                    }),
                ),
                (
                    "drum-sampler-decay-param",
                    true,
                    Box::new(|pad| {
                        pad["chains"][0]["devices"][0]["parameters"][1]["value"] = json!(0.9);
                    }),
                ),
                (
                    "device-bypassed",
                    false,
                    Box::new(|pad| {
                        pad["chains"][0]["devices"][0]["enabled"] = json!(false);
                    }),
                ),
                (
                    "device-renamed",
                    false,
                    Box::new(|pad| {
                        pad["chains"][0]["devices"][0]["name"] = json!("Punchy Kick");
                    }),
                ),
                (
                    "extra-device-added",
                    false,
                    Box::new(|pad| {
                        pad["chains"][0]["devices"].as_array_mut().unwrap().push(json!({
                            "ref": "1:device:0:0:36:1",
                            "parentRef": "1:chain:0:0:36",
                            "name": "EQ Eight",
                            "kind": "audio-effect",
                            "className": "Eq8",
                            "objectIdentity": "live:device:eq8",
                            "enabled": true,
                            "parameters": []
                        }));
                    }),
                ),
                (
                    "device-removed",
                    false,
                    Box::new(|pad| {
                        pad["chains"][0]["devices"] = json!([]);
                    }),
                ),
                (
                    "chain-mixer-volume",
                    false,
                    Box::new(|pad| {
                        pad["chains"][0]["mixer"]["volume"] = json!(0.6);
                    }),
                ),
                (
                    "chain-mixer-pan",
                    false,
                    Box::new(|pad| {
                        pad["chains"][0]["mixer"]["pan"] = json!(-0.35);
                    }),
                ),
                (
                    "chain-mixer-sends",
                    false,
                    Box::new(|pad| {
                        pad["chains"][0]["mixer"]["sends"][0] = json!(0.5);
                    }),
                ),
                (
                    "chain-mixer-activator",
                    false,
                    Box::new(|pad| {
                        pad["chains"][0]["mixer"]["chainActivator"] = json!(false);
                    }),
                ),
                (
                    "chain-renamed",
                    false,
                    Box::new(|pad| {
                        pad["chains"][0]["name"] = json!("Sub Kick");
                    }),
                ),
                (
                    "chain-mute",
                    false,
                    Box::new(|pad| {
                        pad["chains"][0]["mute"] = json!(true);
                    }),
                ),
                (
                    "chain-solo",
                    false,
                    Box::new(|pad| {
                        pad["chains"][0]["solo"] = json!(true);
                    }),
                ),
                (
                    "chain-choke-group",
                    false,
                    Box::new(|pad| {
                        pad["chains"][0]["chokeGroup"] = json!(1);
                    }),
                ),
                (
                    "pad-mute",
                    false,
                    Box::new(|pad| {
                        pad["mute"] = json!(true);
                    }),
                ),
                (
                    "pad-solo",
                    false,
                    Box::new(|pad| {
                        pad["solo"] = json!(true);
                    }),
                ),
                (
                    "unexpanded-listed-on-rack-chain",
                    false,
                    Box::new(|pad| {
                        pad["chains"][0]["listedOnRack"] = json!(true);
                    }),
                ),
            ];

            for (label, drum_sampler, edit) in cases {
                let rig = PadGuardRig::new();
                let mut preview = json!({"action": "load-sample", "deviceRef": "1:device:0:0", "note": 36, "filePath": rig.kick_path, "allowedRoot": rig.root});
                if drum_sampler {
                    preview["instrument"] = json!("Drum Sampler");
                }
                let tx = rig.apply_load(preview, "apply-edit-1").await;
                let before = rig.adapter.snapshot.borrow()["tracks"][0]["devices"][0]["drumPads"][0].clone();
                rig.adapter.with_pad_mut(0, |pad| edit(pad));

                let refused = rig.undo(&tx, "undo-edit-1").await;
                assert_eq!(refused["result"]["isError"], true, "{label}: should refuse undo: {refused}");
                assert!(
                    reply_body(&refused)["reason"].as_str().unwrap().contains("undo refused"),
                    "{label}: unexpected reason {refused}"
                );
                assert_eq!(rig.adapter.delete_calls(), 0, "{label}: must never clear pad");
                assert_eq!(rig.adapter.pad_chain_count(0), 1, "{label}: pad chain must stay intact");
                assert_eq!(rig.host.transaction_record(&tx).unwrap().borrow()["state"], "applied", "{label}");

                // Putting the pad back to its post-load state allows a subsequent undo to succeed cleanly.
                rig.adapter.with_pad_mut(0, |pad| *pad = before);
                let restored_undo = rig.undo(&tx, "undo-edit-2").await;
                assert_eq!(restored_undo["result"]["isError"], false, "{label}: undo after revert should succeed: {restored_undo}");
                assert_eq!(reply_body(&restored_undo)["state"], "undone", "{label}");
                assert_eq!(rig.adapter.delete_calls(), 1, "{label}");
                assert_eq!(rig.adapter.pad_chain_count(0), 0, "{label}");
            }
        })
        .await
}

#[tokio::test(flavor = "current_thread")]
async fn pad_undo_refuses_safely_when_record_lacks_content_fingerprint_or_reconcile_pad_changed() {
    tokio::task::LocalSet::new()
        .run_until(async {
            // Backward-compatibility / fail-closed: records lacking chainFingerprint(s) refuse safely without clearing.
            for mode in ["load-sample-missing", "sample-chain-null", "load-samples-missing", "load-samples-short"] {
                let rig = PadGuardRig::new();
                let tx = match mode {
                    "load-sample-missing" => {
                        rig.apply_load(
                            json!({"action": "load-sample", "deviceRef": "1:device:0:0", "note": 36, "filePath": rig.kick_path, "allowedRoot": rig.root}),
                            "apply-compat-1",
                        )
                        .await
                    }
                    "sample-chain-null" => {
                        rig.apply_load(
                            json!({"action": "sample-chain", "deviceRef": "1:device:0:0", "note": 36, "filePath": rig.kick_path, "allowedRoot": rig.root}),
                            "apply-compat-2",
                        )
                        .await
                    }
                    "load-samples-missing" | "load-samples-short" => {
                        rig.apply_load(
                            json!({
                                "action": "load-samples",
                                "deviceRef": "1:device:0:0",
                                "pads": [
                                    {"note": 36, "filePath": rig.kick_path, "allowedRoot": rig.root},
                                    {"note": 38, "filePath": rig.snare_path, "allowedRoot": rig.root}
                                ]
                            }),
                            "apply-compat-3",
                        )
                        .await
                    }
                    _ => unreachable!(),
                };
                {
                    let record = rig.host.transaction_record(&tx).unwrap();
                    let mut row = record.borrow_mut();
                    match mode {
                        "load-sample-missing" => {
                            row.as_object_mut().unwrap().remove("chainFingerprint");
                        }
                        "sample-chain-null" => {
                            row["chainFingerprint"] = Value::Null;
                        }
                        "load-samples-missing" => {
                            row.as_object_mut().unwrap().remove("chainFingerprints");
                        }
                        "load-samples-short" => {
                            let first = row["chainFingerprints"][0].clone();
                            row["chainFingerprints"] = json!([first]);
                        }
                        _ => unreachable!(),
                    }
                }
                let res = rig.undo(&tx, "undo-compat-1").await;
                assert_eq!(res["result"]["isError"], true, "{mode}: should fail closed: {res}");
                assert!(reply_body(&res)["reason"].as_str().unwrap().contains("undo refused"), "{mode}: {res}");
                assert_eq!(rig.adapter.delete_calls(), 0, "{mode}: must never clear pads blind");
                assert_eq!(rig.adapter.pad_chain_count(0), 1, "{mode}: pad 0 must stay intact");
                if mode.starts_with("load-samples") {
                    assert_eq!(rig.adapter.pad_chain_count(2), 1, "{mode}: pad 1 must stay intact");
                }
            }

            // Reconcile after uncertain batch undo: the first pad in reverse order (pad 1, note 38) became uncertain
            // before pad 0 (note 36) was ever dispatched. On exact-key retry, replay settles pad 1, then the guard reads
            // pad 0 fresh: if the producer edited pad 0 in the meantime, retry must refuse and leave pad 0 intact.
            let rig = PadGuardRig::new();
            let tx = rig
                .apply_load(
                    json!({
                        "action": "load-samples",
                        "deviceRef": "1:device:0:0",
                        "pads": [
                            {"note": 36, "filePath": rig.kick_path, "allowedRoot": rig.root},
                            {"note": 38, "filePath": rig.snare_path, "allowedRoot": rig.root}
                        ]
                    }),
                    "apply-reconcile-1",
                )
                .await;
            *rig.adapter.fail_delete_for.borrow_mut() = Some("1:drum_pad:0:0:2".into());
            let first = rig.undo(&tx, "undo-reconcile-1").await;
            assert_eq!(first["result"]["isError"], true, "first undo should turn uncertain: {first}");
            assert_eq!(rig.host.transaction_record(&tx).unwrap().borrow()["state"], "uncertain");
            assert_eq!(rig.adapter.pad_chain_count(0), 1, "pad 0 was not dispatched yet");

            rig.adapter.with_pad_mut(0, |pad| {
                pad["chains"][0]["devices"][0]["parameters"][3]["value"] = json!(0.2);
            });
            let retry_edited = rig.undo(&tx, "undo-reconcile-1").await;
            assert_eq!(retry_edited["result"]["isError"], true, "reconcile must refuse edited remaining pad: {retry_edited}");
            assert!(reply_body(&retry_edited)["reason"].as_str().unwrap().contains("undo refused"));
            assert_eq!(rig.adapter.pad_chain_count(2), 0, "replayed pad 1 settled");
            assert_eq!(rig.adapter.pad_chain_count(0), 1, "edited remaining pad 0 must not be cleared");

            // Untouched reconcile settles pad 1 and clears pad 0 cleanly.
            let rig2 = PadGuardRig::new();
            let tx2 = rig2
                .apply_load(
                    json!({
                        "action": "load-samples",
                        "deviceRef": "1:device:0:0",
                        "pads": [
                            {"note": 36, "filePath": rig2.kick_path, "allowedRoot": rig2.root},
                            {"note": 38, "filePath": rig2.snare_path, "allowedRoot": rig2.root}
                        ]
                    }),
                    "apply-reconcile-2",
                )
                .await;
            *rig2.adapter.fail_delete_for.borrow_mut() = Some("1:drum_pad:0:0:2".into());
            let _ = rig2.undo(&tx2, "undo-reconcile-2").await;
            assert_eq!(rig2.host.transaction_record(&tx2).unwrap().borrow()["state"], "uncertain");
            let retry_clean = rig2.undo(&tx2, "undo-reconcile-2").await;
            assert_eq!(retry_clean["result"]["isError"], false, "clean reconcile should succeed: {retry_clean}");
            assert_eq!(reply_body(&retry_clean)["state"], "undone");
            assert_eq!(rig2.adapter.pad_chain_count(0), 0);
            assert_eq!(rig2.adapter.pad_chain_count(2), 0);
        })
        .await
}
