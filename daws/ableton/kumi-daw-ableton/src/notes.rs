//! Kumi's notation on Live's clips. The write tools take `notation` beside `notes`, turned into notes here before Live
//! is asked anything; `read_notes` prints a clip's notes as notation.
use super::{
    connection::LiveConnection,
    context, more_changes,
    views::{self, ViewHost},
};
use kumi_agent::mcp::types::CallToolResult;
use kumi_common::{abort::Signal, js::json::stringify};
use kumi_listening::notation::{self, Frame, Note};
use kumi_types::{
    contracts::{JsonObject, ToolResult},
    errors::RuntimeError,
};
use serde_json::{json, Value};
use std::{collections::HashMap, rc::Rc};

/// The fields `read_notes` reads of each note: its id too, which edits by id (change_notes) name it by.
const NOTE_FIELDS: [&str; 10] =
    ["id", "pitch", "start", "duration", "velocity", "mute", "probability", "velocityDeviation", "releaseVelocity", "channel"];
/// The fields `read_notes` reads of an Arrangement clip: where it sits, and the part of its notes it plays.
const ARRANGEMENT_FIELDS: [&str; 10] =
    ["name", "start", "endTime", "length", "isAudio", "looping", "loopStart", "loopEnd", "startMarker", "endMarker"];
/// The fields `read_notes` reads of a Session clip: its meter, and the part of its notes it plays.
const SESSION_FIELDS: [&str; 5] = ["name", "length", "isAudio", "signatureNumerator", "signatureDenominator"];
const SESSION_FLAGS: [&str; 5] = ["hasEnvelopes", "muted", "hasGroove", "isRecording", "isOverdubbing"];
const SESSION_LOOP: [&str; 5] = ["looping", "loopStart", "loopEnd", "startMarker", "endMarker"];
/// The most clips one `read_notes` reads.
const CLIPS: usize = 16;

/// A single notation call can have many clips on the same track. Share complete listings of that
/// track's Arrangement clips, devices and rack pads. Each clip's notes are always read separately.
struct ClipReads<'a> {
    connection: &'a LiveConnection,
    signal: &'a Signal,
    lease: u64,
    structure: u64,
    listings: HashMap<String, Rc<Vec<JsonObject>>>,
}
impl<'a> ClipReads<'a> {
    fn new(connection: &'a LiveConnection, signal: &'a Signal) -> Self {
        Self { connection, signal, lease: connection.lease.get(), structure: connection.structure_events.get(), listings: HashMap::new() }
    }
    async fn listing(&mut self, args: Value) -> Result<Option<Rc<Vec<JsonObject>>>, RuntimeError> {
        let connection = self.connection;
        let key = stringify(&args);
        let scope = |reference: &Value| {
            let epoch = reference.as_str()?.split_once(':')?.0.parse::<u64>().ok()? as f64;
            (connection.lease.get() == self.lease
                && connection.structure_events.get() == self.structure
                && connection.epoch.get().is_none_or(|e| e == epoch)
                && !self.signal.is_cancelled()
                && !connection.lifetime.is_cancelled())
            .then_some(epoch)
        };
        let owner = args.get("parent").unwrap_or(&args["filter"]["ref"]);
        if scope(owner).is_some() {
            if let Some(listing) = self.listings.get(&key) {
                return Ok(Some(listing.clone()));
            }
        }
        let read = views::pages(connection, views::object(args.clone()), self.signal.clone()).await?;
        if read.is_error == Some(true) {
            return Ok(None);
        }
        // Keep the old best-effort result for this clip on an incomplete or malformed response, but
        // let the next clip try again rather than remembering it as an empty track.
        let page = scope(owner).and_then(|epoch| context::discovery_payload(&read, args["kind"].as_str()?, epoch).ok());
        if let Some(page) = page.filter(|page| page["truncated"] == false) {
            let listing = Rc::new(page_rows(page));
            self.listings.insert(key, listing.clone());
            return Ok(Some(listing));
        }
        Ok(Some(Rc::new(rows(&read))))
    }
}

/// A write tool's input with its notation read: the notes Live takes, and what Kumi read for itself in it.
#[derive(Debug)]
pub struct Expanded {
    pub input: JsonObject,
    /// What Kumi read for itself in the notation (a pitch's octave, a note past the clip's end), said with the change.
    pub fixed: Vec<String>,
    /// The clips of a several-clip write whose notation has mistakes, by their place in `clips`, each with them: the
    /// rest are written, so a fix resends one clip rather than all of them (#257).
    pub unwritten: Vec<Value>,
}
/// A write tool's input with its `notation` turned into `notes` (and the clip's length, and an Arrangement clip's
/// start, filled in when left out). A mistake comes back with every other the text has, so one fix mends them all.
pub async fn expand(
    tool: &str,
    mut input: JsonObject,
    connection: &LiveConnection,
    tempo: Option<f64>,
    signal: &Signal,
) -> Result<Expanded, String> {
    let (mut fixed, mut unwritten) = (vec![], vec![]);
    let mut reads = ClipReads::new(connection, signal);
    match tool {
        "write_midi_clip" => {
            if let Some(text) = notation_of(&mut input)? {
                let frame = frame(0., &input, tempo, &text, &mut reads).await;
                let reading = notation::read(&text, &frame).map_err(|errors| notation::errors_text(&errors))?;
                fill(&mut input, &reading.notes, &frame);
                fixed = reading.fixed;
            }
        }
        "write_arrangement_clip" => {
            if let Some(text) = notation_of(&mut input)? {
                fixed = arrangement(&mut input, &text, tempo, &mut reads).await?;
            }
            if let Some(clips) = input.get_mut("clips").and_then(Value::as_array_mut) {
                let mut kept = Vec::with_capacity(clips.len());
                for (index, mut clip) in std::mem::take(clips).into_iter().enumerate() {
                    let read = match clip.as_object_mut() {
                        Some(row) => match notation_of(row) {
                            Ok(Some(text)) => arrangement(row, &text, tempo, &mut reads).await,
                            Ok(None) => Ok(vec![]),
                            Err(error) => Err(error),
                        },
                        None => Ok(vec![]),
                    };
                    match read {
                        Ok(read) => {
                            fixed.extend(read.into_iter().map(|said| format!("clips[{index}]: {said}")));
                            kept.push(clip);
                        }
                        Err(error) => unwritten.push(json!({"clip":index,"error":error})),
                    }
                }
                // None to write: the whole write is refused, with every clip's mistakes.
                if kept.is_empty() && !unwritten.is_empty() {
                    let all: Vec<String> = unwritten
                        .iter()
                        .map(|clip| format!("clips[{}]: {}", clip["clip"], clip["error"].as_str().unwrap_or_default()))
                        .collect();
                    return Err(all.join("\n"));
                }
                *clips = kept;
            }
        }
        _ => {}
    }
    Ok(Expanded { input, fixed, unwritten })
}
/// The notation an input gives (taken out of it), if any.
fn notation_of(input: &mut JsonObject) -> Result<Option<String>, String> {
    match input.remove("notation") {
        None => Ok(None),
        Some(_) if input.contains_key("notes") => Err("give the notes as notes or as notation, not both".into()),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err("notation is text: the notes in Kumi's notation".into()),
    }
}
/// The frame a write's notation is read in: the Set's meter, tempo and scale (the key roman numerals start in), the
/// clip's length when given, and the track's Drum Rack pads when lanes are named for drums.
async fn frame(origin: f64, input: &JsonObject, tempo: Option<f64>, text: &str, reads: &mut ClipReads<'_>) -> Frame {
    let (numerator, denominator) = more_changes::meter();
    let track = input.get("trackRef").and_then(Value::as_str);
    let pads = match track {
        Some(track) if notation::names_drums(text) => rack_on_track(reads, track).await.unwrap_or_default(),
        _ => vec![],
    };
    Frame {
        origin,
        numerator,
        denominator,
        tempo: tempo.unwrap_or(120.),
        length: input.get("length").and_then(Value::as_f64),
        pads,
        drums: false,
        key: more_changes::scale().as_deref().and_then(notation::Key::parse),
    }
}
/// An Arrangement clip's notation, in song time: the clip starts where `start` says, or at the bar of its first note.
/// What Kumi read for itself comes back.
async fn arrangement(clip: &mut JsonObject, text: &str, tempo: Option<f64>, reads: &mut ClipReads<'_>) -> Result<Vec<String>, String> {
    let given = clip.get("start").and_then(Value::as_f64);
    let mut frame = frame(given.unwrap_or(0.), clip, tempo, text, reads).await;
    if given.is_none() {
        frame.length = None;
    }
    let reading = notation::read(text, &frame).map_err(|errors| notation::errors_text(&errors))?;
    let (mut notes, mut fixed) = (reading.notes, reading.fixed);
    if given.is_none() {
        let start = notes.first().map_or(0., |note| frame.bar_start(frame.bar_of(note.start)));
        for note in &mut notes {
            note.start -= start;
        }
        frame.origin = start;
        clip.insert("start".into(), json!(start));
        // The clip's length was given without its start: notes past its end are left out, or cut there.
        if let Some(length) = clip.get("length").and_then(Value::as_f64) {
            let (mut left_out, mut cut) = (vec![], 0);
            notes.retain_mut(|note| {
                if note.start > length - 1e-9 {
                    left_out.push(frame.position(start + note.start));
                    return false;
                }
                if note.start + note.duration > length + 1e-9 {
                    note.duration = length - note.start;
                    cut += 1;
                }
                true
            });
            fixed.extend(notation::past_the_end(&left_out, cut, &frame.position(start + length)));
        }
    }
    fill(clip, &notes, &frame);
    Ok(fixed)
}
/// The notes into the input, Live's way, and the clip's length when left out: whole bars covering them.
fn fill(input: &mut JsonObject, notes: &[Note], frame: &Frame) {
    if !input.contains_key("length") {
        let end = notes.iter().map(|note| note.start + note.duration).fold(0., f64::max);
        let bars = (end / frame.bar() - 1e-9).ceil().max(1.);
        input.insert("length".into(), json!(bars * frame.bar()));
    }
    input.insert("notes".into(), Value::Array(notes.iter().map(note_json).collect()));
}
/// A note as Live's tools take it; whole velocities as whole numbers, and only the settings it changes.
fn note_json(note: &Note) -> Value {
    let velocity = if note.velocity.fract() == 0. { json!(note.velocity as i64) } else { json!(note.velocity) };
    let mut row = json!({"pitch": note.pitch, "start": note.start, "duration": note.duration, "velocity": velocity});
    if note.mute {
        row["mute"] = json!(true);
    }
    if note.probability != 1. {
        row["probability"] = json!(note.probability);
    }
    if note.velocity_deviation != 0. {
        row["velocityDeviation"] = json!(note.velocity_deviation);
    }
    row
}

/// The pads of the track's Drum Rack that hold something (name and note), which lane names go by; none without one.
pub async fn pads(connection: &LiveConnection, track: &str, signal: &Signal) -> Vec<(String, u8)> {
    drum_rack(connection, track, signal).await.unwrap_or_default()
}

/// The track's Drum Rack, if it has one: its pads that hold something (name and note).
pub async fn drum_rack(connection: &LiveConnection, track: &str, signal: &Signal) -> Option<Vec<(String, u8)>> {
    rack_on_track(&mut ClipReads::new(connection, signal), track).await
}
async fn rack_on_track(reads: &mut ClipReads<'_>, track: &str) -> Option<Vec<(String, u8)>> {
    let args = json!({"kind":"device","parent":track,"fields":["className","canHaveDrumPads"],"limit":reads.connection.page_limit()});
    let devices = reads.listing(args).await.ok()??;
    let rack = devices
        .iter()
        .find(|row| row.get("canHaveDrumPads") == Some(&json!(true)))
        .and_then(|row| row.get("ref").and_then(Value::as_str))?;
    let pads = pads_in_rack(reads, rack).await.unwrap_or_default();
    Some(pads.into_iter().filter(|pad| pad.holds).map(|pad| (pad.name, pad.note)).collect())
}

/// A Drum Rack pad as Live shows it: its note, its name, and whether it holds something.
#[derive(Debug, Clone, PartialEq)]
pub struct DrumPad {
    pub note: u8,
    pub name: String,
    pub holds: bool,
}

/// The pads a Drum Rack shows (the 16 Live gives scripts: C1 to D#2 on a new rack), by its ref (the model's short one,
/// or long). None when the read fails; no pads when it isn't a Drum Rack.
pub async fn drum_pads(connection: &LiveConnection, rack: &str, signal: &Signal) -> Option<Vec<DrumPad>> {
    pads_in_rack(&mut ClipReads::new(connection, signal), rack).await
}
async fn pads_in_rack(reads: &mut ClipReads<'_>, rack: &str) -> Option<Vec<DrumPad>> {
    let rack = reads.connection.references.borrow().lengthen(&json!({"ref": rack}))["ref"].as_str().unwrap_or(rack).to_owned();
    let args = json!({"kind":"device","filter":{"ref":rack},"fields":["drumPads"],"limit":1});
    let devices = reads.listing(args).await.ok()??;
    let pads = devices.first().and_then(|row| row.get("drumPads").and_then(Value::as_array)).map(Vec::as_slice).unwrap_or_default();
    Some(
        pads.iter()
            .filter_map(|pad| {
                Some(DrumPad {
                    note: u8::try_from(pad.get("note")?.as_u64()?).ok()?,
                    name: pad.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    holds: pad.get("chains").and_then(Value::as_array).is_some_and(|chains| !chains.is_empty()),
                })
            })
            .collect(),
    )
}

/// A clip's long ref, from the ref the model has (a short one, or long), and the long ref of the track it's on.
pub fn clip_and_track(connection: &LiveConnection, clip: &str) -> Option<(String, String)> {
    let long = connection.references.borrow().lengthen(&json!({"clipRef": clip}))["clipRef"].as_str()?.to_owned();
    let parts: Vec<&str> = long.split(':').collect();
    let [epoch, "clip" | "arrangement_clip", track, _] = parts[..] else { return None };
    let track = format!("{epoch}:track:{track}");
    Some((long, track))
}

/// A track's name, by its long ref.
pub async fn track_name(connection: &LiveConnection, track: &str, signal: Signal) -> Option<String> {
    let tracks = connection.rows("track", views::object(json!({"fields":["name"]})), signal).await.ok()?;
    // Rows come with the refs the model sees: each one's long ref is the one to match.
    let long =
        |row: &JsonObject| connection.references.borrow().lengthen(&json!({"ref": row.get("ref")}))["ref"].as_str().map(str::to_owned);
    tracks.iter().find(|row| long(row).as_deref() == Some(track)).and_then(|row| row.get("name")?.as_str().map(str::to_owned))
}
fn rows(read: &CallToolResult) -> Vec<JsonObject> {
    if read.is_error == Some(true) {
        return vec![];
    }
    let Ok(page) = context::payload(read) else { return vec![] };
    page_rows(page)
}
fn page_rows(mut page: JsonObject) -> Vec<JsonObject> {
    let Some(Value::Array(items)) = page.remove("items") else { return vec![] };
    items.into_iter().filter_map(|row| if let Value::Object(row) = row { Some(row) } else { None }).collect()
}

/// `read_notes`: each clip's notes as notation (or, with format "json", as Live's rows).
pub async fn read_notes(input: &JsonObject, connection: &LiveConnection, tempo: Option<f64>, signal: Signal) -> ToolResult {
    let mut named: Vec<String> =
        input.get("clipRefs").and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
    named.extend(input.get("clipRef").and_then(Value::as_str).map(str::to_owned));
    if named.is_empty() {
        return ToolResult::error("Name a clip: clipRef, or clipRefs for several.");
    }
    let json = input.get("format").and_then(Value::as_str) == Some("json");
    let mut clips = vec![];
    let mut reads = ClipReads::new(connection, &signal);
    for short in named.iter().take(CLIPS) {
        let long = connection.references.borrow().lengthen(&json!({"clipRef": short}))["clipRef"].as_str().unwrap_or(short).to_owned();
        let mut row = match read_clip(&mut reads, &long, json, tempo).await {
            Ok(row) => row,
            Err(error) => json!({"error": error}).as_object().cloned().unwrap_or_default(),
        };
        row.insert("clip".into(), json!(short));
        clips.push(row);
    }
    let mut result = json!({"clips": clips});
    if named.len() > CLIPS {
        result["more"] = json!(format!("{CLIPS} clips at a time: ask again for the other {}", named.len() - CLIPS));
    }
    ToolResult::text(stringify(&result))
}
/// One clip's notes, printed in its frame: song time for an Arrangement clip (what it plays, where it plays it), its
/// own time (and meter) for a Session clip, with drums as lanes on a Drum Rack track.
async fn read_clip(reads: &mut ClipReads<'_>, clip: &str, json: bool, tempo: Option<f64>) -> Result<JsonObject, String> {
    let (connection, signal) = (reads.connection, reads.signal);
    let read = |args: Value| views::pages(connection, args.as_object().cloned().unwrap_or_default(), signal.clone());
    let wrong =
        || format!("“{clip}” isn't a clip's ref from this turn: take one from the observation or a read (clip:… or arrangement_clip:…)");
    let parts: Vec<&str> = clip.split(':').collect();
    let (session, epoch, track) = match parts[..] {
        [epoch, "clip", track, _] => (true, epoch, track),
        [epoch, "arrangement_clip", track, _] => (false, epoch, track),
        _ => return Err(wrong()),
    };
    let track = format!("{epoch}:track:{track}");
    let row = if session {
        let slot = clip.replacen(":clip:", ":clip_slot:", 1);
        let fields = [SESSION_FIELDS, SESSION_FLAGS, SESSION_LOOP].concat();
        let read = read(json!({"kind":"session-clip","parent":slot,"fields":fields,"limit":1})).await.map_err(|error| error.to_string())?;
        rows(&read).into_iter().next()
    } else {
        let listing = reads
            .listing(json!({"kind":"arrangement-clip","parent":track,"fields":ARRANGEMENT_FIELDS,"limit":connection.page_limit()}))
            .await
            .map_err(|error| error.to_string())?;
        listing.and_then(|rows| rows.iter().find(|row| row.get("ref").and_then(Value::as_str) == Some(clip)).cloned())
    };
    let row = row.ok_or_else(wrong)?;
    if row.get("isAudio") == Some(&json!(true)) {
        return Err("that's an audio clip: it has no notes".into());
    }
    let read = read(json!({"kind":"note","parent":clip,"fields":NOTE_FIELDS,"limit":connection.page_limit()}))
        .await
        .map_err(|error| error.to_string())?;
    let found = rows(&read);
    // A clip past the page's limit is read only in part: said, so a write-back doesn't lose the rest.
    let partial = (context::payload(&read).ok().and_then(|page| page.get("truncated").and_then(Value::as_bool)) == Some(true))
        .then(|| format!("only its first {} notes were read: a clip this big is read in part", found.len()));
    let name = row.get("name").cloned().unwrap_or(Value::Null);
    if json {
        let mut result = json!({"name": name, "notes": found});
        if session {
            // Which of its notes the clip plays, in its own time.
            for flag in SESSION_FLAGS {
                if row.get(flag).and_then(Value::as_bool) == Some(true) {
                    result[flag] = json!(true);
                }
            }
            let looped: JsonObject = SESSION_LOOP
                .iter()
                .chain(["length"].iter())
                .filter_map(|field| Some((field.to_string(), row.get(*field).filter(|value| !value.is_null())?.clone())))
                .collect();
            result["loop"] = Value::Object(looped);
        } else {
            // Live's rows are in the clip's own time; this says where the clip plays them.
            let placed: JsonObject = ARRANGEMENT_FIELDS[1..]
                .iter()
                .filter(|field| **field != "isAudio")
                .filter_map(|field| Some((field.to_string(), row.get(*field)?.clone())))
                .collect();
            result["time"] = json!("the clip's own time, in beats; placement says where it plays them (its start marker at its start)");
            result["placement"] = Value::Object(placed);
        }
        if let Some(partial) = partial {
            result["truncated"] = json!(partial);
        }
        return Ok(result.as_object().cloned().unwrap_or_default());
    }
    let notes: Vec<Note> = found.iter().filter_map(note_of).collect();
    let (numerator, denominator) =
        match (row.get("signatureNumerator").and_then(Value::as_u64), row.get("signatureDenominator").and_then(Value::as_u64)) {
            (Some(numerator), Some(denominator)) if session && numerator > 0 && denominator > 0 => (numerator as u32, denominator as u32),
            _ => more_changes::meter(),
        };
    let pads = rack_on_track(reads, &track).await.unwrap_or_default();
    let start = row.get("start").and_then(Value::as_f64).unwrap_or(0.);
    let frame = |origin: f64, length: Option<f64>| Frame {
        origin,
        numerator,
        denominator,
        tempo: tempo.unwrap_or(120.),
        length,
        drums: !pads.is_empty(),
        pads: pads.clone(),
        key: None,
    };
    let mut result = JsonObject::new();
    // Where a looped clip starts in its loop, when the bridge doesn't say (it's placed from the loop's start).
    let mut guessed = None;
    let (shown, frame) = if session {
        result.insert("time".into(), json!(format!("the clip's own time, in {numerator}/{denominator}")));
        (notes, frame(0., row.get("length").and_then(Value::as_f64)))
    } else {
        let song = frame(start, None);
        match played(&notes, &row) {
            Some(Played { notes: heard, unheard, span, looping, assumed }) => {
                let mut time = format!(
                    "song time in {numerator}/{denominator}: the clip plays from {} to {}",
                    song.position(start),
                    song.position(start + span)
                );
                if looping {
                    time += ", looping: each pass is shown";
                }
                if assumed {
                    guessed =
                        Some("this bridge doesn't say where in its loop the clip starts, so it's placed from the loop's start".to_owned());
                }
                result.insert("time".into(), json!(time));
                if unheard > 0 {
                    result.insert(
                        "unheard".into(),
                        json!(format!(
                            "{unheard} of its notes lie outside what it plays (before its start or past its end), so they aren't shown"
                        )),
                    );
                }
                (heard, frame(start, Some(span)))
            }
            None => {
                let (from, to) = (number(&row, "loopStart").unwrap_or(0.), number(&row, "loopEnd").unwrap_or(0.));
                let own = frame(0., None);
                result.insert(
                    "time".into(),
                    json!(format!(
                        "the clip's own time, in {numerator}/{denominator}: it plays from {} to {} in song time, its loop ({} to {}) repeating too many times to show each pass",
                        song.position(start),
                        song.position(number(&row, "endTime").unwrap_or(start)),
                        own.position(from),
                        own.position(to)
                    )),
                );
                (notes, own)
            }
        }
    };
    let printed = notation::print(&shown, &frame);
    let mut left_out: Vec<String> = printed.left_out.iter().map(|why| format!("{why} (format \"json\" has them)")).collect();
    left_out.extend(partial);
    left_out.extend(guessed);
    result.insert("name".into(), name);
    result.insert("notes".into(), json!(shown.len()));
    result.insert("exact".into(), json!(left_out.is_empty()));
    if !left_out.is_empty() {
        result.insert("leftOut".into(), json!(left_out.join("; ")));
    }
    result.insert("notation".into(), json!(printed.text));
    Ok(result)
}
fn number(row: &JsonObject, field: &str) -> Option<f64> {
    row.get(field).and_then(Value::as_f64).filter(|value| value.is_finite())
}
/// What an Arrangement clip plays of its notes.
struct Played {
    /// From the clip's start, cut where the clip (or a loop's pass) ends.
    notes: Vec<Note>,
    /// The notes it never plays: before its start marker, past its end, or never reached.
    unheard: usize,
    /// How long it plays, in beats.
    span: f64,
    looping: bool,
    /// Whether where it starts in its loop was taken to be the loop's start (an older bridge doesn't give the marker).
    assumed: bool,
}
/// What an Arrangement clip plays of its notes, where it plays them: an unlooped clip its window (from its start
/// marker, which Live also gives as its loop start), a looped one its first pass from the start marker and then each
/// pass of its loop (a split moves the marker, not the loop). None when the passes would come to more notes than a
/// print takes.
fn played(notes: &[Note], clip: &JsonObject) -> Option<Played> {
    let start = number(clip, "start").unwrap_or(0.);
    let span = number(clip, "endTime").map(|end| end - start).or_else(|| number(clip, "length")).unwrap_or(0.).max(0.);
    let loop_start = number(clip, "loopStart").unwrap_or(0.);
    let loop_end = number(clip, "loopEnd").filter(|end| *end > loop_start + 1e-9);
    let looping = clip.get("looping") == Some(&json!(true)) && loop_end.is_some();
    // A pass: the notes from `from` to `to` in the clip's own time, heard from `at` on, from its start.
    let mut passes: Vec<(f64, f64, f64)> = vec![];
    let mut assumed = false;
    match loop_end.filter(|_| looping) {
        Some(loop_end) => {
            let marker = number(clip, "startMarker").unwrap_or_else(|| {
                assumed = true;
                loop_start
            });
            let period = loop_end - loop_start;
            let first = (loop_end - marker).max(0.);
            let laps = ((span - first) / period).ceil().max(0.);
            let per_lap = notes.iter().filter(|note| note.start >= loop_start - 1e-9 && note.start < loop_end - 1e-9).count();
            if laps * per_lap as f64 > notation::MOST as f64 {
                return None;
            }
            passes.push((marker, loop_end, 0.));
            if per_lap > 0 {
                for lap in 0..laps as usize {
                    passes.push((loop_start, loop_end, first + lap as f64 * period));
                }
            }
        }
        None => {
            let marker = number(clip, "startMarker").unwrap_or(loop_start);
            passes.push((marker, marker + span, 0.));
        }
    }
    let mut heard = vec![];
    let mut unheard = 0;
    for note in notes {
        let before = heard.len();
        for &(from, to, at) in &passes {
            if note.start < from - 1e-9 || note.start >= to - 1e-9 {
                continue;
            }
            let time = at + note.start - from;
            if time >= span - 1e-9 {
                continue;
            }
            let end = (at + to - from).min(span);
            heard.push(Note { start: time, duration: note.duration.min(end - time), ..note.clone() });
        }
        unheard += usize::from(heard.len() == before);
    }
    Some(Played { notes: heard, unheard, span, looping, assumed })
}
/// A note from a row Live read.
fn note_of(row: &JsonObject) -> Option<Note> {
    let number = |field: &str| row.get(field).and_then(Value::as_f64);
    Some(Note {
        pitch: u8::try_from(row.get("pitch")?.as_u64()?).ok()?,
        start: number("start")?,
        duration: number("duration")?,
        velocity: number("velocity")?,
        mute: row.get("mute").and_then(Value::as_bool).unwrap_or(false),
        probability: number("probability").unwrap_or(1.),
        velocity_deviation: number("velocityDeviation").unwrap_or(0.),
        release_velocity: number("releaseVelocity"),
        channel: row.get("channel").and_then(Value::as_u64).and_then(|channel| u8::try_from(channel).ok()),
    })
}
