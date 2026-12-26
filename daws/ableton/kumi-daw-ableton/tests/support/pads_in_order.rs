use serde_json::{json, Value};

/// Keep replaying the frozen source for Kumi's words from before a kit's samples filled a Drum Rack's pads in order. A
/// pad's note left out is now the rack's next empty pad, and a drum General MIDI names finds the pad that holds one. The
/// first-request goldens pin the words as they are; this projection puts back only these, each pair (now, then).
const SINCE: &[(&str, &str)] = &[
    (
        "Leave note out and the sample takes the rack's next empty pad, in order from its first, row by row: C1, C#1, D1 and \
         D#1, then E1 up (36 to 51 on a new rack), so a kit's sounds fill the first pads in the order you load them. Give note \
         (36 is C1) only for a pad the producer names, or General MIDI's keys when they ask for them. sample is",
        "note is the pad's note: 36 (C1) is the first pad, then 37, 38 and so on up to 51 on a new rack. sample is",
    ),
    (
        "The pad, only for one the producer names (36 is C1, the first pad); left out, the next empty pad",
        "The pad: 36 is C1, the first pad",
    ),
    (
        "mapping {kick, snare, closedHat, …: each one's pad note; left out, Kumi finds them by the rack's chain names}}",
        "mapping {kick: 36, snare: 38, closedHat: 42, …}}",
    ),
    (
        r#"A step with each repeats: {"sample": ["…/Kick.wav", "…/Snare.wav", "…/Hat.wav"]},"#,
        r#"A step with each repeats: {"note": [36, 37, 38]},"#,
    ),
    (
        r#"then one load_sample_to_pad step on "@rack" with each: {"sample": [...]} in the order the producer asked for the sounds, and no note: they fill the rack's first empty pads in order, row by row (C1, C#1, D1, D#1, then E1 up), so four sounds sit on C1 to D#1. Give notes only when the producer names pads or notes, or asks for General MIDI's keys."#,
        r#"then one load_sample_to_pad step on "@rack" with each: {"note": [36, 37, …]} for the pads from 36 (C1) up."#,
    ),
    (
        "Name drums by the track's pads (or kick, snare, clap, hat, openhat…, which find the pad that holds one by its name) or \
         by pitch",
        "Name drums by the track's pads (or kick, snare, clap, hat, openhat…) or by pitch",
    ),
    (r#"e.g. {"sample": ["…/Kick.wav", "…/Snare.wav", "…/Hat.wav"]},"#, r#"e.g. {"note": [36, 37, 38, 39]},"#),
    // (make_changes' line for it, the fields it takes: a note may be left out)
    ("in a new Simpler on… (deviceRef, sample, note?, instrument?)", "in a new Simpler on… (deviceRef, note, sample, instrument?)"),
    ("Inspect clips with {} or arrange them with sections. ", ""),
    // The model can use known stock IDs directly and group a device's settings by name.
    (r#"For known stock devices use the exact itemId directly. Live verifies it before loading. For other items or an unknown or refused ID, use live_browser_search and take the exact isDevice true id including any #2 suffix. Stock IDs include"#, r#"Use the exact id of an isDevice true result from live_browser_search as itemId (keep any #2 suffix), such as"#),
    (r#""instruments/Operator", "instruments/Wavetable", "audio_effects/EQ Eight", "audio_effects/Auto Filter", "audio_effects/Saturator", "audio_effects/Reverb""#, r#""instruments/Operator", "audio_effects/Reverb""#),
    (r#"Independent steps can still run after a refusal. Check the result and retry only what remains, keeping the @names of successful steps."#, r#"It stops at the first step that fails and says what was done."#),
    (r#"or lists of equal length. For several settings on one device use one set_device_parameter step with input {"deviceRef":"@sat"} and each {"parameter":["Drive","Dry/Wet"],"value":["6 dB","80 %"]}"#, r#"or several lists of one length, e.g. {"parameterRef": ["parameter:3", "parameter:9"], "value": [0.5, 1]}"#),
    // Live's typed alternatives to Python for judged changes, and exact Browser IDs (#1351).
    (r#"Use typed tools first. During a judged run use make_changes so Kumi can take a change back. For Drum Rack levels use set_chain_mixer with chainRef and volumeDb. For a Simpler filter use set_device_parameter with the Simpler's deviceRef, its exact parameter name and a value like "800 Hz". For dropouts mute whole Arrangement clips with set_clip (muted true), or individual MIDI notes by id with change_notes (mute true). A clear_range cut can lose details such as note expression. Rebuild a kit on a fresh MIDI track with load_device and load_sample_to_pad, keeping the original intact. Outside judged runs use run_python when available for what typed tools do not cover."#, r#"Use typed tools first. For anything they do not cover, or when one script does in a single reply what would take several, use run_python when available to run Python inside Live."#),
    ("Use the exact id of an isDevice true result from live_browser_search as itemId (keep any #2 suffix), such as", "itemId is the Browser path, such as"),
    ("Envelope Follower, Expression Control). A track or a chain", "Envelope Follower, Expression Control); live_browser_search finds others. A track or a chain"),
    ("one chain's volume (0 to 1, 0.85 is 0 dB), pan (-1 left to 1 right) and sends, or volumeDb, panDisplay and sendsDb as Live shows them. Use chainActivator", "one chain's volume (0 to 1; 0.85 is 0 dB), pan (-1 left to 1 right), or chainActivator"),
    // Listening to Live can require temporary edits. The old prompt claimed otherwise.
    ("Capturing the Set can add Kumi Ears devices or temporary recording tracks. For a read-only request, even with permission to play, use only reads and existing audio files. Skip capture, rendering, auditioning, changes and scripts inside Live. For other requests that need ears",
    "No recording or bouncing first. Whenever a request needs ears"),
];

/// The paragraph after the one on arranging, which arrange's own description carries since #324: it's sent only when
/// arrange is looked up.
const AFTER_ARRANGING: &str = "\nYou can watch a video with watch_video:";

/// The instructions' paragraph on arranging, as the source had it: arrange's guide, worded for the instructions.
fn arranging() -> String {
    let guide = kumi_daw_ableton::arrange::ARRANGE_GUIDE.as_str();
    let rest = guide.strip_prefix("Use it in two calls: first without sections to see the material").expect("arrange's guide");
    format!(
        "\nTo turn a loop, scenes or a few bars into a track (\"arrange this\", \"make a 3-minute track from these scenes\", \"arrange \
         it like this reference\"), use arrange: first without sections to see the material{}",
        rest.replacen("; then once with the whole form", "; then call arrange once with the whole form", 1)
    )
}

/// A text as the source had it: arrange's description without its guide, and the instructions with it.
pub fn legacy(text: &str) -> String {
    let text = SINCE.iter().fold(text.to_owned(), |text, (now, then)| text.replace(now, then));
    let text = text.replace(&format!(" {}", *kumi_daw_ableton::arrange::ARRANGE_GUIDE), "");
    text.replacen(AFTER_ARRANGING, &format!("{}{AFTER_ARRANGING}", arranging()), 1)
}

/// A catalog (the change kinds, the tools' definitions) as the source had it: its words, and load_sample_to_pad's note
/// required again.
pub fn legacy_json(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(legacy(text)),
        Value::Array(items) => Value::Array(items.iter().map(legacy_json).collect()),
        Value::Object(map) => {
            let mut out: serde_json::Map<String, Value> = map.iter().map(|(key, value)| (key.clone(), legacy_json(value))).collect();
            let note = out.get("properties").and_then(|properties| properties.get("note")).and_then(|note| note.get("description"));
            if note == Some(&json!(SINCE[1].1)) && out.get("required") == Some(&json!(["deviceRef", "sample"])) {
                out.insert("required".into(), json!(["deviceRef", "note", "sample"]));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}
