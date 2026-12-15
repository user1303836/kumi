//! Native change preparation and metadata for Live's guarded preview/apply operations.
mod more_summaries;
pub(crate) mod pictures;
mod summaries;
use async_trait::async_trait;
use kumi_agent::core::context::HostPolicy;
use kumi_common::js::{
    json::stringify,
    number,
    string::{head, trim},
};
use kumi_types::contracts::*;
use kumi_types::errors::RuntimeError;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashSet, sync::LazyLock};
pub type KnownTrack = TrackChip;
pub use kumi_agent::integrations::shared::changes::ChangeSummary;
pub const PAD_UNDO_REASON: &str = "Kumi can't yet tell whether the pad was changed since. \
    Live's Redo won't bring the sample back: ask Kumi to load it again.";
pub const PAD_UNDO_UNCOUNTED: &str = "Kumi can't undo this change. Live's own Undo ({key}) takes it back, usually in two steps: \
    press it one step at a time, right away, and stop as soon as the pad is empty.";
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SampleFile {
    pub path: String,
    pub folder: String,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SampleSelector {
    pub words: Vec<String>,
    pub folders: Vec<String>,
    pub random: bool,
}
/// Why a sample gives no file to import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoSample {
    /// No audio file there, on this computer or in Live's Places; for a pick, none matches.
    NotThere,
    /// It's in one of Live's Places on a network share, and Kumi couldn't copy it here from there.
    ShareUnread,
    /// It's in one of Live's Places on a network share, and it's empty or bigger than an import takes.
    OutOfBounds,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParameterRange {
    #[serde(rename = "ref")]
    pub reference: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
}
#[async_trait(?Send)]
pub trait ChangeContext {
    async fn sample(&self, path: &str) -> Result<Result<SampleFile, NoSample>, RuntimeError>;
    async fn parameters(&self, device_ref: &str) -> Result<Vec<ParameterRange>, RuntimeError>;
    async fn ranges(&self, device_ref: &str) -> Result<Vec<ParameterRange>, RuntimeError>;
    async fn pick(&self, selector: SampleSelector) -> Result<Result<SampleFile, NoSample>, RuntimeError>;
    /// Keeps a sample's file for as long as a Set may play it from where it is: an Arrangement clip opens its file
    /// in place, where Live's other imports play the bridge's own copy.
    async fn keep(&self, _file: &SampleFile) {}
    fn has_value_for(&self) -> bool {
        false
    }
    async fn value_for(&self, _parameter_ref: &str, _text: &str) -> Result<Result<f64, String>, RuntimeError> {
        unreachable!("optional valueFor")
    }
    /// The pads a Drum Rack shows, by its ref: None when they can't be read.
    async fn drum_pads(&self, _device_ref: &str) -> Option<Vec<DrumPad>> {
        None
    }
    /// The values at which Live shows `asked`'s labels on a track or rack chain's mixer (`{"volume": "-6.0 dB",
    /// "pan": "25L", "sends": ["-inf dB"]}`), as Live itself reads them: each `{"value", "shown"}`, `{"near": [below,
    /// above]}` when Live shows no such label, `{"missing": true}` for a missing control, or `{"unread": true}`.
    async fn mixer_for_display(&self, _owner_ref: &str, _asked: &Value) -> Result<Result<Value, String>, RuntimeError> {
        Ok(Err("Give volume, pan and sends as numbers here: Kumi can't read how Live shows this mixer.".into()))
    }
}
pub use super::notes::DrumPad;
/// A track or rack chain's levels as Live shows them (`volumeDb`, `panDisplay`, `sendsDb`) turned into the values Live shows them
/// at, read from Live itself: its volume curve isn't linear, so +2 dB is wherever Live says "2.0 dB". A label Live
/// shows nowhere is refused with the nearest it shows; the input is as given when it names none.
async fn mixer_from_display(
    input: &JsonObject,
    owner_field: &str,
    context: &dyn ChangeContext,
) -> Result<Result<JsonObject, String>, RuntimeError> {
    const SHOWN: [(&str, &str); 3] = [("volumeDb", "volume"), ("panDisplay", "pan"), ("sendsDb", "sends")];
    if !SHOWN.iter().any(|(shown, _)| input.contains_key(*shown)) {
        return Ok(Ok(input.clone()));
    }
    if let Some((shown, raw)) = SHOWN.iter().find(|(shown, raw)| input.contains_key(*shown) && input.contains_key(*raw)) {
        return Ok(Err(format!("Give {raw} or {shown}, not both.")));
    }
    let mut asked = json!({});
    if let Some(volume) = input.get("volumeDb") {
        let Some(label) = db_label(volume) else {
            return Ok(Err("volumeDb is a level in dB (-6, 2.5) or \"-inf\".".into()));
        };
        asked["volume"] = json!(label);
    }
    if let Some(pan) = input.get("panDisplay") {
        let Some(label) = pan.as_str().filter(|label| pan_label(label)) else {
            return Ok(Err("panDisplay is the pan as Live shows it: \"C\", or 1 to 50 then L or R (\"25L\", \"50R\").".into()));
        };
        asked["pan"] = json!(label);
    }
    if let Some(sends) = input.get("sendsDb") {
        let labels: Option<Vec<Value>> =
            sends.as_array().map(|sends| sends.iter().map(|send| db_label(send).map(Value::from)).collect()).flatten();
        let Some(labels) = labels else {
            return Ok(Err("sendsDb lists levels in dB (-6, -12) or \"-inf\", one per return track in order.".into()));
        };
        asked["sends"] = Value::Array(labels);
    }
    let Some(owner) = input.get(owner_field).and_then(Value::as_str) else {
        return Ok(Err(if owner_field == "chainRef" {
            "chainRef is the rack chain whose mixer changes."
        } else {
            "trackRef is the track whose mixer changes."
        }
        .into()));
    };
    let found = match context.mixer_for_display(owner, &asked).await? {
        Ok(found) => found,
        Err(why) => return Ok(Err(why)),
    };
    let value_of = |field: &str, label: &str, found: &Value| -> Result<Value, String> {
        if let Some(value) = found.get("value").and_then(Value::as_f64) {
            return Ok(json!(value));
        }
        if found.get("missing") == Some(&Value::Bool(true)) {
            return Err(format!("{field}: this mixer has no such control in Live."));
        }
        if let Some([below, above]) = found.get("near").and_then(Value::as_array).map(Vec::as_slice) {
            let (below, above) = (below.as_str().unwrap_or("?"), above.as_str().unwrap_or("?"));
            return Err(format!("{field}: Live doesn't show {label} exactly; the nearest it shows are {below} and {above}."));
        }
        Err(format!("{field}: Kumi couldn't read how Live shows it; give a value from 0 to 1 instead."))
    };
    let mut out = input.clone();
    for (shown, _) in SHOWN {
        out.shift_remove(shown);
    }
    if let Some(label) = asked.get("volume").and_then(Value::as_str) {
        match value_of("volumeDb", label, &found["volume"]) {
            Ok(value) => out.insert("volume".into(), value),
            Err(why) => return Ok(Err(why)),
        };
    }
    if let Some(label) = asked.get("pan").and_then(Value::as_str) {
        match value_of("panDisplay", label, &found["pan"]) {
            Ok(value) => out.insert("pan".into(), value),
            Err(why) => return Ok(Err(why)),
        };
    }
    if let Some(labels) = asked.get("sends").and_then(Value::as_array) {
        let mut values = Vec::new();
        for (n, label) in labels.iter().enumerate() {
            match value_of(&format!("sendsDb[{n}]"), label.as_str().unwrap_or_default(), &found["sends"][n]) {
                Ok(value) => values.push(value),
                Err(why) => return Ok(Err(why)),
            }
        }
        out.insert("sends".into(), Value::Array(values));
    }
    Ok(Ok(out))
}
/// A level in dB as Live writes it: tenths ("-6.0 dB", "2.0 dB", "0.0 dB"), or "-inf dB". One with more decimals is
/// asked as given, which Live shows only if it can.
fn db_label(value: &Value) -> Option<String> {
    match value {
        Value::Number(number) => {
            let level = number.as_f64().filter(|level| level.is_finite())?;
            let tenths = (level * 10.0).round();
            Some(if (level * 10.0 - tenths).abs() < 1e-9 {
                let level = tenths / 10.0;
                format!("{:.1} dB", if level == 0.0 { 0.0 } else { level })
            } else {
                format!("{level} dB")
            })
        }
        Value::String(text) if text.trim().eq_ignore_ascii_case("-inf") => Some("-inf dB".into()),
        _ => None,
    }
}
/// Whether `label` is a pan as Live writes one: "C", or a number from 1 (no sign, no leading zero) then L or R. Live's
/// own go to 50; one past them is Live's to refuse, with its ends.
fn pan_label(label: &str) -> bool {
    label == "C" || matches!(label.as_bytes(), [b'1'..=b'9', rest @ ..] if matches!(rest, [b'L' | b'R'] | [b'0'..=b'9', b'L' | b'R']))
}
/// The notes for `wanted` samples loaded onto a Drum Rack without one: its next empty pads in the order Live lays them
/// out, row by row from its first (C1, C#1, D1, D#1, then E1 above on a new rack), past the notes `given` to the others.
pub fn free_pads(pads: &[DrumPad], given: &[u8], wanted: usize) -> Result<Vec<u8>, String> {
    if pads.is_empty() {
        return Err("deviceRef shows no pads: samples go onto a Drum Rack's pads (load_device \"instruments/Drum Rack\" first)".into());
    }
    let mut free: Vec<u8> = pads.iter().filter(|pad| !pad.holds && !given.contains(&pad.note)).map(|pad| pad.note).collect();
    free.sort_unstable();
    if free.len() < wanted {
        let lowest = pads.iter().map(|pad| pad.note).min().unwrap_or_default();
        let highest = pads.iter().map(|pad| pad.note).max().unwrap_or_default();
        return Err(format!(
            "The Drum Rack shows {} pads ({} to {}) and {} of them are empty, for {}: put the rest on another Drum Rack, or \
             ask the producer to scroll its pads in Live to empty ones.",
            pads.len(),
            note_name(lowest as f64),
            note_name(highest as f64),
            free.len(),
            if wanted == 1 { "1 sample".to_owned() } else { format!("{wanted} samples") }
        ));
    }
    free.truncate(wanted);
    Ok(free)
}
/// The notes of pads loaded onto the rack `input` names, as `asked`: each given one as it is, and those left out the
/// rack's next empty pads (`free_pads`, read now). Without a rack named, as given: the bridge says what's missing.
async fn pad_notes(input: &JsonObject, asked: &[Option<&Value>], context: &dyn ChangeContext) -> Result<Vec<Value>, String> {
    let left_out = |note: &Option<&Value>| note.is_none_or(|note| note.is_null());
    let rack = input.get("deviceRef").and_then(Value::as_str);
    let (Some(rack), true) = (rack, asked.iter().any(left_out)) else {
        return Ok(asked.iter().map(|note| fallback(*note)).collect());
    };
    let given: Vec<u8> = asked.iter().filter_map(|note| note.and_then(Value::as_u64)).filter_map(|note| u8::try_from(note).ok()).collect();
    let Some(pads) = context.drum_pads(rack).await else {
        return Err("Kumi couldn't read the Drum Rack's pads: give each sample its note (36, C1, is the first pad).".into());
    };
    let mut free = free_pads(&pads, &given, asked.iter().filter(|note| left_out(note)).count())?.into_iter();
    Ok(asked.iter().map(|note| if left_out(note) { json!(free.next()) } else { fallback(*note) }).collect())
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeKind {
    pub tool: String,
    pub preview: String,
    pub apply: String,
    pub family: ChangeFamily,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restructures: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_schema: Option<JsonObject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_schema: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub always: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// Sent with every request as a tool of its own; the rest are make_changes steps the model finds with
    /// find_tools (see catalog.rs).
    #[serde(default, skip_serializing)]
    pub core: bool,
    #[serde(skip_serializing)]
    pub methods: Vec<String>,
    /// Bridge tools the change runs through besides its preview and apply (map_modulator's Python).
    #[serde(default, skip_serializing)]
    pub needs: Vec<String>,
}
static DATA: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("assets/changes.json")).unwrap());
pub static CHANGES: LazyLock<Vec<ChangeKind>> = LazyLock::new(|| serde_json::from_value(DATA["kinds"].clone()).unwrap());
pub static SAMPLE_INPUT: LazyLock<JsonObject> = LazyLock::new(|| DATA["sampleInput"].as_object().unwrap().clone());
pub static HOST_TOOLS: LazyLock<HashSet<String>> = LazyLock::new(|| serde_json::from_value(DATA["hostTools"].clone()).unwrap());
pub static REFERENCE_FIELDS: LazyLock<Vec<String>> = LazyLock::new(|| serde_json::from_value(DATA["referenceFields"].clone()).unwrap());
pub static UNDO_DESCRIPTION: LazyLock<String> = LazyLock::new(|| DATA["undoDescription"].as_str().unwrap().into());
pub const UNDO_TOOL: &str = "undo_change";
pub const EMERGENCY_STOP: &str = "live_session_emergency_stop";
/// The changes whose undo takes out a device the change made: a device or preset loaded, a device duplicated, a sample
/// loaded into a new Simpler or onto a pad. Kumi's undo of one runs inside one Live undo step (#1101).
pub const MAKES_A_DEVICE: [&str; 5] = ["load_device", "duplicate_device", "load_sample", "load_sample_to_pad", "load_samples_to_pads"];
pub use kumi_types::picture::format_number;
pub fn note_name(note: f64) -> String {
    let index = note % 12.0;
    let notes = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    let name = if index >= 0.0 && index < 12.0 && index.fract() == 0.0 { notes[index as usize] } else { "undefined" };
    format!("{name}{}", number::to_string((note / 12.0).floor() - 2.0))
}
pub use kumi_agent::core::refs::hex_color;
pub(crate) fn record(value: Option<&Value>) -> &JsonObject {
    static EMPTY: LazyLock<JsonObject> = LazyLock::new(JsonObject::new);
    value.and_then(Value::as_object).unwrap_or(&EMPTY)
}
pub(crate) fn array(value: Option<&Value>) -> &[Value] {
    value.and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default()
}
pub(crate) fn finite(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|v| v.is_finite())
}
pub(crate) fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(v)) => *v,
        Some(Value::Number(v)) => v.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Some(Value::String(v)) => !v.is_empty(),
        _ => true,
    }
}
fn fallback(value: Option<&Value>) -> Value {
    value.cloned().unwrap_or(Value::Null)
}
fn numeric(value: &Value) -> Value {
    value
        .as_str()
        .filter(|s| !trim(s).is_empty())
        .and_then(number::parse)
        .filter(|n| n.is_finite())
        .map(|n| json!(n))
        .unwrap_or_else(|| value.clone())
}
/// What to tell the model about a sample with no file: `not_there` when there's no such sound.
fn no_sample(why: NoSample, not_there: &str) -> String {
    match why {
        NoSample::NotThere => not_there.into(),
        NoSample::ShareUnread => "That sound is in one of Live's Places on a network share, and Kumi couldn't copy it here from \
                                  there: check the share is on and connected, then try again."
            .into(),
        NoSample::OutOfBounds => {
            "That sound, in one of Live's Places on a network share, is empty or over 512 MiB, more than Kumi imports.".into()
        }
    }
}
async fn sample_for(value: Option<&Value>, context: &dyn ChangeContext) -> Result<Result<SampleFile, String>, RuntimeError> {
    Ok(match value{
        Some(Value::String(path))=>context.sample(path).await?.map_err(|why|no_sample(why,"Give the path of an audio file on this computer (one find_sounds returned, a recording, the producer's own), or {\"random\": true, \"words\": [...]} for Kumi to pick one.")),
        Some(Value::Object(selector))=>{
            let strings=|key:&str|array(selector.get(key)).iter().filter_map(Value::as_str).map(str::to_owned).collect();
            context.pick(SampleSelector{words:strings("words"),folders:strings("folders"),random:selector.get("random")==Some(&Value::Bool(true))}).await?.map_err(|why|no_sample(why,"No sample matches that; try other words or folders."))
        },_=>Err("Give the sample as the path of an audio file (one find_sounds returned, or any on this computer), or {\"random\": true, \"words\": [...]} .".replace("} .","}."))
    })
}
fn is_display_text(value: Option<&Value>) -> bool {
    value.and_then(Value::as_str).is_some_and(|s| !trim(s).is_empty() && !number::parse(s).is_some_and(|n| n.is_finite()))
}
async fn convert(
    parameter_ref: Option<&Value>,
    value: Option<&Value>,
    context: &dyn ChangeContext,
) -> Result<Result<Option<Value>, String>, RuntimeError> {
    let Some(reference) = parameter_ref.and_then(Value::as_str).filter(|_| is_display_text(value)) else {
        return Ok(Ok(value.cloned()));
    };
    let value = value.unwrap();
    if !context.has_value_for() {
        return Ok(Err(format!(
            "Give {} as a number in the parameter's range: Kumi can't read this parameter's units here.",
            stringify(value)
        )));
    }
    Ok(context.value_for(reference, value.as_str().unwrap()).await?.map(|n| Some(json!(n))))
}
async fn displayed(mut input: JsonObject, context: &dyn ChangeContext) -> Result<Result<JsonObject, String>, RuntimeError> {
    if input.contains_key("value") && input.get("parameterRef").is_some_and(Value::is_string) {
        match convert(input.get("parameterRef"), input.get("value"), context).await? {
            Ok(Some(value)) => {
                input.insert("value".into(), value);
            }
            Err(why) => return Ok(Err(why)),
            _ => {}
        }
    } else if let Some(values) = input.get("values").and_then(Value::as_array) {
        let mut out = Vec::new();
        for item in values {
            let Some(row) = item.as_object() else {
                out.push(item.clone());
                continue;
            };
            let mut row = row.clone();
            match convert(row.get("parameterRef"), row.get("value"), context).await? {
                Ok(Some(value)) => {
                    row.insert("value".into(), value);
                }
                Err(why) => return Ok(Err(why)),
                _ => {}
            }
            out.push(Value::Object(row));
        }
        input.insert("values".into(), Value::Array(out));
    }
    Ok(Ok(input))
}
async fn resolve_parameters(given: &JsonObject, context: &dyn ChangeContext) -> Result<Result<JsonObject, String>, RuntimeError> {
    let mut input = given.clone();
    if let Some(value) = given.get("value") {
        input.insert("value".into(), numeric(value));
    }
    if let Some(values) = given.get("values").and_then(Value::as_array) {
        input.insert(
            "values".into(),
            Value::Array(
                values
                    .iter()
                    .map(|item| {
                        if let Some(row) = item.as_object().filter(|row| row.contains_key("value")) {
                            let mut row = row.clone();
                            row.insert("value".into(), numeric(&row["value"]));
                            Value::Object(row)
                        } else {
                            item.clone()
                        }
                    })
                    .collect(),
            ),
        );
    }
    let named = input.get("parameter").is_some_and(Value::is_string)
        || array(input.get("values")).iter().any(|v| v.get("parameter").is_some_and(Value::is_string));
    if !named {
        return displayed(input, context).await;
    }
    let Some(device) = input.get("deviceRef").and_then(Value::as_str) else {
        return Ok(Err("Name the device (deviceRef) whose parameter this is.".into()));
    };
    let list = context.parameters(device).await?;
    let find = |name: &str| {
        let wanted = trim(name).to_lowercase();
        list.iter().find(|r| r.name.to_lowercase() == wanted).or_else(|| list.iter().find(|r| r.name.to_lowercase().starts_with(&wanted)))
    };
    let missing = |name: &str| {
        format!(
            "The device has no parameter called {}; its parameters include {}.",
            stringify(&json!(head(name, 64))),
            list.iter().take(12).map(|r| r.name.as_str()).collect::<Vec<_>>().join(", ")
        )
    };
    let parameter = input.shift_remove("parameter");
    if let Some(name) = parameter.as_ref().and_then(Value::as_str) {
        let Some(found) = find(name) else {
            return Ok(Err(missing(name)));
        };
        input.insert("parameterRef".into(), json!(found.reference));
        return displayed(input, context).await;
    }
    let mut values = Vec::new();
    for item in array(input.get("values")) {
        let Some(name) = item.get("parameter").and_then(Value::as_str) else {
            values.push(item.clone());
            continue;
        };
        let Some(found) = find(name) else {
            return Ok(Err(missing(name)));
        };
        let mut item = record(Some(item)).clone();
        item.shift_remove("parameter");
        item.insert("parameterRef".into(), json!(found.reference));
        values.push(Value::Object(item));
    }
    input.insert("values".into(), Value::Array(values));
    displayed(input, context).await
}
impl ChangeKind {
    fn native_kind(&self) -> Option<&'static str> {
        Some(match self.tool.as_str() {
            "group_tracks" => "group-tracks",
            "set_scene_follow_actions" => "scene-follow",
            "set_global_follow_actions" => "global-follow",
            "set_note_expression" => "note-expression",
            "edit_arrangement_automation" => "arrangement-automation",
            _ => return None,
        })
    }
    pub fn summarize(
        &self,
        preview: &JsonObject,
        input: &JsonObject,
        track: &dyn Fn(&Value) -> Option<KnownTrack>,
        applied: Option<&JsonObject>,
    ) -> ChangeSummary {
        let mut summary = summaries::base(self, preview, input, track, applied)
            .or_else(|| more_summaries::more(self, preview, input, track, applied))
            .expect("change catalog has a summary for every kind");
        if summary.picture.is_none() {
            summary.picture = pictures::picture(self, preview, input, applied, summary.track.as_ref().map(|track| track.name.as_str()));
        }
        summary
    }
    pub fn has(&self, method: &str) -> bool {
        self.methods.iter().any(|m| m == method)
    }
    /// Whether a bridge with these tools can make the change: its preview, its apply and what else it needs.
    pub fn available(&self, has: impl Fn(&str) -> bool) -> bool {
        has(&self.preview) && has(&self.apply) && self.needs.iter().all(|tool| has(tool))
    }
    pub async fn prepare(&self, input: &JsonObject, context: &dyn ChangeContext) -> Result<Result<JsonObject, String>, RuntimeError> {
        if let Some(kind) = self.native_kind() {
            let mut out = input.clone();
            out.insert("kind".into(), json!(kind));
            if kind == "group-tracks" {
                out.insert("edit".into(), json!({"action":"group"}));
            }
            return Ok(Ok(out));
        }
        let out = match self.tool.as_str() {
            "set_device_parameter" | "set_device_parameters" => return resolve_parameters(input, context).await,
            "set_mixer" => return mixer_from_display(input, "trackRef", context).await,
            "set_chain_mixer" => return mixer_from_display(input, "chainRef", context).await,
            "load_sample" | "load_sample_to_pad" => {
                let found = match sample_for(input.get("sample"), context).await? {
                    Ok(found) => found,
                    Err(why) => return Ok(Err(why)),
                };
                let mut out = if self.tool == "load_sample" {
                    json!({"action":"insert","trackRef":fallback(input.get("trackRef")),"deviceName":"Simpler","filePath":found.path,"allowedRoot":found.folder})
                } else {
                    let notes = match pad_notes(input, &[input.get("note")], context).await {
                        Ok(notes) => notes,
                        Err(why) => return Ok(Err(why)),
                    };
                    json!({"action":"load-sample","deviceRef":fallback(input.get("deviceRef")),"note":notes[0],"filePath":found.path,"allowedRoot":found.folder})
                };
                if self.tool == "load_sample_to_pad" && input.get("instrument").and_then(Value::as_str) == Some("Drum Sampler") {
                    out["instrument"] = json!("Drum Sampler");
                }
                out
            }
            "load_samples_to_pads" => {
                let mut pads = Vec::new();
                for pad in array(input.get("pads")) {
                    let pad = record(Some(pad));
                    let found = match sample_for(pad.get("sample"), context).await? {
                        Ok(found) => found,
                        Err(why) => {
                            return Ok(Err(format!("Pad {}: {why}", finite(pad.get("note")).map(note_name).unwrap_or_else(|| "?".into()))))
                        }
                    };
                    let mut out = json!({"note":fallback(pad.get("note")),"filePath":found.path,"allowedRoot":found.folder});
                    if pad.get("instrument").and_then(Value::as_str) == Some("Drum Sampler") {
                        out["instrument"] = json!("Drum Sampler");
                    }
                    pads.push(out);
                }
                let asked: Vec<Option<&Value>> = array(input.get("pads")).iter().map(|pad| record(Some(pad)).get("note")).collect();
                let notes = match pad_notes(input, &asked, context).await {
                    Ok(notes) => notes,
                    Err(why) => return Ok(Err(why)),
                };
                for (pad, note) in pads.iter_mut().zip(notes) {
                    pad["note"] = note;
                }
                json!({"action":"load-samples","deviceRef":fallback(input.get("deviceRef")),"pads":pads})
            }
            "edit_rack" => {
                let action = input.get("action").and_then(Value::as_str).map(|s| match s {
                    "add-chain" => "insert-chain",
                    "select-variation" => "set",
                    s => s,
                });
                let Some(action) = action.filter(|s| {
                    [
                        "insert-chain",
                        "add-macro",
                        "remove-macro",
                        "randomize-macros",
                        "store-variation",
                        "recall-variation",
                        "delete-variation",
                        "set",
                        "copy-pad",
                    ]
                    .contains(s)
                }) else {
                    return Ok(Err("action is add-chain, add-macro, remove-macro, randomize-macros, store-variation, recall-variation, delete-variation, select-variation or copy-pad.".into()));
                };
                let index = input.get("index").filter(|v| v.is_number());
                if ["recall-variation", "delete-variation", "set"].contains(&action) && index.is_none() {
                    return Ok(Err("Say which variation: index, 0 is the first.".into()));
                }
                if action == "copy-pad"
                    && !(input.get("sourceIndex").is_some_and(Value::is_number) && input.get("targetIndex").is_some_and(Value::is_number))
                {
                    return Ok(Err("copy-pad takes sourceIndex and targetIndex (pad notes).".into()));
                }
                let mut out = json!({"action":action,"rackRef":fallback(input.get("rackRef"))});
                if ["insert-chain", "recall-variation", "delete-variation"].contains(&action) {
                    if let Some(index) = index {
                        out["index"] = index.clone();
                    }
                }
                if action == "set" {
                    out["selectedVariationIndex"] = index.unwrap().clone();
                }
                if action == "copy-pad" {
                    out["sourceIndex"] = input["sourceIndex"].clone();
                    out["targetIndex"] = input["targetIndex"].clone();
                }
                out
            }
            "add_arrangement_clip" => {
                // An audio file as a clip when a sample is given; an empty MIDI clip otherwise.
                if input.contains_key("sample") && input.contains_key("takeLaneRef") {
                    return Ok(Err("For an audio file in a take lane, use import_audio with its takeLaneRef.".into()));
                }
                let mut out = if input.contains_key("sample") {
                    let found = match sample_for(input.get("sample"), context).await? {
                        Ok(found) => found,
                        Err(why) => return Ok(Err(why)),
                    };
                    context.keep(&found).await;
                    json!({"action":"create","kind":"audio","trackRef":fallback(input.get("trackRef")),"position":fallback(input.get("position")),"filePath":found.path})
                } else if finite(input.get("length")).is_some() {
                    let mut out = json!({"action":"create","kind":"midi","trackRef":fallback(input.get("trackRef")),"position":fallback(input.get("position")),"length":fallback(input.get("length"))});
                    // A MIDI clip in one of the track's take lanes.
                    if let Some(lane) = input.get("takeLaneRef").filter(|v| v.is_string()) {
                        out["takeLaneRef"] = lane.clone();
                    }
                    out
                } else {
                    return Ok(Err("Say how long the MIDI clip is (length, in beats), or give a sample for an audio clip.".into()));
                };
                if let Some(name) = input.get("name").filter(|v| v.is_string()) {
                    out["name"] = name.clone();
                }
                out
            }
            "add_take_lane" => {
                let mut out = json!({"action":"create-lane","trackRef":fallback(input.get("trackRef"))});
                if let Some(name) = input.get("name").filter(|v| v.is_string()) {
                    out["name"] = name.clone();
                }
                out
            }
            "set_audio_clip" => {
                // Live's API has no clip fades (12.4.15b5): the bridge would take them and change nothing.
                if input.contains_key("fadeInLength") || input.contains_key("fadeOutLength") {
                    return Ok(Err(
                        "Live's API has no clip fades, so Kumi can't set them: leave fadeInLength and fadeOutLength out.".into()
                    ));
                }
                Value::Object(input.clone())
            }
            "switch_device" => {
                json!({"action":"enable","deviceRef":fallback(input.get("deviceRef")),"enabled":input.get("enabled")==Some(&Value::Bool(true))})
            }
            "move_device" => json!({"action":"move","deviceRef":fallback(input.get("deviceRef")),"index":fallback(input.get("index"))}),
            "move_device_to" => {
                if !truthy(input.get("targetTrackRef")) && !truthy(input.get("targetChainRef")) {
                    return Ok(Err("Say where: targetTrackRef or targetChainRef.".into()));
                }
                let mut out = json!({"action":"move-cross","ref":fallback(input.get("deviceRef"))});
                for key in ["targetTrackRef", "targetChainRef"] {
                    if truthy(input.get(key)) {
                        out[key] = input[key].clone();
                    }
                }
                if let Some(index) = input.get("index").filter(|v| v.is_number()) {
                    out["index"] = index.clone();
                }
                out
            }
            "replace_sample" | "import_audio" => {
                let found = match input.get("sample").and_then(Value::as_str) {
                    Some(sample) => context.sample(sample).await?,
                    None => Err(NoSample::NotThere),
                };
                let found = match found {
                    Ok(found) => found,
                    Err(why) => return Ok(Err(no_sample(why, "Give the path of an audio file on this computer (absolute, or from ~)."))),
                };
                let mut out = if self.tool == "replace_sample" {
                    json!({"deviceRef":fallback(input.get("deviceRef"))})
                } else {
                    let mut out = input.clone();
                    out.shift_remove("sample");
                    Value::Object(out)
                };
                out["filePath"] = json!(found.path);
                out["allowedRoot"] = json!(found.folder);
                out
            }
            _ => Value::Object(input.clone()),
        };
        Ok(Ok(out.as_object().unwrap().clone()))
    }
    pub async fn explain(&self, error: &str, input: &JsonObject, context: &dyn ChangeContext) -> Result<Option<String>, RuntimeError> {
        static RANGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i:bounds|finite value|value .*required|range)").unwrap());
        if !self.has("explain") || !RANGE.is_match(error) {
            return Ok(None);
        }
        let Some(device) = input.get("deviceRef").and_then(Value::as_str) else {
            return Ok(None);
        };
        let list = context.ranges(device).await?;
        let refs: HashSet<&str> = input
            .get("parameterRef")
            .and_then(Value::as_str)
            .into_iter()
            .chain(array(input.get("values")).iter().filter_map(|v| v.get("parameterRef").and_then(Value::as_str)))
            .collect();
        let asked: Vec<_> = list.iter().filter(|r| refs.contains(r.reference.as_str())).collect();
        let rows = if asked.is_empty() { list.iter().collect::<Vec<_>>() } else { asked };
        let shown: Vec<_> = rows
            .into_iter()
            .take(16)
            .filter_map(|row| {
                Some(format!(
                    "{} takes {} to {}{}",
                    row.name,
                    format_number(row.min?, None),
                    format_number(row.max?, None),
                    row.value
                        .map(|v| format!(
                            " (now {}{})",
                            format_number(v, None),
                            row.display.as_ref().filter(|s| !s.is_empty()).map(|s| format!(", shown as {s}")).unwrap_or_default()
                        ))
                        .unwrap_or_default()
                ))
            })
            .collect();
        Ok((!shown.is_empty())
            .then(|| format!("Values are the parameter's own, between its min and max, not what Live shows: {}.", shown.join("; "))))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Produced {
    #[serde(rename = "ref")]
    pub reference: String,
    pub kind: String,
}
impl ChangeKind {
    pub fn schema(&self, schema: &JsonObject) -> JsonObject {
        let mut schema = Value::Object(schema.clone());
        if let Some(kind) = self.native_kind() {
            let fields: &[&str] = match kind {
                "group-tracks" => &["trackRefs"],
                "global-follow" => &["edit"],
                "note-expression" => &["ref", "noteId", "dimension", "edit"],
                "arrangement-automation" => &["ref", "targetRef", "edit"],
                _ => &["ref", "edit"],
            };
            if let Some(properties) = schema["properties"].as_object_mut() {
                properties.retain(|key, _| fields.contains(&key.as_str()));
            }
            schema["required"] = json!(fields);
        } else if self.tool == "add_tracks_and_scenes" {
            for list in ["tracks", "scenes"] {
                if let Some(index) = schema
                    .get_mut("properties")
                    .and_then(|p| p.get_mut(list))
                    .and_then(|v| v.get_mut("items"))
                    .and_then(|v| v.get_mut("properties"))
                    .and_then(|v| v.get_mut("index"))
                    .and_then(Value::as_object_mut)
                {
                    index.insert("description".into(), json!("Position, 0 is first. Leave it out to add after the last one."));
                }
            }
        } else if self.tool == "write_midi_clip" || self.tool == "write_arrangement_clip" {
            // Notes in Kumi's notation instead, with the length (and an Arrangement clip's start) taken from them.
            let notation = json!({"type":"string","minLength":1,"maxLength":1_000_000,"description":"The notes in Kumi's notation (see the instructions), instead of notes"});
            let relax = |object: &mut JsonObject| {
                if let Some(properties) = object.get_mut("properties").and_then(Value::as_object_mut) {
                    properties.insert("notation".into(), notation.clone());
                }
                if let Some(required) = object.get_mut("required").and_then(Value::as_array_mut) {
                    required.retain(|field| !matches!(field.as_str(), Some("notes" | "length" | "start")));
                }
            };
            if let Some(object) = schema.as_object_mut() {
                relax(object);
            }
            if let Some(items) = schema.pointer_mut("/properties/clips/items").and_then(Value::as_object_mut) {
                relax(items);
            }
        } else if self.tool == "set_device_parameter" {
            let name = json!({"type":"string","minLength":1,"maxLength":128,"description":"The parameter's name on the device, as Live shows it; instead of parameterRef"});
            let value = json!({"anyOf":[{"type":"number"},{"type":"string","minLength":1,"maxLength":48}],"description":"A number in the parameter's range, or the value as the device shows it (\"800 Hz\", \"-6 dB\", \"35 %\", \"1.2 s\", \"Saw\")"});
            let mut properties = record(schema.get("properties")).clone();
            properties.insert("parameter".into(), name.clone());
            if properties.contains_key("value") {
                properties.insert("value".into(), value.clone());
            }
            if let Some(values) = properties.get_mut("values").and_then(Value::as_object_mut) {
                if let Some(items) = values.get_mut("items").and_then(Value::as_object_mut) {
                    let mut props = record(items.get("properties")).clone();
                    props.insert("parameter".into(), name);
                    if props.contains_key("value") {
                        props.insert("value".into(), value);
                    }
                    let required = array(items.get("required")).iter().filter(|v| v.as_str() != Some("parameterRef")).cloned().collect();
                    items.insert("properties".into(), Value::Object(props));
                    items.insert("required".into(), Value::Array(required));
                }
            }
            schema["properties"] = Value::Object(properties);
        } else if self.tool == "set_mixer" || (self.tool == "set_chain_mixer" && schema["properties"].get("chainRef").is_some()) {
            // Levels as Live shows them, besides its own 0 to 1 values: Live's volume curve isn't linear.
            let level = json!({"anyOf":[{"type":"number","maximum":6},{"type":"string","const":"-inf"}]});
            if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
                let mut volume = level.clone();
                volume["description"] = json!(
                    "The fader as Live shows it, in dB (-6, 2.5, \"-inf\"), instead of volume: set exactly where Live shows that level"
                );
                properties.insert("volumeDb".into(), volume);
                properties.insert(
                    "panDisplay".into(),
                    json!({"type":"string","pattern":"^(C|[1-9][0-9]?[LR])$","description":"The pan as Live shows it (\"25L\", \"C\", \"50R\"), instead of pan"}),
                );
                let sends = if self.tool == "set_chain_mixer" {
                    "Send levels in dB, in the chain's send order, instead of sends"
                } else {
                    "Send levels as Live shows them, in dB, for return tracks A, B, … in order (a shorter list leaves the rest), instead of sends"
                };
                properties.insert("sendsDb".into(), json!({"type":"array","minItems":1,"maxItems":12,"items":level,"description":sends}));
            }
        } else if self.tool == "set_audio_clip" {
            // Live's API has no clip fades (12.4.15b5): the bridge's fields for them change nothing.
            if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
                properties.shift_remove("fadeInLength");
                properties.shift_remove("fadeOutLength");
            }
        }
        schema.as_object().unwrap().clone()
    }
    /// Whether Kumi's undo of this change takes out a device the change made ([`MAKES_A_DEVICE`]).
    pub fn makes_a_device(&self) -> bool {
        MAKES_A_DEVICE.contains(&self.tool.as_str())
    }
    pub fn produces(&self, applied: &JsonObject) -> Option<Produced> {
        let (reference, kind) = match self.tool.as_str() {
            "add_tracks_and_scenes" | "group_tracks" => (
                array(applied.get("created"))
                    .iter()
                    .find(|v| v.get("kind").and_then(Value::as_str) == Some("track") && v.get("ref").is_some_and(Value::is_string))
                    .and_then(|v| v.get("ref"))
                    .and_then(Value::as_str),
                "track",
            ),
            "write_midi_clip" => (applied.get("clipRef").and_then(Value::as_str), "session-clip"),
            "load_sample" => (record(applied.get("result")).get("ref").and_then(Value::as_str), "device"),
            "add_take_lane" => (record(applied.get("result")).get("ref").and_then(Value::as_str), "take-lane"),
            "load_device" => (
                applied
                    .get("deviceRef")
                    .filter(|v| !v.is_null())
                    .or_else(|| record(applied.get("created")).get("deviceRef"))
                    .and_then(Value::as_str),
                "device",
            ),
            "edit_rack" => (applied.get("chainRef").and_then(Value::as_str), "chain"),
            "duplicate_device" => (record(applied.get("created")).get("ref").and_then(Value::as_str), "device"),
            "duplicate_clip" => {
                let reference = record(applied.get("created")).get("ref").and_then(Value::as_str);
                (reference, if reference.is_some_and(|s| s.contains(":arrangement_clip:")) { "arrangement-clip" } else { "session-clip" })
            }
            _ => return None,
        };
        reference.map(|reference| Produced { reference: reference.into(), kind: kind.into() })
    }
    /// A host requiring guarded undo keeps pad loads: their inverse cannot guard edits inside the chain (#1110).
    /// Standalone keeps its existing inverse; the plugin uses Live's own Undo instead.
    pub fn kept_for_live(&self, policy: &HostPolicy) -> Option<String> {
        if !policy.guards_undo || !matches!(self.tool.as_str(), "load_sample_to_pad" | "load_samples_to_pads") {
            return None;
        }
        use kumi_daw::plugin::daw_undo_said;
        // The plan records the route and can count a traced hot-swap afterwards. Never assume that route here.
        let mut note = daw_undo_said(PAD_UNDO_UNCOUNTED, "Live", std::env::consts::OS);
        note.push(' ');
        note.push_str(PAD_UNDO_REASON);
        Some(note)
    }
    pub fn permanent(&self, input: &JsonObject) -> Option<String> {
        let action = input.get("action").and_then(Value::as_str);
        let why = match self.tool.as_str() {
            // The step says add-chain for the bridge's insert-chain: either spelling, before or after it's prepared.
            "edit_rack" => match action {
                Some("insert-chain" | "add-chain") => {
                    "Live gives Kumi no way to take a chain away again; delete it in Live if you don't want it."
                }
                Some("delete-variation") => "Live gives Kumi no way to bring a deleted variation back.",
                _ => return None,
            },
            "edit_clip" => "Live gives Kumi no way to take this back; use Live's own undo if you need to.",
            "add_take_lane" => "Live's API can't delete a take lane; Live's own undo takes it back.",
            "add_arrangement_clip" | "import_audio" if input.contains_key("takeLaneRef") => {
                "Live's API can't delete a clip in a take lane; Live's own undo takes it back."
            }
            "edit_notes" if action == Some("select") => "Selecting notes changes no notes: there's nothing to undo.",
            "change_structure" if action == Some("delete-return") => {
                "Live gives Kumi no way to bring a deleted return track back; use Live's own undo if you need to."
            }
            "delete_device" => "Live gives Kumi no way to bring a deleted device back; use Live's own undo if you need to.",
            "delete_clip" => "Kumi can't bring a deleted clip back; Live's own undo can.",
            "delete_scene" => "Kumi can't bring a deleted scene back; Live's own undo can.",
            "delete_track" => "Kumi can't bring a deleted track back; Live's own undo can.",
            "delete_locator" => "Kumi can't bring a deleted locator back; Live's own undo can.",
            "clear_range" => "Kumi can't put back what it cleared; Live's own undo can.",
            "edit_device"
                if action
                    .is_some_and(|s| ["slice-clear", "slice-reset", "warp-as", "warp-double", "warp-half", "modulate"].contains(&s)) =>
            {
                "Live gives Kumi no way to put this back; Live's own undo can."
            }
            _ => return None,
        };
        Some(why.into())
    }
}
/// The clips a new Arrangement clip on [start, end) lands on, as Live lays it over them (cutting them, as a drop does):
/// each one's name and span, the part it replaces (`from`–`to`), and whether all of it goes. The summary names them.
pub fn laid_over(clips: &[JsonObject], start: f64, end: f64) -> Vec<Value> {
    clips
        .iter()
        .filter_map(|clip| {
            let other_start = clip.get("start").and_then(Value::as_f64)?;
            let other_end = clip.get("endTime").and_then(Value::as_f64).or_else(|| Some(other_start + clip.get("length")?.as_f64()?))?;
            (other_start < end - 1e-6 && other_end > start + 1e-6).then(|| {
                json!({
                    "name": clip.get("name").and_then(Value::as_str).unwrap_or(""),
                    "start": other_start,
                    "end": other_end,
                    "from": other_start.max(start),
                    "to": other_end.min(end),
                    "whole": other_start >= start - 1e-6 && other_end <= end + 1e-6
                })
            })
        })
        .collect()
}
impl ChangeKind {
    /// Why Kumi can't take back part of an applied change, from its preview: an Arrangement move or new clip that
    /// replaced what was in its place.
    pub fn replaced(&self, preview: &JsonObject) -> Option<String> {
        if self.tool == "group_tracks" && preview.get("undoable") == Some(&json!(false)) {
            return Some("Group creation has no Kumi history inverse; Live's own undo can take it back if appropriate.".into());
        }
        if self.tool == "add_arrangement_clip" && preview.get("replacesUnknown") == Some(&json!(true)) {
            return Some(
                "Kumi couldn't tell what the new clip cut where it landed, so it leaves taking it back to Live's own undo.".into(),
            );
        }
        if self.tool == "move_clip" && preview.get("replacesUnknown") == Some(&json!(true)) {
            return Some("The clip cut something where it landed that wasn't named before (put there in between), so Kumi leaves taking it back to Live's own undo.".into());
        }
        if !matches!(self.tool.as_str(), "move_clip" | "add_arrangement_clip")
            || !preview.get("replaces").and_then(Value::as_array).is_some_and(|r| !r.is_empty())
        {
            return None;
        }
        if self.tool == "add_arrangement_clip" {
            return Some("Kumi can't bring back what the new clip replaced; Live's own undo can.".into());
        }
        // Kumi's Live extension cuts an audio clip first, and each cut is a step of its own in Live's undo.
        let cuts = preview.get("payload").and_then(|p| p.get("clearFirst")).and_then(Value::as_array).map_or(0, Vec::len);
        Some(match cuts {
            0 => "Kumi can't bring back what the move replaced; Live's own undo can.".into(),
            1 => "Kumi can't bring back what the move replaced; Live's own undo can, in two steps (the move, then the cut).".into(),
            n => {
                format!("Kumi can't bring back what the move replaced; Live's own undo can, in {} steps (the move, then each cut).", n + 1)
            }
        })
    }
}
pub fn undo_note(message: &str) -> String {
    let message = message.to_ascii_lowercase();
    let groups:[(&[&str],&str);8]=[
        (&["created session structure was modified","session structure changed before deletion"],"It changed after Kumi made it (something recorded, loaded or routed on it), so Kumi left it: deleting it would lose that. Delete it in Live if you don't need it."),
        (&["epoch","connection"],"Live restarted or reconnected since, so Kumi can't undo this."),
        (&["doesn't offer"],"Live doesn't offer what it was routed from before any more (an input with no audio device, or a track that no longer makes sound), so Kumi left it. Change it in Live if you need to."),
        (&["highest positional authority"],"A track Kumi made after it is still there, so Kumi left this one. Delete it in Live if you don't need it."),
        (&["stop playback first"],"Stop playback, then undo it: putting the playhead back while playing would be heard."),
        (&["unknown","expired","not found"],"Kumi can't undo this anymore."),
        (&["changed","modified","refused","postcondition","no longer","fingerprint","revision","identity","mismatch"],"It changed in Live since, so Kumi left it as it is."),
        (&["momentary","structural","not undoable"],"Live gives Kumi no way to take this back; change it in Live if you need to.")
    ];
    groups
        .into_iter()
        .find(|(patterns, _)| patterns.iter().any(|p| message.contains(p)))
        .map(|(_, why)| why)
        .unwrap_or("Live didn't accept the undo, so Kumi left it as it is.")
        .into()
}
pub use kumi_agent::core::history::next_change_id;
pub fn new_record(kind: &ChangeKind, summary: ChangeSummary, state: ChangeState, at: i64) -> ChangeRecord {
    kumi_agent::integrations::shared::changes::new_record(kind.family, summary, state, at)
}
