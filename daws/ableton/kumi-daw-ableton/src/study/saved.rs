//! Read the saved document on a worker, one tag at a time. No device state blobs, sample
//! paths, raw XML, project references, or per-event trees go into the database.
use super::{Capture, Fact, Snapshot, Source, MAX_FACTS};
use flate2::read::MultiGzDecoder;
use kumi_common::abort::Signal;
use kumi_library::xml::{attribute, scan_xml_stream, ScanOptions, TagHandler};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    path::Path,
    time::UNIX_EPOCH,
};

const UNAVAILABLE: Capture = Capture::Unavailable(Source::Saved, "No complete saved Set was available.");

pub async fn read(file: Option<String>, previous: Option<&str>, signal: Signal) -> Capture {
    let Some(file) = file else { return UNAVAILABLE };
    let previous = previous.map(str::to_owned);
    tokio::task::spawn_blocking(move || scan(Path::new(&file), previous.as_deref(), signal)).await.ok().flatten().unwrap_or(UNAVAILABLE)
}

fn revision(meta: fs::Metadata) -> Option<String> {
    let at = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
    meta.is_file().then(|| format!("als1:{}:{at}", meta.len()))
}

fn scan(path: &Path, previous: Option<&str>, signal: Signal) -> Option<Capture> {
    if !path.is_absolute() || !path.extension()?.to_str()?.eq_ignore_ascii_case("als") {
        return None;
    }
    let stamp = revision(fs::symlink_metadata(path).ok()?)?;
    if Some(stamp.as_str()) == previous {
        return Some(Capture::Unchanged(Source::Saved));
    }
    let file = File::open(path).ok()?;
    if revision(file.metadata().ok()?)? != stamp {
        return None;
    }
    let mut file = BufReader::new(file);
    let input: Box<dyn Read> =
        if file.fill_buf().ok()?.starts_with(&[0x1f, 0x8b]) { Box::new(MultiGzDecoder::new(file)) } else { Box::new(file) };
    let mut reader = Reader::default();
    scan_xml_stream(input, &mut reader, ScanOptions { signal: Some(signal), max_bytes: Some(1 << 30) }).ok()?;
    if revision(fs::symlink_metadata(path).ok()?)? != stamp {
        return None;
    }
    Some(Capture::Complete(Snapshot { source: Source::Saved, revision: stamp, facts: reader.finish()? }))
}

#[derive(Default)]
struct Reader {
    stack: Vec<String>,
    ids: Vec<Option<i64>>,
    event_count: usize,
    pitch: Option<u8>,
    pitch_start: usize,
    point_count: usize,
    set: bool,
    tracks: bool,
    invalid: bool,
    facts: Vec<Fact>,
    owners: Vec<(usize, usize)>, // element depth, index in facts
    keys: HashSet<String>,
    settings: HashMap<usize, (usize, usize)>,
    targets: HashMap<i64, Option<(usize, String)>>,
    envelopes: Vec<usize>,
    macros: HashMap<(usize, String), String>,
    notes: usize,
    pitches: HashMap<u8, usize>,
    velocity: Option<(f64, f64)>,
}

fn text(attrs: &str) -> Option<String> {
    attribute(attrs, "Value").filter(|s| !s.is_empty()).map(|s| s.chars().take(256).collect())
}
fn number(attrs: &str, name: &str) -> Option<f64> {
    attribute(attrs, name)?.parse::<f64>().ok().filter(|f| f.is_finite())
}
fn id(attrs: &str) -> Option<i64> {
    attribute(attrs, "Id")?.parse().ok()
}
fn scalar(attrs: &str) -> Option<Value> {
    match attribute(attrs, "Value")?.as_str() {
        "true" => Some(json!(true)),
        "false" => Some(json!(false)),
        value => value.parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| json!(v)),
    }
}

impl Reader {
    fn finish(mut self) -> Option<Vec<Fact>> {
        if self.invalid || !self.set || !self.tracks || !self.stack.is_empty() || !self.owners.is_empty() {
            return None;
        }
        // A clip may be saved before the device it modulates. Resolve after seeing the
        // complete document. Leave unknown and ambiguous IDs explicitly unresolved.
        for index in self.envelopes {
            let Some(id) = self.facts[index].data["pointee"].as_i64() else { continue };
            let Some(Some((owner, field))) = self.targets.get(&id) else { continue };
            let label = field.rsplit(':').next().unwrap_or(field);
            let name = self.macros.get(&(*owner, label.into())).map(String::as_str).unwrap_or(label);
            let target = &self.facts[*owner];
            let link = json!({"key":target.key,"owner":target.name,"field":field,"name":name,"track":target.track});
            self.facts[index].name = name.to_owned();
            for page in self.facts[index + 1..].iter_mut().take_while(|f| f.kind == "events") {
                page.name = name.to_owned();
            }
            self.facts[index].data["target"] = link;
        }
        Some(self.facts)
    }
    fn start(&mut self, kind: &str, name: &str, attrs: &str, mut data: Value) -> usize {
        let index = self.facts.len();
        let mut key = String::new();
        if let Some(&(_, owner)) = self.owners.last() {
            key.push_str(&self.facts[owner].key);
            data["parent"] = json!(key);
            key.push(':');
        }
        if let Some(slot) = data["slot"].as_i64() {
            key.push_str(&format!("slot{slot}:"));
        }
        key.push_str(kind);
        if let Some(id) = id(attrs) {
            data["id"] = json!(id);
            key.push_str(&id.to_string());
        }
        // A clip ID, for instance, can be local to a single Session slot.
        if !self.keys.insert(key.clone()) {
            key.push_str(&format!(".{index}"));
        }
        if key.len() > 512 {
            self.invalid = true;
        }
        self.facts.push(Fact { kind: kind.into(), key, track: String::new(), name: name.into(), data });
        self.owners.push((self.stack.len(), index));
        index
    }

    fn setting(&mut self, owner: usize, field: &str, value: Value) {
        // Keep blocks small enough to read even for instruments with hundreds of controls.
        let last = self.settings.get(&owner).copied();
        let block = last.map(|(index, _)| index).filter(|&i| self.facts[i].data["values"].as_array().is_some_and(|v| v.len() < 20));
        let index = block.unwrap_or_else(|| {
            let i = self.facts.len();
            let parent = &self.facts[owner];
            let part = last.map_or(0, |(_, n)| n + 1);
            self.facts.push(Fact {
                kind: "settings".into(),
                key: format!("{}:s{part}", parent.key),
                name: parent.name.clone(),
                track: String::new(),
                data: json!({"owner":parent.key,"values":[]}),
            });
            self.settings.insert(owner, (i, part));
            i
        });
        self.facts[index].data["values"].as_array_mut().unwrap().push(json!([field, value]));
    }

    // Each page names the enclosing clip or envelope. Order is document order, in
    // the source timebase, including disabled notes and Live's initial automation event.
    fn event(&mut self, owner: usize, kind: &str, offset: usize, values: Value) {
        self.event_count += 1;
        if self.event_count > 500_000 {
            self.invalid = true;
            return;
        }
        if offset.is_multiple_of(32) {
            let parent = &self.facts[owner];
            let columns =
                if kind == "events" { "time,value,curve1x?,curve1y?,curve2x?,curve2y?" } else { "time,duration,velocity,enabled" };
            self.facts.push(Fact {
                kind: kind.into(),
                name: parent.name.clone(),
                key: format!("{}:{kind}:{offset:06}", parent.key),
                track: String::new(),
                data: json!({"parent":parent.key,"offset":offset,"columns":columns,"rows":[]}),
            });
        }
        let Some(rows) = self.facts.last_mut().and_then(|f| f.data["rows"].as_array_mut()) else {
            self.invalid = true;
            return;
        };
        rows.push(values);
    }
    fn field(&self, base: usize) -> String {
        let start = (base + 1).max(self.stack.len().saturating_sub(4));
        self.stack
            .iter()
            .zip(&self.ids)
            .skip(start)
            .map(|(tag, id)| match id {
                Some(id) => format!("{tag}[{id}]"),
                None => tag.clone(),
            })
            .collect::<Vec<_>>()
            .join(":")
    }

    fn visit(&mut self, tag: &str, attrs: &str) {
        let depth = self.stack.len();
        let parent = self.stack.last().map(String::as_str).unwrap_or("");
        if depth == 0 {
            self.invalid = tag != "Ableton" || self.set;
            return;
        }
        if depth == 1 && tag == "LiveSet" {
            self.invalid = self.set;
            self.set = true;
            return;
        }
        if !self.set || self.stack.get(1).is_none_or(|s| s != "LiveSet") {
            return;
        }
        if depth == 2 && tag == "Tracks" {
            self.tracks = true;
        }
        let Some(&(base, owner)) = self.owners.last() else {
            if (depth == 2 || (depth == 3 && parent == "Tracks"))
                && matches!(tag, "AudioTrack" | "MidiTrack" | "GroupTrack" | "ReturnTrack" | "MasterTrack" | "MainTrack")
            {
                self.start("track", tag, attrs, json!({"type":tag}));
            }
            return;
        };
        let within = depth - base;
        let kind = self.facts[owner].kind.as_str();
        if kind == "envelope" {
            let data = &mut self.facts[owner].data;
            if tag == "PointeeId" && parent == "EnvelopeTarget" {
                if let Some(value) = attribute(attrs, "Value").and_then(|v| v.parse::<i64>().ok()) {
                    data["pointee"] = json!(value);
                }
            } else if matches!(tag, "FloatEvent" | "EnumEvent" | "BoolEvent") {
                let count = data["events"].as_u64().unwrap_or(0);
                data["events"] = json!(count + 1);
                if let Some(value) = scalar(attrs) {
                    if let Some(v) = value.as_f64() {
                        for (key, n) in [("min", f64::min as fn(f64, f64) -> f64), ("max", f64::max)] {
                            data[key] = json!(n(v, data[key].as_f64().unwrap_or(v)));
                        }
                    }
                    let time = number(attrs, "Time");
                    let event = json!({"time":time,"value":value});
                    if count == 0 {
                        data["first"] = event.clone();
                    }
                    data["last"] = event;
                    let mut point = vec![json!(time), value];
                    if attrs.contains("CurveControl") {
                        point.extend(
                            ["CurveControl1X", "CurveControl1Y", "CurveControl2X", "CurveControl2Y"].map(|key| json!(number(attrs, key))),
                        );
                    }
                    self.event(owner, "events", count as usize, Value::Array(point));
                }
            }
            return;
        }
        if matches!(tag, "AutomationEnvelope" | "ClipEnvelope") {
            let clip = kind == "clip";
            if clip {
                let data = &mut self.facts[owner].data;
                data["envelopes"] = json!(data["envelopes"].as_u64().unwrap_or(0) + 1);
            }
            let index = self.start("envelope", tag, attrs, json!({"scope":if clip {"clip"}else{"arrangement"},"events":0}));
            self.envelopes.push(index);
            return;
        }
        if kind == "clip" {
            let clip = &mut self.facts[owner];
            match tag {
                "Name" if within == 1 => {
                    if let Some(value) = text(attrs) {
                        clip.name = value;
                    }
                }
                "CurrentStart" | "CurrentEnd" | "Disabled" | "Muted" if within == 1 => {
                    if let Some(v) = scalar(attrs) {
                        clip.data[tag] = v;
                    }
                }
                "LoopStart" | "LoopEnd" | "LoopOn" | "StartRelative" if parent == "Loop" => {
                    if let Some(v) = scalar(attrs) {
                        clip.data[tag] = v;
                    }
                }
                "KeyTrack" => {
                    self.notes = 0;
                    self.pitch = None;
                    self.pitch_start = self.point_count;
                }
                "MidiNoteEvent" => {
                    self.notes += 1;
                    clip.data["notes"] = json!(clip.data["notes"].as_u64().unwrap_or(0) + 1);
                    let velocity = number(attrs, "Velocity");
                    if let Some(v) = velocity {
                        let (lo, hi) = self.velocity.unwrap_or((v, v));
                        self.velocity = Some((lo.min(v), hi.max(v)));
                    }
                    let enabled = attribute(attrs, "IsEnabled").and_then(|s| s.parse::<bool>().ok());
                    self.event(
                        owner,
                        "notes",
                        self.point_count,
                        json!([number(attrs, "Time"), number(attrs, "Duration"), velocity, enabled]),
                    );
                    self.point_count += 1;
                }
                "MidiKey" if parent == "KeyTrack" => {
                    self.pitch = attribute(attrs, "Value").and_then(|v| v.parse::<u8>().ok());
                }
                _ => {}
            }
            return;
        }
        if matches!(tag, "AudioClip" | "MidiClip") {
            let has = |name: &str| self.stack.iter().any(|s| s == name);
            let lane = if has("ClipSlotList") {
                "session"
            } else if has("ArrangerAutomation") && has("MainSequencer") {
                "arrangement"
            } else {
                return;
            };
            if has("FreezeSequencer") {
                return;
            }
            // The numbered slot can wrap a second, unnumbered ClipSlot/Value pair.
            let slot = self.stack.iter().zip(&self.ids).rev().find_map(|(tag, index)| (tag == "ClipSlot").then_some(*index).flatten());
            self.start("clip", tag, attrs, json!({"type":tag,"lane":lane,"slot":slot,"notes":0,"envelopes":0}));
            self.point_count = 0;
            self.velocity = None;
            self.pitches.clear();
            return;
        }
        if parent == "Devices" {
            self.start("device", tag, attrs, json!({"class":tag}));
            return;
        }
        if parent == "Branches" {
            self.start("chain", tag, attrs, json!({"type":tag}));
            return;
        }
        if matches!(tag, "AudioInputRouting" | "MidiInputRouting" | "AudioOutputRouting" | "MidiOutputRouting" | "RoutedInput") {
            self.start("route", tag, attrs, json!({}));
            return;
        }
        if kind == "route" && matches!(tag, "Target" | "UpperDisplayString" | "LowerDisplayString") {
            if let Some(v) = text(attrs) {
                self.facts[owner].data[tag] = json!(v);
            }
            return;
        }
        if within == 2 && parent == "Name" && matches!(tag, "EffectiveName" | "UserName") || within == 1 && tag == "UserName" {
            if let Some(v) = text(attrs) {
                self.facts[owner].name = v;
            }
            return;
        }
        if (tag == "PlugName" && parent == "VstPluginInfo") || (tag == "Name" && matches!(parent, "Vst3PluginInfo" | "AuPluginInfo")) {
            if let Some(v) = text(attrs) {
                self.facts[owner].data["plugin"] = json!(v);
            }
            return;
        }
        if let Some(index) = tag.strip_prefix("MacroDisplayNames.").and_then(|n| n.parse::<u8>().ok()) {
            if let Some(v) = text(attrs) {
                self.macros.insert((owner, format!("MacroControls.{index}")), v.clone());
                self.setting(owner, tag, json!(v));
            }
            return;
        }
        match tag {
            "TrackGroupId" | "Freeze" if kind == "track" && within == 1 => {
                if let Some(v) = scalar(attrs) {
                    self.facts[owner].data[tag] = v;
                }
            }
            "Min" | "Max" | "CrossfadeMin" | "CrossfadeMax"
                if kind == "chain" && (parent.ends_with("Range") || parent.ends_with("Zone")) =>
            {
                if let Some(v) = scalar(attrs) {
                    self.setting(owner, &format!("{parent}/{tag}"), v);
                }
            }
            "Manual" => {
                if let Some(v) = scalar(attrs) {
                    let field = self.field(base);
                    self.setting(owner, &field, v);
                }
            }
            "AutomationTarget" | "ModulationTarget" => {
                if let Some(id) = id(attrs).filter(|id| *id >= 0) {
                    let field = self.field(base);
                    self.targets.entry(id).and_modify(|target| *target = None).or_insert(Some((owner, field)));
                    if self.targets.len() > 250_000 {
                        self.invalid = true;
                    }
                }
            }
            _ => {}
        }
    }
}

impl TagHandler for Reader {
    fn open(&mut self, tag: &str, attrs: &str, _empty: bool) {
        if self.invalid {
            return;
        }
        if tag.len() > 96 || self.stack.len() >= 192 || self.facts.len() >= MAX_FACTS {
            self.invalid = true;
            return;
        }
        self.visit(tag, attrs);
        self.ids.push(if attrs.contains("Id=") { id(attrs) } else { None });
        self.stack.push(tag.into());
    }
    fn close(&mut self, tag: &str) {
        if self.invalid {
            return;
        }
        self.ids.pop();
        if self.stack.pop().as_deref() != Some(tag) {
            self.invalid = true;
            return;
        }
        if tag == "KeyTrack" && self.owners.last().is_some_and(|&(_, i)| self.facts[i].kind == "clip") {
            // MidiKey may follow the notes. Fill in the pitch on this key track's rows only.
            if let Some(key) = self.pitch {
                *self.pitches.entry(key).or_default() += self.notes;
            }
            let mut remaining = self.point_count.saturating_sub(self.pitch_start);
            for page in self.facts.iter_mut().rev().take_while(|f| f.kind == "notes") {
                if remaining == 0 {
                    break;
                }
                page.data["columns"] = json!("time,duration,velocity,enabled,pitch");
                for row in page.data["rows"].as_array_mut().unwrap().iter_mut().rev().take(remaining) {
                    row.as_array_mut().unwrap().push(json!(self.pitch));
                    remaining -= 1;
                }
            }
        }
        if let Some(&(depth, index)) = self.owners.last().filter(|(depth, _)| *depth == self.stack.len()) {
            self.owners.pop();
            if self.facts[index].kind == "track" {
                let name = self.facts[index].name.clone();
                for f in &mut self.facts[index..] {
                    f.track = name.clone();
                }
            } else if self.facts[index].kind == "clip" {
                let clip = &mut self.facts[index];
                if let Some(range) = self.velocity {
                    clip.data["velocityRange"] = json!(range);
                }
                if !self.pitches.is_empty() {
                    let mut counts: Vec<_> = self.pitches.drain().collect();
                    counts.sort_unstable();
                    clip.data["notesByPitch"] = json!(counts);
                }
            }
            debug_assert_eq!(depth, self.stack.len());
        }
    }
    fn stop(&mut self) -> bool {
        self.invalid
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::GzEncoder, Compression};
    use std::io::Write;

    // The target is declared later and a different instrument has the same track name.
    const XML: &str = r#"<Ableton><LiveSet><Tracks>
    <MidiTrack Id="17"><Name><EffectiveName Value="Signal"/></Name><DeviceChain>
      <MidiInputRouting><Target Value="MidiIn/Track.29"/><LowerDisplayString Value="Post FX"/></MidiInputRouting>
      <MainSequencer>
        <ArrangerAutomation><Events>
          <MidiClip Id="0"><Name Value="HOLD"/><CurrentStart Value="3.25"/><Envelopes><Envelopes>
            <ClipEnvelope Id="0"><EnvelopeTarget><PointeeId Value="25"/></EnvelopeTarget>
              <Automation><Events><FloatEvent Time="0" Value="1"/><FloatEvent Time="1.5" Value="0.25"/><FloatEvent Time="2" Value="0"/></Events></Automation>
            </ClipEnvelope>
          </Envelopes></Envelopes></MidiClip>
        </Events></ArrangerAutomation>
        <ClipSlotList><ClipSlot Id="12"><ClipSlot><Value><MidiClip Id="0"><Name Value="Command"/>
          <Notes><KeyTracks><KeyTrack><Notes><MidiNoteEvent Time="0.5" Duration="2" Velocity="1" IsEnabled="false"/><MidiNoteEvent Velocity="99"/></Notes><MidiKey Value="15"/></KeyTrack><KeyTrack><MidiKey Value="24"/><Notes><MidiNoteEvent Time="1" Velocity="50"/></Notes></KeyTrack></KeyTracks></Notes>
        </MidiClip></Value></ClipSlot></ClipSlot></ClipSlotList>
      </MainSequencer>
      <DeviceChain><Devices>
        <InstrumentGroupDevice Id="0">
          <UserName Value="Switch"/><MacroControls.0><Manual Value="1"/><ModulationTarget Id="25"/></MacroControls.0>
          <MacroDisplayNames.0 Value="Mute &amp; Hold"/>
          <Branches><InstrumentBranch Id="0"><Name><EffectiveName Value="Side"/></Name>
          <ReceivingNoteRange><Min Value="24"/><Max Value="75"/></ReceivingNoteRange>
          <DeviceChain><Devices>
            <PluginDevice Id="0"><PluginDesc><Vst3PluginInfo><Name Value="Tone"/>
              <Preset><Buffer>binary-state</Buffer></Preset><Path Value="private-file"/>
            </Vst3PluginInfo></PluginDesc></PluginDevice>
          </Devices></DeviceChain></InstrumentBranch></Branches>
        </InstrumentGroupDevice>
      </Devices></DeviceChain>
    </DeviceChain></MidiTrack>
    <AudioTrack Id="29"><Name><EffectiveName Value="Signal"/></Name></AudioTrack></Tracks>
    <MainTrack><DeviceChain><Mixer><Tempo><AutomationTarget Id="42"/></Tempo></Mixer></DeviceChain>
      <AutomationEnvelopes><AutomationEnvelope Id="1"><EnvelopeTarget><PointeeId Value="42"/></EnvelopeTarget>
      <Automation><Events><FloatEvent Time="-63072000" Value="240"/><FloatEvent Time="11" Value="830"/></Events></Automation>
      </AutomationEnvelope></AutomationEnvelopes>
    </MainTrack></LiveSet></Ableton>"#;

    #[tokio::test]
    async fn reads_modulation_even_on_note_free_clips_and_keeps_saved_data_distinct() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Test.als");
        let mut writer = GzEncoder::new(File::create(&path).unwrap(), Compression::fast());
        writer.write_all(XML.as_bytes()).unwrap();
        writer.finish().unwrap();
        let file = Some(path.to_string_lossy().into_owned());
        let Capture::Complete(snapshot) = read(file.clone(), None, Signal::new()).await else { panic!("saved fixture") };
        let facts = &snapshot.facts;
        let fact = |kind: &str, name: &str| facts.iter().find(|f| f.kind == kind && f.name == name).unwrap();
        let clip = fact("clip", "HOLD");
        assert_eq!(clip.data["notes"], 0);
        assert_eq!(clip.data["envelopes"], 1);
        assert_eq!(clip.data["CurrentStart"], 3.25);
        let envelope = fact("envelope", "Mute & Hold");
        assert_eq!(envelope.data["parent"], clip.key);
        assert_eq!(envelope.data["target"]["owner"], "Switch");
        assert_eq!(envelope.data["target"]["field"], "MacroControls.0");
        assert_eq!(envelope.data["events"], 3);
        assert_eq!(fact("events", "Mute & Hold").data["rows"][1], json!([1.5, 0.25]));
        assert_eq!(fact("clip", "Command").data["slot"], 12);
        assert_eq!(fact("notes", "Command").data["rows"][0], json!([0.5, 2., 1., false, 15]));
        assert_eq!(fact("notes", "Command").data["rows"][2][4], 24);
        assert_eq!(fact("clip", "Command").data["notesByPitch"], json!([[15, 2], [24, 1]]));
        assert_eq!(fact("clip", "Command").data["velocityRange"], json!([1., 99.]));
        assert_eq!(fact("route", "MidiInputRouting").data["LowerDisplayString"], "Post FX");
        assert_eq!(fact("device", "PluginDevice").data["parent"], fact("chain", "Side").key);
        assert_eq!(fact("device", "PluginDevice").data["plugin"], "Tone");
        assert_eq!(fact("envelope", "Tempo").data["max"], 830.);
        assert_eq!(facts.iter().filter(|f| f.kind == "track" && f.name == "Signal").count(), 2);
        let all = json!(facts).to_string();
        assert!(!all.contains("private-file") && !all.contains("binary-state"));
        assert!(matches!(read(file.clone(), Some(&snapshot.revision), Signal::new()).await, Capture::Unchanged(Source::Saved)));
        for bad in ["<Ableton><LiveSet><Tracks/>", "<Ableton><LiveSet><Tracks/></Wrong></Ableton>", "<Ableton><LiveSet/></Ableton>"] {
            fs::write(&path, bad).unwrap();
            assert!(matches!(read(file.clone(), Some(&snapshot.revision), Signal::new()).await, Capture::Unavailable(Source::Saved, _)));
        }
        fs::write(&path, XML.replace("HOLD", "Other")).unwrap();
        let Capture::Complete(next) = read(file, Some(&snapshot.revision), Signal::new()).await else { panic!("new save") };
        assert_eq!(next.facts.iter().find(|f| f.key == clip.key).unwrap().name, "Other");
    }
}
