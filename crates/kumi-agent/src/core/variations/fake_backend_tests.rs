//! The variations tool against a fake DAW of sixteen steps, with no DAW at all: what core owns, the same for every backend
//! (numbering across makes, keep, change, drop and "rest", the checks and their warnings, the sets kept across a restart,
//! takes found again by their names, and when takes are rendered and drawn again).
use super::backend::{ReadTake, Rendered, RestoreTake, Rewritten, Room, Set, Source, Undroppable, VariationsBackend, Words};
use super::heard::Heard;
use super::tool::{names, Variations};
use super::{Material, Rng};
use async_trait::async_trait;
use kumi_common::abort::Signal;
use kumi_types::contracts::{JsonObject, KernelTool};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

const STEPS: usize = 16;
const BEAT: [u8; STEPS] = [9, 0, 0, 5, 0, 0, 7, 0, 9, 0, 0, 5, 0, 0, 7, 0];

/// Sixteen steps, each a level 0 to 9 (0 plays nothing).
#[derive(Debug, Clone, PartialEq)]
struct Steps(Vec<u8>);

impl Material for Steps {
    fn distance(&self, other: &Self) -> f64 {
        self.0.iter().zip(&other.0).filter(|(a, b)| a != b).count() as f64 / STEPS as f64
    }

    fn silent(&self) -> bool {
        self.0.iter().all(|level| *level == 0)
    }
}

/// The fake DAW: its takes by id (name and steps), the changes it made, whether it plays, the renders it made and how many of
/// the next takes rendered clip. `generation` moves when it starts again: places from before are unknown then. `unreadable`: a
/// take whose reads fail.
#[derive(Default)]
struct Daw {
    takes: RefCell<BTreeMap<u64, (String, Steps)>>,
    next: Cell<u64>,
    changes: Cell<usize>,
    restores: RefCell<BTreeMap<String, RestoreTake>>,
    playing: Cell<bool>,
    /// The DAW can't say whether it plays (its focus read fails); it starts playing once it made this many renders (0: never).
    focus_fails: Cell<bool>,
    plays_after: Cell<usize>,
    renders: Cell<usize>,
    edit_on_render: Cell<bool>,
    stop_at: Cell<Option<u64>>,
    stop_after_render: Cell<bool>,
    undo_during_render: RefCell<Option<Steps>>,
    undo_during_second_write: RefCell<Option<Steps>>,
    edit_during_rewrite: Cell<Option<u64>>,
    clips: Cell<usize>,
    /// Where the source peaks in a render, as a take that doesn't clip does (−6 dBFS by default), and where takes that clip
    /// peak, render by render (the last again once the others are used; 0 dBFS by default): a level a turn-down didn't move.
    source_peak: Cell<Option<f64>>,
    clip_peaks: RefCell<Vec<f64>>,
    /// The DAW can't turn a take down; what it was asked to turn down (dB) and the take it was.
    gainless: Cell<bool>,
    quieted: RefCell<Vec<(f64, Steps)>>,
    generation: Cell<u64>,
    unreadable: Cell<Option<u64>>,
    /// Kept sets' keys as their sources' places give them now (a position the producer moved).
    moved: RefCell<BTreeMap<String, String>>,
    /// Why a take stays out of a drop, by its id.
    undroppable: RefCell<BTreeMap<u64, Undroppable>>,
    /// Why Kumi can't tell a take that holds other than it was kept from an edited one (the DAW moves what Kumi writes).
    unsure: RefCell<Option<String>>,
    /// How many new takes have an empty place (None: always room).
    room: Cell<Option<usize>>,
}

impl Daw {
    fn change(&self) -> String {
        self.changes.set(self.changes.get() + 1);
        format!("c{}", self.changes.get())
    }

    fn names(&self) -> Vec<String> {
        self.takes.borrow().values().map(|(name, _)| name.clone()).collect()
    }
}

struct Fake(Rc<Daw>);

static WORDS: Words = Words {
    app: "Fake",
    sources: "{steps: sixteen levels 0–9, name}",
    anchors: "steps every take keeps",
    ops: "flip {amount}: flips that share of the steps",
    lines: "{step, level}",
    places: "the end",
    place_names: &["end"],
    at: "nothing",
    options: "none",
    extract: None,
    hears: None,
    rewrites: None,
    drops: None,
    idioms: "",
    directions: &["a few flipped", "some flipped", "more flipped", "many flipped"],
    source_schema: r#"{"type": "object"}"#,
    op_schema: r#"{"type": "object"}"#,
    options_schema: r#"{"type": "object"}"#,
    at_schema: r#"{"type": "object"}"#,
};

fn id_of(row: &Value) -> u64 {
    row["id"].as_u64().unwrap_or(0)
}

#[async_trait(?Send)]
impl VariationsBackend for Fake {
    type Material = Steps;
    type Data = ();

    fn words(&self) -> &'static Words {
        &WORDS
    }

    async fn project_key(&self, _: &Signal) -> Option<String> {
        Some("song 1".into())
    }

    async fn source(&self, input: &JsonObject, _: &Signal) -> Result<Source<Steps, ()>, String> {
        let source = input.get("source").cloned().unwrap_or(Value::Null);
        let material = source["steps"].as_array().map(|steps| Steps(steps.iter().map(|level| level.as_u64().unwrap_or(0) as u8).collect()));
        let name = source["name"].as_str().unwrap_or("Beat");
        let key = source["key"].as_str().map_or_else(|| name.to_lowercase(), str::to_owned);
        Ok(Source { label: format!("steps of “{name}”"), short: name.into(), key, material, data: () })
    }

    async fn key_now(&self, source: &Source<Steps, ()>, _: &Signal) -> Option<String> {
        self.0.moved.borrow().get(&source.key).cloned()
    }

    fn direction_ops(&self, _: &Source<Steps, ()>, direction: &str) -> Vec<Value> {
        let amount = match direction {
            "a few flipped" => 0.15,
            "some flipped" => 0.2,
            "more flipped" => 0.25,
            _ => 0.3,
        };
        vec![json!({"op": "flip", "amount": amount})]
    }

    fn check_ops(&self, _: &Source<Steps, ()>, ops: &[Value]) -> Result<(), String> {
        match ops.iter().find(|op| op["op"] != "flip") {
            Some(op) => Err(format!("{op}: op is flip")),
            None => Ok(()),
        }
    }

    fn apply_ops(&self, ops: &[Value], factor: f64, take: &mut Steps, _: &Steps, rng: &mut Rng) -> Result<Vec<String>, String> {
        let mut said = Vec::new();
        for op in ops {
            let share = op["amount"].as_f64().unwrap_or(0.2) * factor;
            let at = rng.choose(STEPS, ((share * STEPS as f64).round() as usize).clamp(1, STEPS));
            for step in &at {
                take.0[*step] = if take.0[*step] == 0 { 5 } else { 0 };
            }
            said.push(format!("flipped steps {at:?}"));
        }
        Ok(said)
    }

    fn written(&self, _: &Set<Self>, lines: &[Value], _: &Steps) -> Result<Steps, String> {
        let mut steps = Steps(vec![0; STEPS]);
        for line in lines {
            let step = line["step"].as_u64().filter(|step| (*step as usize) < STEPS).ok_or("step is 0 to 15")? as usize;
            steps.0[step] = line["level"].as_u64().unwrap_or(5).min(9) as u8;
        }
        Ok(steps)
    }

    fn empty(&self, _: &Set<Self>) -> Steps {
        Steps(vec![0; STEPS])
    }

    fn anchors_kept(&self, _: &Steps, _: &Steps) -> Result<(), String> {
        Ok(())
    }

    fn judge(&self, _: Option<&Steps>, _: &Steps, _: &[Value], _: f64) -> Vec<String> {
        vec![]
    }

    fn digest(&self, material: &Steps) -> String {
        format!("{:?}", material.0)
    }

    fn unsure(&self, _: &Steps) -> Option<String> {
        self.0.unsure.borrow().clone()
    }

    /// Each step that plays a level lower (as low as 1).
    fn quieter(&self, take: &Steps, db: f64) -> Result<Steps, String> {
        if self.0.gainless.get() {
            return Err("Fake can't turn a take down".into());
        }
        self.0.quieted.borrow_mut().push((db, take.clone()));
        Ok(Steps(take.0.iter().map(|level| if *level > 1 { level - 1 } else { *level }).collect()))
    }

    async fn write_new(
        &self,
        set: &Set<Self>,
        number: usize,
        material: &Steps,
        _: &Signal,
    ) -> Result<(String, Value, String), (String, bool)> {
        let daw = &self.0;
        let id = daw.next.get() + 1;
        if daw.stop_at.get() == Some(id) {
            return Err(("write stopped".into(), true));
        }
        daw.next.set(id);
        let [name, _] = names(number, &set.source.short);
        daw.takes.borrow_mut().insert(id, (name, material.clone()));
        Ok((daw.change(), json!({"id": id, "gen": daw.generation.get()}), format!("take:{id}")))
    }

    async fn find(&self, set: &mut Set<Self>, numbers: &[usize], _: &Signal) -> Result<Vec<Value>, String> {
        let daw = &self.0;
        let takes = daw.takes.borrow();
        let short = set.source.short.clone();
        let mut rows = Vec::new();
        for number in numbers {
            let Some(take) = set.take_mut(*number) else {
                rows.push(Value::Null);
                continue;
            };
            let row = if take.place["gen"].as_u64() == Some(daw.generation.get()) {
                let id = take.place["id"].as_u64().unwrap_or(0);
                if let Some((_, steps)) = takes.get(&id) {
                    // Like Live, the look locates the take and reads its material at once.
                    json!({"ref": format!("take:{id}"), "id": id, "read": steps.0})
                } else {
                    json!({"gone": true})
                }
            } else {
                // (a place from before the DAW started again: the take by the name Kumi gave it)
                let wanted = names(*number, &short);
                match takes.iter().find(|(_, (name, _))| wanted.contains(name)) {
                    Some((id, _)) => {
                        take.place = json!({"id": id, "gen": daw.generation.get()});
                        json!({"ref": format!("take:{id}"), "id": id})
                    }
                    None => json!({}),
                }
            };
            rows.push(row);
        }
        Ok(rows)
    }

    async fn current(&self, _: &Set<Self>, row: &Value, _: &Signal) -> Result<ReadTake<Steps>, String> {
        if self.0.unreadable.get() == Some(id_of(row)) {
            return Err("the DAW was busy".into());
        }
        if let Some(read) = row.get("read") {
            return Ok(ReadTake { material: Steps(serde_json::from_value(read.clone()).unwrap()), other_edits: false });
        }
        self.0
            .takes
            .borrow()
            .get(&id_of(row))
            .map(|(_, steps)| ReadTake { material: steps.clone(), other_edits: false })
            .ok_or("gone".into())
    }

    async fn room(&self, _: &Set<Self>, _: &Signal) -> Result<Option<Room>, String> {
        Ok(self.0.room.get().map(|fits| Room { fits, words: format!("the fake has {fits} empty places") }))
    }

    async fn at_is_empty(&self, _: &Set<Self>, _: usize, _: &Value, at: &JsonObject, _: &Signal) -> Result<(), String> {
        match at.get("empty") {
            Some(Value::Bool(true)) => Ok(()),
            _ => Err("a take is there".into()),
        }
    }

    async fn rewrite(
        &self,
        _: &Set<Self>,
        row: &Value,
        _: &Steps,
        after: &Steps,
        restore: RestoreTake,
        _: &Signal,
    ) -> Result<Rewritten<Steps>, (String, bool)> {
        let daw = &self.0;
        if daw.stop_at.get() == Some(id_of(row)) {
            return Err(("rewrite stopped".into(), true));
        }
        match daw.takes.borrow_mut().get_mut(&id_of(row)) {
            Some((_, steps)) => *steps = after.clone(),
            None => return Err(("gone".into(), false)),
        }
        if let Some(id) = daw.edit_during_rewrite.take() {
            daw.takes.borrow_mut().get_mut(&id).unwrap().1 = Steps(vec![4; 16]);
        }
        let change = daw.change();
        daw.restores.borrow_mut().insert(change.clone(), restore);
        if id_of(row) == 2 {
            if let Some(before) = daw.undo_during_second_write.borrow_mut().take() {
                daw.takes.borrow_mut().get_mut(&1).unwrap().1 = before;
                (daw.restores.borrow()["c3"].0)("c3", true);
            }
        }
        Ok((change, None))
    }

    async fn mark_kept(&self, set: &Set<Self>, number: usize, row: &Value, _: &Signal) -> Result<Option<String>, String> {
        let daw = &self.0;
        let [name, kept] = names(number, &set.source.short);
        {
            let mut takes = daw.takes.borrow_mut();
            let Some((now, _)) = takes.get_mut(&id_of(row)) else { return Err("gone".into()) };
            if *now != name {
                return Ok(None);
            }
            *now = kept;
        }
        Ok(Some(daw.change()))
    }

    async fn place(&self, _: &mut Set<Self>, _: usize, _: &Value, _: &JsonObject, _: &Signal) -> Result<Value, String> {
        Ok(json!("at the end"))
    }

    async fn undroppable(&self, _: &Set<Self>, _: usize, row: &Value, _: &Signal) -> Option<Undroppable> {
        self.0.undroppable.borrow().get(&id_of(row)).cloned()
    }

    async fn drop(&self, _: &Set<Self>, rows: &[(usize, Value)], _: &Signal) -> Result<(String, Value), (String, usize)> {
        let daw = &self.0;
        for (done, (_, row)) in rows.iter().enumerate() {
            if daw.stop_at.get() == Some(id_of(row)) {
                return Err(("drop stopped".into(), done));
            }
            daw.takes.borrow_mut().remove(&id_of(row));
        }
        Ok((daw.change(), json!({"display": {"title": format!("Deleted {} takes", rows.len())}})))
    }

    fn cant_render(&self) -> Option<String> {
        None
    }

    async fn playing(&self, _: &Signal) -> Option<bool> {
        let daw = &self.0;
        let started = daw.plays_after.get() > 0 && daw.renders.get() >= daw.plays_after.get();
        (!daw.focus_fails.get()).then_some(daw.playing.get() || started)
    }

    async fn render(&self, set: &mut Set<Self>, numbers: &[usize], with_source: bool, _: &Signal) -> Result<Rendered, String> {
        let daw = &self.0;
        daw.renders.set(daw.renders.get() + 1);
        if let Some(before) = daw.undo_during_render.borrow_mut().take() {
            daw.takes.borrow_mut().get_mut(&1).unwrap().1 = before;
            (daw.restores.borrow()["c3"].0)("c3", true);
        }
        if daw.stop_after_render.replace(false) {
            daw.stop_at.set(Some(1));
        }
        let heard = |steps: &Steps, peak: f64| Heard {
            peak,
            level: -18.,
            onsets: steps.0.iter().enumerate().filter(|(_, level)| **level > 0).map(|(step, _)| step as f64 * 0.125).collect(),
        };
        let peak = daw.source_peak.get().unwrap_or(-6.);
        let source = set.source.material.as_ref().filter(|_| with_source).map(|steps| heard(steps, peak));
        let mut takes = BTreeMap::new();
        for number in numbers {
            let Some(take) = set.take(*number) else { continue };
            let clips = daw.clips.get() > 0;
            let mut at = peak;
            if clips {
                daw.clips.set(daw.clips.get() - 1);
                let mut peaks = daw.clip_peaks.borrow_mut();
                at = if peaks.len() > 1 { peaks.remove(0) } else { peaks.first().copied().unwrap_or(0.) };
            }
            takes.insert(*number, Ok(heard(&take.material, at)));
        }
        if daw.edit_on_render.replace(false) {
            daw.takes.borrow_mut().get_mut(&1).unwrap().1 = Steps(vec![4; 16]);
        }
        Ok((source, takes))
    }

    fn short(&self, long: &str) -> String {
        long.into()
    }

    fn end_note(&self, _: &Set<Self>) -> Option<String> {
        None
    }

    async fn extract(&self, _: &JsonObject, _: &Signal) -> Result<Value, String> {
        Err("no extract".into())
    }

    fn material_json(&self, material: &Steps) -> Value {
        json!(material.0)
    }

    fn material_of(&self, value: &Value) -> Option<Steps> {
        Some(Steps(value.as_array()?.iter().map(|level| level.as_u64().unwrap_or(0) as u8).collect()))
    }

    fn data_json(&self, _: &()) -> Value {
        Value::Null
    }

    fn data_of(&self, _: &Value) -> Option<()> {
        Some(())
    }
}

/// Kumi (another run of it, when called again) with the fake DAW and Kumi's folder `home`.
fn kumi(daw: &Rc<Daw>, home: &std::path::Path) -> Rc<dyn KernelTool> {
    Variations::new(Fake(daw.clone()), home.into()).tool()
}

async fn run(tool: &Rc<dyn KernelTool>, value: Value) -> Result<Value, String> {
    let done = tool.execute(value.as_object().cloned().unwrap(), Signal::new()).await.unwrap();
    if done.is_error {
        Err(done.text)
    } else {
        Ok(serde_json::from_str(&done.text).unwrap())
    }
}

#[tokio::test(flavor = "current_thread")]
async fn takes_are_numbered_kept_changed_and_dropped_by_core_alone() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    let made = run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 4, "seed": 1})).await.unwrap();
    let takes = made["takes"].as_array().unwrap();
    assert_eq!(takes.len(), 4, "{made}");
    assert!(takes.iter().all(|take| take["line"].as_str().unwrap().contains(" \u{b7} heard: peak \u{2212}6.0 dBFS")), "{made}");
    assert_eq!(daw.changes.get(), 4, "each take its own change");
    assert_eq!(daw.renders.get(), 1, "one render for every take");
    assert_eq!(daw.names(), ["V1 \u{b7} Beat", "V2 \u{b7} Beat", "V3 \u{b7} Beat", "V4 \u{b7} Beat"]);

    let kept = run(&tool, json!({"action": "keep", "names": ["V1", "V3"]})).await.unwrap();
    assert_eq!(kept["rest"], json!(["V2", "V4"]), "{kept}");
    assert_eq!(daw.names(), ["V1 \u{b7} Beat \u{b7} kept", "V2 \u{b7} Beat", "V3 \u{b7} Beat \u{b7} kept", "V4 \u{b7} Beat"]);
    let before = daw.takes.borrow().clone();
    let changed = run(&tool, json!({"action": "change", "names": ["rest"]})).await.unwrap();
    assert_eq!(changed["changed"].as_array().unwrap().len(), 2, "{changed}");
    let after = daw.takes.borrow().clone();
    assert_eq!((&after[&1], &after[&3]), (&before[&1], &before[&3]), "the kept takes are as they were");
    assert!(after[&2] != before[&2] && after[&4] != before[&4], "the rest changed");
    assert!(run(&tool, json!({"action": "change", "names": ["V1"]})).await.unwrap_err().contains("V1 is kept"));
    let changes = daw.changes.get();
    let dropped = run(&tool, json!({"action": "drop"})).await.unwrap();
    assert_eq!(dropped["dropped"], json!(["V2", "V4"]), "{dropped}");
    assert_eq!(daw.changes.get(), changes + 1, "the rest go in one change");
    assert!(run(&tool, json!({"action": "drop"})).await.unwrap_err().contains("names no take"), "\"rest\" never reaches a kept take");

    // (the same source again goes on numbering; another source starts set 2, and set 1 is still there by number and by name)
    let more = run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 1, "seed": 2})).await.unwrap();
    assert_eq!((&more["set"], &more["takes"][0]["take"]), (&json!(1), &json!("V5")), "{more}");
    let other = run(&tool, json!({"action": "make", "source": {"steps": BEAT, "name": "Fill"}, "count": 1, "seed": 3})).await.unwrap();
    assert_eq!((&other["set"], &other["takes"][0]["take"]), (&json!(2), &json!("V1")), "{other}");
    assert_eq!(run(&tool, json!({"action": "list", "set": 1})).await.unwrap()["takes"].as_array().unwrap().len(), 3, "V1, V3, V5");
    assert_eq!(run(&tool, json!({"action": "list", "set": "beat"})).await.unwrap()["set"], 1);
}

#[tokio::test(flavor = "current_thread")]
async fn kept_takes_outlive_a_restart_and_takes_are_found_by_the_names_kumi_gave_them() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 3, "seed": 4, "listen": false})).await.unwrap();
    run(&tool, json!({"action": "keep", "names": ["V2"]})).await.unwrap();
    // (the producer renames V3: Kumi can't tell it's V3 once its place is lost)
    daw.takes.borrow_mut().get_mut(&3).unwrap().0 = "my fill".into();
    drop(tool);

    // (Kumi again, and the DAW started again: its places from before are unknown)
    daw.generation.set(1);
    let again = kumi(&daw, home.path());
    let listed = run(&again, json!({"action": "list"})).await.unwrap();
    assert!(listed["takes"][1].as_str().unwrap().ends_with("(kept)"), "{listed}");
    let dropped = run(&again, json!({"action": "drop"})).await.unwrap();
    assert_eq!(dropped["dropped"], json!(["V1"]), "found by its name: {dropped}");
    assert!(dropped["skipped"][0].as_str().unwrap().contains("can't find V3"), "{dropped}");
    assert_eq!(daw.names(), ["V2 \u{b7} Beat \u{b7} kept", "my fill"]);
}

#[tokio::test(flavor = "current_thread")]
async fn after_undo_restores_a_take_it_is_still_known_even_after_a_restart() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    run(&tool, json!({"action":"make","source":{"steps": BEAT},"count":2,"seed":1,"listen":false})).await.unwrap();
    let original = daw.takes.borrow().clone();
    let changed = run(&tool, json!({"action":"change","names":["rest"],"listen":false})).await.unwrap();
    assert_eq!(changed["changed"].as_array().unwrap().len(), 2, "{changed}");
    assert_ne!(daw.takes.borrow()[&1].1, original[&1].1);
    assert_ne!(daw.takes.borrow()[&2].1, original[&2].1);
    // V1 was undone through Kumi. V2 happens to hold the same notes as before
    // because the producer put them back by hand. Only V1 may be dropped.
    *daw.takes.borrow_mut() = original;
    let notify = daw.restores.borrow_mut().remove("c3").unwrap();
    (notify.0)("c3", true);
    assert_ne!(run(&tool, json!({"action":"list"})).await.unwrap()["takes"], changed["takes"]);
    (notify.0)("c3", false);
    assert_eq!(run(&tool, json!({"action":"list"})).await.unwrap()["takes"], changed["takes"]);
    (notify.0)("c3", true);
    drop(tool);
    let restarted = kumi(&daw, home.path());
    let dropped = run(&restarted, json!({"action":"drop","names":["rest"]})).await.unwrap();
    assert_eq!(dropped["dropped"], json!(["V1"]), "{dropped}");
    assert_eq!(daw.names(), ["V2 · Beat"]);
}

#[tokio::test(flavor = "current_thread")]
async fn a_native_undo_while_listening_survives_the_working_copy_being_saved() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    run(&tool, json!({"action":"make","source":{"steps":BEAT},"count":2,"seed":5,"listen":false})).await.unwrap();
    let previous = run(&tool, json!({"action":"list"})).await.unwrap()["takes"][0].clone();
    *daw.undo_during_render.borrow_mut() = Some(daw.takes.borrow()[&1].1.clone());
    let result = run(&tool, json!({"action":"change","names":["V1"]})).await.unwrap();
    assert!(daw.undo_during_render.borrow().is_none());
    assert_eq!(result["takes"][0], previous, "{result}");
    assert_eq!(result["changed"], json!([]), "{result}");
    assert!(result.get("heard").is_none(), "{result}");
    drop(tool);
    let restarted = kumi(&daw, home.path());
    assert_eq!(run(&restarted, json!({"action":"list"})).await.unwrap()["takes"][0], previous);
    let dropped = run(&restarted, json!({"action":"drop"})).await.unwrap();
    assert_eq!(dropped["dropped"], json!(["V1", "V2"]), "{dropped}");
}

#[tokio::test(flavor = "current_thread")]
async fn undo_during_make_preserves_the_new_take_refs_and_omits_older_takes() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    run(&tool, json!({"action":"make","source":{"steps":BEAT},"count":2,"seed":5,"listen":false})).await.unwrap();
    let before = daw.takes.borrow()[&1].1.clone();
    run(&tool, json!({"action":"change","names":["V1"],"listen":false})).await.unwrap();
    *daw.undo_during_render.borrow_mut() = Some(before);
    let result = run(&tool, json!({"action":"make","source":{"steps":BEAT},"count":2,"seed":9})).await.unwrap();
    assert!(daw.undo_during_render.borrow().is_none(), "{result}");
    let rows = result["takes"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{result}");
    assert_eq!(rows[0]["take"], "V3", "{result}");
    assert!(rows[0]["ref"].is_string() && rows[0]["line"].is_string(), "{result}");
    assert!(result.get("heard").is_none(), "{result}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_host_undo_during_the_second_write_also_updates_the_reply() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = hosted(&daw, home.path());
    approved(&tool, json!({"action":"make","source":{"steps":BEAT},"count":2,"seed":14})).await;
    *daw.undo_during_second_write.borrow_mut() = Some(daw.takes.borrow()[&1].1.clone());
    let result = approved(&tool, json!({"action":"change","names":["V1","V2"]})).await;
    assert!(daw.undo_during_second_write.borrow().is_none(), "{result}");
    let current = run(&tool, json!({"action":"list"})).await.unwrap();
    assert_eq!(result["takes"], current["takes"], "{result}");
    assert_eq!(result["changed"].as_array().unwrap().len(), 1, "{result}");
    assert_eq!(result["changed"][0]["take"], "V2");
}

#[tokio::test(flavor = "current_thread")]
async fn the_completed_part_of_an_interrupted_drop_stays_dropped() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    run(&tool, json!({"action":"make","source":{"steps":BEAT},"count":3,"seed":5,"listen":false})).await.unwrap();
    daw.stop_at.set(Some(2));
    assert!(run(&tool, json!({"action":"drop"})).await.unwrap_err().contains("drop stopped"));
    drop(tool);
    let restarted = kumi(&daw, home.path());
    let listed = run(&restarted, json!({"action":"list"})).await.unwrap();
    assert_eq!(listed["takes"].as_array().unwrap().len(), 2, "{listed}");
    assert_eq!(daw.names(), ["V2 · Beat", "V3 · Beat"]);
}

#[tokio::test(flavor = "current_thread")]
async fn a_take_the_producer_edited_or_deleted_is_left_out_of_a_drop() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 3, "seed": 5, "listen": false})).await.unwrap();
    daw.takes.borrow_mut().get_mut(&1).unwrap().1 .0[15] = 9;
    daw.takes.borrow_mut().remove(&2);
    let dropped = run(&tool, json!({"action": "drop"})).await.unwrap();
    assert_eq!(dropped["dropped"], json!(["V3"]), "{dropped}");
    assert!(dropped["skipped"][0].as_str().unwrap().contains("V1 was edited in Fake"), "{dropped}");
    assert!(dropped["skipped"][1].as_str().unwrap().contains("V2 isn't in the Fake any more"), "{dropped}");
    assert_eq!(daw.names(), ["V1 \u{b7} Beat"]);
    // (named, an edited take goes all the same, and the answer says it was edited)
    let named = run(&tool, json!({"action": "drop", "names": ["V1"]})).await.unwrap();
    assert_eq!((named["dropped"].clone(), named["edited"].clone()), (json!(["V1"]), json!(["V1"])), "{named}");
    assert!(daw.names().is_empty());
}

/// (#606) A take the DAW put where Kumi can't follow it (REAPER's ticks that bend) isn't called edited: Kumi says it can't
/// tell, and why, and leaves it to a change or a drop of the rest as it does an edited one.
#[tokio::test(flavor = "current_thread")]
async fn a_take_kumi_cant_tell_from_an_edited_one_is_left_as_it_is_and_says_why() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 2, "seed": 5, "listen": false})).await.unwrap();
    daw.takes.borrow_mut().get_mut(&1).unwrap().1 .0[15] = 9;
    *daw.unsure.borrow_mut() = Some("the fake moved its steps".into());
    let changed = run(&tool, json!({"action": "change", "names": ["V1"], "listen": false})).await.unwrap();
    assert_eq!(
        changed["skipped"],
        json!(["Kumi can't tell whether V1 was edited in Fake since it wrote it (the fake moved its steps): left as it is"]),
        "{changed}"
    );
    let dropped = run(&tool, json!({"action": "drop"})).await.unwrap();
    assert_eq!(dropped["dropped"], json!(["V2"]), "{dropped}");
    assert!(dropped["skipped"][0].as_str().unwrap().ends_with("(the fake moved its steps): left as it is (name it to drop it anyway)"));
    // (a take that holds what Kumi kept is never asked about)
    assert_eq!(daw.names(), ["V1 \u{b7} Beat"]);
}

#[tokio::test(flavor = "current_thread")]
async fn a_named_take_goes_past_an_edit_the_backend_sees_but_never_past_its_use_elsewhere() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 3, "seed": 5, "listen": false})).await.unwrap();
    daw.undroppable.borrow_mut().insert(1, Undroppable::Edited("was edited on its other tracks".into()));
    daw.undroppable.borrow_mut().insert(2, Undroppable::InUse("plays in 2 slots now".into()));
    let rest = run(&tool, json!({"action": "drop"})).await.unwrap();
    assert_eq!(rest["dropped"], json!(["V3"]), "{rest}");
    assert!(rest["skipped"][0].as_str().unwrap().contains("name it to drop it anyway"), "{rest}");
    let named = run(&tool, json!({"action": "drop", "names": ["V1", "V2"]})).await.unwrap();
    assert_eq!((named["dropped"].clone(), named["edited"].clone()), (json!(["V1"]), json!(["V1"])), "{named}");
    assert!(named["skipped"][0].as_str().unwrap().starts_with("V2 plays in 2 slots now"), "{named}");
    assert_eq!(daw.names(), ["V2 \u{b7} Beat"]);
}

#[tokio::test(flavor = "current_thread")]
async fn lines_the_model_writes_are_written_with_a_warning_and_operator_takes_meet_the_floors() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    let same: Vec<Value> =
        BEAT.iter().enumerate().filter(|(_, level)| **level > 0).map(|(step, level)| json!({"step": step, "level": level})).collect();
    let made = run(
        &tool,
        json!({"action": "make", "source": {"steps": BEAT}, "minDistance": 0.9, "listen": false, "takes": [{"direction": "as I wrote it", "lines": same}]}),
    )
    .await
    .unwrap();
    assert!(made["takes"][0]["line"].as_str().unwrap().contains("written as asked, though"), "{made}");
    assert_eq!(daw.changes.get(), 1);
    let refused = run(
        &tool,
        json!({"action": "make", "source": {"steps": BEAT}, "minDistance": 0.9, "listen": false, "takes": [{"ops": [{"op": "flip", "amount": 0.01}]}]}),
    )
    .await
    .unwrap();
    assert!(
        refused["takes"].as_array().unwrap().is_empty() && refused["skipped"][0].as_str().unwrap().contains("wasn't made"),
        "{refused}"
    );
    assert_eq!(daw.changes.get(), 1, "nothing written");
}

#[tokio::test(flavor = "current_thread")]
async fn a_take_edited_while_kumi_listens_survives_automatic_gain_and_redraws() {
    for gainless in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let daw = Rc::new(Daw::default());
        let tool = kumi(&daw, home.path());
        daw.gainless.set(gainless);
        daw.edit_on_render.set(true);
        daw.clips.set(1);
        let made = run(&tool, json!({"action":"make","source":{"steps":BEAT},"count":1,"seed":7})).await.unwrap();
        assert_eq!(daw.changes.get(), 1, "{made}");
        assert_eq!(daw.takes.borrow()[&1].1 .0, vec![4; 16]);
        assert!(made.to_string().contains("edited in Fake"), "{made}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_stop_from_the_daw_also_stops_listening_and_automatic_changes() {
    for gainless in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let daw = Rc::new(Daw::default());
        let tool = kumi(&daw, home.path());
        daw.gainless.set(gainless);
        daw.clips.set(2);
        daw.stop_at.set(Some(3));
        let made = run(&tool, json!({"action":"make","source":{"steps":BEAT},"count":3,"seed":7})).await.unwrap();
        assert_eq!(daw.renders.get(), 0, "{made}");
        assert_eq!(daw.changes.get(), 2, "{made}");
        daw.stop_at.set(Some(2));
        let changed = run(&tool, json!({"action":"change","names":["rest"]})).await.unwrap();
        assert_eq!(daw.renders.get(), 0, "{changed}");
        assert_eq!(daw.changes.get(), 3, "{changed}");
        // This time the take replacements succeed. The first automatic rewrite fails.
        daw.stop_at.set(None);
        daw.clips.set(2);
        daw.stop_after_render.set(true);
        let adjusted = run(&tool, json!({"action":"change","names":["rest"]})).await.unwrap();
        assert!(adjusted.to_string().contains("rewrite stopped"), "{adjusted}");
        assert_eq!(daw.changes.get(), 5, "{adjusted}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn nothing_renders_while_the_daw_plays_and_a_take_that_clips_is_drawn_again_where_the_daw_cant_turn_it_down() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    daw.playing.set(true);
    let made = run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 1, "seed": 6})).await.unwrap();
    assert!(made["heard"][0].as_str().unwrap().starts_with("Fake is playing"), "{made}");
    assert!(!made["takes"][0]["line"].as_str().unwrap().contains("heard:"), "{made}");
    assert_eq!(daw.renders.get(), 0, "a render would stop the playback");

    daw.playing.set(false);
    daw.gainless.set(true);
    daw.clips.set(1);
    let made = run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 1, "seed": 7})).await.unwrap();
    let line = made["takes"][0]["line"].as_str().unwrap();
    assert!(line.contains("(drawn again after the render: it clips (peak 0.0 dBFS))"), "{made}");
    assert!(line.contains(" \u{b7} heard: peak \u{2212}6.0 dBFS"), "heard again, fine now: {made}");
    assert_eq!(daw.changes.get(), 3, "the first take, the second, and its rewrite");
    assert_eq!(daw.renders.get(), 2, "the take, then the take drawn again");

    // (lines the model wrote aren't drawn again: the take says why it wasn't turned down either)
    daw.clips.set(1);
    let written =
        run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "takes": [{"lines": [{"step": 2, "level": 9}]}]})).await.unwrap();
    assert!(
        written["takes"][0]["line"]
            .as_str()
            .unwrap()
            .ends_with(" · heard: it clips (peak 0.0 dBFS) (not turned down: Fake can't turn a take down)"),
        "{written}"
    );
}

/// (#407, P31) Takes of a hot source that clip where the source doesn't are turned down to the source's peak, not drawn again
/// (re-rolls can't cure a hot source): each as drawn but its level, in one more change, heard again, its line saying so. They
/// stay Kumi's: a change takes one, and a drop of the rest takes the other, neither taken for edited since Kumi wrote it.
#[tokio::test(flavor = "current_thread")]
async fn takes_that_clip_where_a_hot_source_doesnt_are_turned_down_to_its_peak_and_stay_kumis() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    daw.source_peak.set(Some(-0.3));
    daw.clip_peaks.borrow_mut().push(1.1);
    daw.clips.set(2);
    let made = run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 2, "seed": 7})).await.unwrap();
    for (take, change) in made["takes"].as_array().unwrap().iter().zip(["c3", "c4"]) {
        let line = take["line"].as_str().unwrap();
        let said = format!(
            " · turned down 1.4 dB to the source's peak ({change}): its render clipped (peak 1.1 dBFS) · heard: peak \u{2212}0.3 dBFS"
        );
        assert!(line.contains(&said), "{line}");
        assert!(!line.contains("drawn again"), "{line}");
    }
    let quieted = daw.quieted.borrow().clone();
    assert_eq!(quieted.iter().map(|(db, _)| *db).collect::<Vec<_>>(), [1.4, 1.4]);
    for (id, (_, drawn)) in [1, 2].into_iter().zip(&quieted) {
        let lower: Vec<u8> = drawn.0.iter().map(|level| if *level > 1 { level - 1 } else { *level }).collect();
        assert_eq!(daw.takes.borrow()[&id].1 .0, lower, "V{id} as drawn, a level lower");
    }
    assert_eq!(daw.changes.get(), 4, "two takes, each turned down");
    assert_eq!(daw.renders.get(), 2, "the takes, then the takes turned down");

    let changed = run(&tool, json!({"action": "change", "names": ["V1"], "listen": false})).await.unwrap();
    assert_eq!(changed["changed"].as_array().unwrap().len(), 1, "{changed}");
    let dropped = run(&tool, json!({"action": "drop"})).await.unwrap();
    assert_eq!(dropped["dropped"], json!(["V1", "V2"]), "{dropped}");
    assert!(dropped["skipped"].as_array().unwrap().is_empty() && dropped.get("edited").is_none(), "{dropped}");

    // (lines the model wrote are turned down too: their level, not their lines)
    daw.clips.set(1);
    let written =
        run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "takes": [{"lines": [{"step": 2, "level": 9}]}]})).await.unwrap();
    assert!(written["takes"][0]["line"].as_str().unwrap().contains(" · turned down 1.4 dB to the source's peak"), "{written}");
}

/// (#407, review) A turn-down that didn't lower the take's peak by half of it isn't repeated: where the DAW's lever doesn't reach
/// the take's level (a plug-in that ignores velocity), the take stays as first turned down, not turned down again for nothing,
/// and its line says so. One that lowered it, but not enough, is turned down again.
#[tokio::test(flavor = "current_thread")]
async fn a_turn_down_that_didnt_lower_the_peak_isnt_repeated_and_one_that_did_is() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    // (V1 peaks at 0 dBFS before its turn-down and after)
    daw.clips.set(2);
    let made = run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 1, "seed": 7})).await.unwrap();
    let line = made["takes"][0]["line"].as_str().unwrap();
    let said = " · turned down 6.0 dB to the source's peak (c2): its render clipped (peak 0.0 dBFS) · heard: it clips (peak 0.0 dBFS) (turning it down didn't lower its peak)";
    assert!(line.ends_with(said), "{line}");
    assert_eq!((daw.quieted.borrow().len(), daw.changes.get(), daw.renders.get()), (1, 2, 2), "turned down once");

    // (V2 peaks at +6 dBFS, then at 0 after its turn-down: lowered by half of it, so turned down again, and heard fine)
    daw.clips.set(2);
    *daw.clip_peaks.borrow_mut() = vec![6., 0.];
    let made = run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 1, "seed": 8})).await.unwrap();
    let line = made["takes"][0]["line"].as_str().unwrap();
    let said = " · turned down 12.0 dB to the source's peak (c4): its render clipped (peak 6.0 dBFS) · turned down 6.0 dB to the source's peak (c5): its render clipped (peak 0.0 dBFS) · heard: peak \u{2212}6.0 dBFS";
    assert!(line.contains(said), "{line}");
    assert_eq!(daw.quieted.borrow().iter().map(|(db, _)| *db).collect::<Vec<_>>(), [6., 12., 6.]);
}

/// (#400 review notes) Numbers once given to takes of a name never come back, though Kumi let go of the set that gave them (it
/// holds 8): the takes may still be in the project.
#[tokio::test(flavor = "current_thread")]
async fn a_takes_number_never_comes_back_after_its_set_is_let_go() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    let first = run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 2, "seed": 6, "listen": false})).await.unwrap();
    assert_eq!(first["takes"][1]["take"], "V2", "{first}");
    for k in 0..8 {
        let name = format!("Other {k}");
        run(&tool, json!({"action": "make", "source": {"steps": BEAT, "name": name}, "count": 1, "seed": 7, "listen": false}))
            .await
            .unwrap();
    }
    let again =
        run(&tool, json!({"action": "make", "source": {"steps": BEAT, "key": "beat again"}, "count": 1, "seed": 8, "listen": false}))
            .await
            .unwrap();
    assert_eq!(again["takes"][0]["take"], "V3", "after V2, whose set Kumi let go of: {again}");
}

/// (#400 review notes) A set whose source moved (its position in its key) goes on when a make names that source where it is now,
/// and a source now at its old position starts a set of its own.
#[tokio::test(flavor = "current_thread")]
async fn a_set_goes_on_from_where_its_source_moved_to() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    let first = run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 1, "seed": 6, "listen": false})).await.unwrap();
    assert_eq!(first["takes"][0]["take"], "V1", "{first}");
    daw.moved.borrow_mut().insert("beat".into(), "beat@2".into());
    let on = run(&tool, json!({"action": "make", "source": {"steps": BEAT, "key": "beat@2"}, "count": 1, "seed": 7, "listen": false}))
        .await
        .unwrap();
    assert_eq!(on["takes"][0]["take"], "V2", "the same set goes on: {on}");
    let other = run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 1, "seed": 8, "listen": false})).await.unwrap();
    assert_eq!(other["takes"][0]["take"], "V3", "a set of its own, its numbers after the other's: {other}");
    assert_ne!(other["set"], on["set"], "{other} {on}");
}

/// (#400 review notes) Nothing renders when the DAW can't say whether it plays, and a take turned down after its render isn't
/// rendered again once the producer pressed play.
#[tokio::test(flavor = "current_thread")]
async fn nothing_renders_when_the_daw_cant_say_it_plays_or_starts_playing_between_rounds() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    daw.focus_fails.set(true);
    let made = run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 1, "seed": 6})).await.unwrap();
    assert!(made["heard"][0].as_str().unwrap().starts_with("Kumi couldn't tell whether Fake is playing"), "{made}");
    assert_eq!(daw.renders.get(), 0);

    daw.focus_fails.set(false);
    daw.clips.set(1);
    daw.plays_after.set(1);
    let made = run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 1, "seed": 7})).await.unwrap();
    assert!(made["heard"].to_string().contains("Fake plays now (or couldn't say whether it does)"), "{made}");
    assert!(made["takes"][0]["line"].as_str().unwrap().contains("turned down 6.0 dB to the source's peak"), "{made}");
    assert_eq!(daw.renders.get(), 1, "the take turned down isn't rendered while the DAW plays");
}

/// (review W9) A make on the same source goes on with the source as it is now: a take is drawn from the producer's edit.
#[tokio::test(flavor = "current_thread")]
async fn a_make_on_the_same_source_draws_from_the_source_as_it_is_now() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 1, "seed": 8, "listen": false})).await.unwrap();
    let edited: Vec<u8> = BEAT.iter().map(|level| if *level == 0 { 3 } else { 0 }).collect();
    let more = run(&tool, json!({"action": "make", "source": {"steps": edited}, "count": 1, "seed": 9, "listen": false})).await.unwrap();
    assert_eq!((&more["set"], &more["takes"][0]["take"]), (&json!(1), &json!("V2")), "the same set: {more}");
    let take = daw.takes.borrow()[&2].1.clone();
    assert!(take.distance(&Steps(edited.clone())) <= 0.5, "drawn from the edit, not the source as it was: {take:?}");
}

/// (review W11) A take that can't be read in a change is left and said; the takes rewritten before it stay Kumi's.
#[tokio::test(flavor = "current_thread")]
async fn a_take_that_cant_be_read_in_a_change_is_left_and_the_others_stay_told() {
    let home = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = kumi(&daw, home.path());
    run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 4, "seed": 10, "listen": false})).await.unwrap();
    daw.unreadable.set(Some(3));
    daw.edit_during_rewrite.set(Some(2));
    let changed = run(&tool, json!({"action": "change", "names": ["rest"], "listen": false})).await.unwrap();
    assert_eq!(changed["changed"].as_array().unwrap().len(), 2, "{changed}");
    assert_eq!(daw.takes.borrow()[&2].1 .0, vec![4; 16]);
    assert!(changed["skipped"][0].as_str().unwrap().contains("V2 was edited"), "{changed}");
    assert!(changed["skipped"][1].as_str().unwrap().contains("V3 wasn't changed: Kumi couldn't read it"), "{changed}");
    daw.unreadable.set(None);
    let dropped = run(&tool, json!({"action": "drop"})).await.unwrap();
    assert_eq!(dropped["dropped"], json!(["V1", "V3", "V4"]), "only the second one was edited: {dropped}");
}

// A plugin host's takes (CC-24)

/// A plugin host's Kumi with the fake DAW: its sets under the host's `state` (W1-e), never the Kumi home beside it.
fn hosted(daw: &Rc<Daw>, state: &std::path::Path) -> Rc<dyn KernelTool> {
    let policy = crate::core::context::HostPolicy::plugin(state.join("scratch"), state.join("quarantine"), state.into());
    Variations::for_policy(Fake(daw.clone()), &policy, state.join("kumi-home")).tool()
}

/// `ask` with `more`'s fields.
fn with(ask: &Value, more: Value) -> Value {
    let mut out = ask.clone();
    for (key, value) in more.as_object().unwrap() {
        out[key] = value.clone();
    }
    out
}

/// `ask` previewed, then dispatched with its preview's seed and takes: what the dispatch answered.
async fn approved(tool: &Rc<dyn KernelTool>, ask: Value) -> Value {
    let preview = run(tool, with(&ask, json!({"preview": true}))).await.unwrap();
    assert_eq!(preview["state"], "preview", "{preview}");
    run(tool, with(&ask, json!({"seed": preview["seed"], "expect_takes": preview["takes_digest"]}))).await.unwrap()
}

/// (CC-24e, W1-b, W1-e) A host's preview draws the takes and writes, renders, keeps and numbers nothing; its seed, with the
/// same arguments, draws the same takes at dispatch, one change a take, none rendered (a host's listening is off), and the
/// set is kept under the host's state.
#[tokio::test(flavor = "current_thread")]
async fn a_hosts_preview_writes_nothing_and_its_seed_draws_the_same_takes_at_dispatch() {
    let state = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = hosted(&daw, state.path());
    let ask = json!({"action": "make", "source": {"steps": BEAT}, "count": 3});
    let preview = run(&tool, with(&ask, json!({"preview": true}))).await.unwrap();
    assert_eq!((preview["state"].clone(), preview["fits"].clone()), (json!("preview"), json!(3)), "{preview}");
    assert_eq!(preview["source"], "steps of “Beat”");
    let digest = preview["takes_digest"].as_str().unwrap();
    assert!(digest.len() == 64 && digest.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)), "{digest}");
    assert_eq!((daw.changes.get(), daw.renders.get()), (0, 0), "nothing written or rendered");
    assert!(!state.path().join("variations").exists(), "nothing kept");
    let again = run(&tool, with(&ask, json!({"preview": true, "seed": preview["seed"]}))).await.unwrap();
    assert_eq!(
        (again["takes"].clone(), again["takes_digest"].clone()),
        (preview["takes"].clone(), preview["takes_digest"].clone()),
        "numbered as before: a preview takes no number"
    );

    let made = run(&tool, with(&ask, json!({"seed": preview["seed"], "expect_takes": digest}))).await.unwrap();
    let shown = preview["takes"].as_array().unwrap();
    let written = made["takes"].as_array().unwrap();
    assert_eq!(written.len(), 3, "{made}");
    for (written, shown) in written.iter().zip(shown) {
        assert_eq!(written["take"], shown["take"]);
        let line = written["line"].as_str().unwrap();
        assert!(line.starts_with(shown["line"].as_str().unwrap()) && line.ends_with(')'), "the line approved, with its change: {line}");
    }
    assert_eq!((daw.changes.get(), daw.renders.get()), (3, 0), "one change a take, none rendered");
    assert!(state.path().join("variations").join("fake-song_1.json").exists(), "kept under the host's state");
    assert!(!state.path().join("kumi-home").exists(), "never in the Kumi home");
    // (a host has no drop: undo takes a take back)
    assert!(run(&tool, json!({"action": "drop", "names": ["V1"]})).await.is_err());
    assert_eq!(daw.names().len(), 3);
}

/// (W1-a) A dispatch is held to its preview's takes: a source changed since, or a make on the same source in between (it
/// moves the numbering), refuses it `stale` with nothing written; one without its preview's digest is refused.
#[tokio::test(flavor = "current_thread")]
async fn a_dispatch_whose_takes_would_come_out_differently_is_stale_and_writes_nothing() {
    let state = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = hosted(&daw, state.path());
    let ask = json!({"action": "make", "source": {"steps": BEAT}, "count": 2, "seed": 11});
    let preview = run(&tool, with(&ask, json!({"preview": true}))).await.unwrap();
    let digest = preview["takes_digest"].clone();
    let mut edited = BEAT;
    edited[2] = 4;
    let changed =
        run(&tool, json!({"action": "make", "source": {"steps": edited}, "count": 2, "seed": 11, "expect_takes": digest})).await.unwrap();
    assert_eq!(
        changed,
        json!({"state": "refused", "code": "stale", "reason": "The takes would come out differently now: preview them again."})
    );
    assert_eq!(daw.changes.get(), 0);

    approved(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 1, "seed": 12})).await;
    assert_eq!(daw.changes.get(), 1);
    let late = run(&tool, with(&ask, json!({"expect_takes": digest}))).await.unwrap();
    assert_eq!((late["state"].clone(), late["code"].clone()), (json!("refused"), json!("stale")), "{late}");
    assert_eq!(daw.changes.get(), 1, "nothing more written");

    let bare = run(&tool, ask.clone()).await.unwrap();
    assert_eq!((bare["state"].clone(), bare["code"].clone()), (json!("refused"), json!("invalid")), "{bare}");
    assert_eq!(daw.changes.get(), 1);
}

/// (24-r1) A change never writes over a take the producer edited since Kumi made it: the whole change is refused, naming
/// the take, with nothing rewritten. An unedited take changes as its preview drew it.
#[tokio::test(flavor = "current_thread")]
async fn a_hosts_change_never_writes_over_a_take_the_producer_edited() {
    let state = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = hosted(&daw, state.path());
    approved(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 2, "seed": 14})).await;
    daw.takes.borrow_mut().get_mut(&1).unwrap().1 .0[15] = 9;
    let before = daw.takes.borrow().clone();
    let refusal = json!({"state": "refused", "code": "changed_since", "reason": "V1 was changed in Fake since Kumi made it; make a new take instead."});
    assert_eq!(run(&tool, json!({"action": "change", "names": ["V1", "V2"], "preview": true})).await.unwrap(), refusal);
    let dispatched = run(&tool, json!({"action": "change", "names": ["V1", "V2"], "expect_takes": "0".repeat(64)})).await.unwrap();
    assert_eq!(dispatched, refusal);
    assert_eq!((daw.takes.borrow().clone(), daw.changes.get()), (before.clone(), 2), "nothing rewritten");

    let changed = approved(&tool, json!({"action": "change", "names": ["V2"]})).await;
    assert_eq!(changed["changed"].as_array().unwrap().len(), 1, "{changed}");
    assert_eq!(daw.changes.get(), 3);
    assert_ne!(daw.takes.borrow()[&2], before[&2]);

    // The second take can change after preflight while the first write is in flight.
    let fresh = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = hosted(&daw, fresh.path());
    approved(&tool, json!({"action":"make","source":{"steps":BEAT},"count":2,"seed":14})).await;
    daw.edit_during_rewrite.set(Some(2));
    let changed = approved(&tool, json!({"action":"change","names":["V1","V2"]})).await;
    assert_eq!(daw.changes.get(), 3, "{changed}");
    assert_eq!(changed["changed"].as_array().unwrap().len(), 1);
    assert_eq!(daw.takes.borrow()[&2].1 .0, vec![4; 16]);
    assert!(changed["skipped"][0].as_str().unwrap().contains("V2"), "{changed}");
}

/// (24-r2) Takes that don't all have an empty place are refused, never trimmed, with how many fit; nothing is written.
#[tokio::test(flavor = "current_thread")]
async fn takes_that_dont_all_have_an_empty_place_are_refused_never_trimmed() {
    let state = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = hosted(&daw, state.path());
    daw.room.set(Some(2));
    let ask = json!({"action": "make", "source": {"steps": BEAT}, "count": 4, "seed": 13});
    let refusal = json!({"state": "refused", "code": "no_room", "fits": 2,
        "reason": "Only 2 of the 4 takes fit: the fake has 2 empty places. Ask for 2, or make room in Fake first."});
    assert_eq!(run(&tool, with(&ask, json!({"preview": true}))).await.unwrap(), refusal);
    assert_eq!(run(&tool, with(&ask, json!({"expect_takes": "0".repeat(64)}))).await.unwrap(), refusal);
    daw.room.set(Some(0));
    let none = run(&tool, with(&ask, json!({"preview": true}))).await.unwrap();
    assert_eq!(none["reason"], "No take fits: the fake has 0 empty places. Make room in Fake first.", "{none}");
    assert_eq!(none["fits"], 0, "{none}");
    assert_eq!(daw.changes.get(), 0, "nothing written");

    daw.room.set(Some(2));
    let fits = run(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 2, "seed": 13, "preview": true})).await.unwrap();
    assert_eq!(fits["fits"], 2, "{fits}");
}

/// (24a, 24b, 24-r2) A host's keep previews each take's name after, and places a take only into an empty place.
#[tokio::test(flavor = "current_thread")]
async fn a_hosts_keep_previews_its_renames_and_places_a_take_only_into_an_empty_place() {
    let state = tempfile::tempdir().unwrap();
    let daw = Rc::new(Daw::default());
    let tool = hosted(&daw, state.path());
    approved(&tool, json!({"action": "make", "source": {"steps": BEAT}, "count": 2, "seed": 15})).await;
    let preview = run(&tool, json!({"action": "keep", "names": ["V1"], "preview": true})).await.unwrap();
    assert_eq!(preview, json!({"state": "preview", "takes": [{"take": "V1", "name_after": "V1 \u{b7} Beat \u{b7} kept"}], "skipped": []}));
    assert_eq!(daw.changes.get(), 2, "a preview renames nothing");
    let over = run(&tool, json!({"action": "keep", "names": ["V1"], "at": {}})).await.unwrap();
    assert_eq!(over, json!({"state": "refused", "code": "no_room", "reason": "V1 can't go there: a take is there."}));
    assert_eq!(daw.names(), ["V1 \u{b7} Beat", "V2 \u{b7} Beat"], "nothing kept or placed");
    let kept = run(&tool, json!({"action": "keep", "names": ["V1"], "at": {"empty": true}})).await.unwrap();
    assert_eq!(kept["placed"], "at the end", "{kept}");
    assert_eq!(daw.names(), ["V1 \u{b7} Beat \u{b7} kept", "V2 \u{b7} Beat"]);
    // (a kept take is never rewritten here, force or not)
    assert!(run(&tool, json!({"action": "change", "names": ["V1"], "force": true, "preview": true}))
        .await
        .unwrap_err()
        .contains("V1 is kept"));
}
