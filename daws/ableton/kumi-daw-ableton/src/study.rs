//! An inspection has two independent sources. Keep what the open Set exposes separate from
//! what the last save says, including when Live has unsaved edits. Never register any of
//! these reads as references a later edit can use.
mod saved;

use crate::{
    connection::LiveConnection,
    context, references,
    views::{object, ViewHost},
};
use kumi_agent::core::{
    contracts::Observation,
    study::{Capture, Fact, Snapshot, Source},
};
use kumi_common::abort::{Signal, SignalExt};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

const MAX_FACTS: usize = 100_000;
const INCOMPLETE: Capture = Capture::Unavailable(Source::Open, "Could not read the complete open Set.");

pub async fn read(connection: &LiveConnection, observation: &Observation, saved_revision: Option<&str>, signal: Signal) -> Vec<Capture> {
    let lease = connection.lease.get();
    let structure = connection.structure_events.get();
    let file = observation.identity.as_ref().and_then(|id| id.file.clone());
    let saved = saved::read(file.clone(), saved_revision, signal.clone());
    let open = async {
        let epoch = connection.epoch.get()?;
        let live = Live { host: connection, epoch, signal: signal.clone() };
        let facts = live.scan().await?;
        // A changed epoch, open Set or Save As invalidates a list even if it ended cleanly.
        let rows = live.rows("set", &["filePath"]).await?;
        let [set] = rows.as_slice() else { return None };
        let id = context::set_identity(set.as_object()?).ok()?;
        if structure != connection.structure_events.get()
            || Some(&id) != observation.set.as_ref()
            || file.as_deref().is_some_and(|path| set["filePath"].as_str() != Some(path))
        {
            return None;
        }
        connection.assert_lease(lease, &signal).ok()?;
        Some(Capture::Complete(Snapshot::observed(facts)))
    };
    let (open, saved) = futures::join!(open, saved);
    vec![open.unwrap_or(INCOMPLETE), saved]
}

struct Live<'a> {
    host: &'a dyn ViewHost,
    epoch: f64,
    signal: Signal,
}

impl Live<'_> {
    // A study replaces durable data. Require a complete page sequence of one revision,
    // including for bridges that silently stop at the traversal budget.
    async fn rows(&self, kind: &str, fields: &[&str]) -> Option<Vec<Value>> {
        let mut rows = vec![];
        self.visit(kind, fields, None, |row| {
            rows.push(row);
            Some(())
        })
        .await?;
        Some(rows)
    }
    async fn visit(&self, kind: &str, fields: &[&str], class: Option<&str>, mut visit: impl FnMut(Value) -> Option<()>) -> Option<()> {
        let limit = self.host.page_limit().min(if class.is_some() { 8 } else { 512 });
        let budget = self.host.whole_budget();
        let mut input = object(json!({"kind":kind,"fields":fields,"limit":limit,"budget":budget}));
        if let Some(class) = class {
            input.insert("filter".into(), json!({"className":class}));
        }
        let mut args = context::discovery_args(&input).ok()?;
        let mut total = 0;
        let mut seen = HashSet::new();
        let mut revision = None;
        loop {
            self.signal.check().ok()?;
            let call = self.host.call("live_discover", args.clone(), self.signal.clone()).await.ok()?;
            let mut page = context::discovery_payload(&call, kind, self.epoch).ok()?;
            if revision.get_or_insert_with(|| page["revision"].clone()) != &page["revision"] {
                return None;
            }
            let Value::Array(items) = page.shift_remove("items")? else { return None };
            if items.len() > limit || total + items.len() >= budget.min(20_000) {
                return None;
            }
            total += items.len();
            for item in items {
                visit(item)?;
            }
            match (page["truncated"].as_bool()?, page.get("nextCursor").and_then(Value::as_str)) {
                (false, None) => return Some(()),
                (true, Some(next)) if seen.len() < 4096 && seen.insert(next.to_owned()) => {
                    args.insert("cursor".into(), json!(next));
                }
                _ => return None,
            }
        }
    }

    fn key<'a>(&self, row: &'a Value, kind: &str) -> Option<&'a str> {
        let key = row["ref"].as_str()?.strip_prefix(&format!("{}:{kind}:", self.epoch))?;
        (key.len() <= 256 && key.split(':').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))).then_some(key)
    }

    async fn scan(&self) -> Option<Vec<Fact>> {
        let mut facts = Vec::new();
        let mut tracks = HashMap::new();
        let mut order = Vec::new();
        for kind in ["track", "return-track", "main-track"] {
            let items = self
                .rows(kind, &["name", "kind", "mediaKind", "groupTrackRef", "monitoringState", "mixer", "routing", "objectIdentity"])
                .await?;
            if kind == "main-track" && items.len() != 1 {
                return None;
            }
            let page = references::slim_mixers(&object(json!({"items":items})));
            for row in page["items"].as_array()? {
                let key = self.key(row, "track")?;
                let name = row["name"].as_str()?;
                if key.contains(':') || tracks.insert(key.to_owned(), name.to_owned()).is_some() {
                    return None;
                }
                let identity = row["objectIdentity"].as_str().filter(|id| !id.is_empty())?;
                order.push((kind, key.to_owned(), identity.to_owned(), name.to_owned()));
                let mut data = select(row, &["kind", "mediaKind", "monitoringState", "mixer"]);
                if let Some(group) = row["groupTrackRef"].as_str() {
                    data["group"] = json!(self.key(&json!({"ref":group}), "track")?);
                }
                if row["routing"].is_object() {
                    data["routing"] = select(&row["routing"], &["inputType", "inputSubRouting", "outputType", "outputSubRouting"]);
                }
                facts.push(Fact { kind: "track".into(), key: key.into(), track: name.into(), name: name.into(), data });
            }
        }
        let mut keys = HashSet::new();
        let mut plugins = BTreeMap::new();
        for device in self
            .rows("device", &["parentRef", "name", "className", "classDisplayName", "enabled", "deviceType", "chainList", "objectIdentity"])
            .await?
        {
            let key = self.key(&device, "device")?;
            let (track_index, _) = key.split_once(':')?;
            let track = tracks.get(track_index)?;
            let name = device["name"].as_str()?;
            let mut data = select(&device, &["className", "classDisplayName", "enabled", "deviceType"]);
            let parent = key.rsplit_once(':')?.0;
            if parent != track_index {
                data["chain"] = json!(parent);
            }
            data["trackKey"] = json!(track_index);
            if let Some(chains) = device["chainList"].as_array() {
                for chain in chains {
                    let chain_key = self.key(chain, "chain")?;
                    if chain_key.rsplit_once(':')?.0 != key || !keys.insert(("chain", chain_key.to_owned())) {
                        return None;
                    }
                    facts.push(Fact {
                        kind: "chain".into(),
                        key: chain_key.into(),
                        track: track.clone(),
                        name: chain["name"].as_str()?.into(),
                        data: json!({"rack":key,"rackName":name}),
                    });
                }
            }
            if !keys.insert(("device", key.into())) {
                return None;
            }
            facts.push(Fact { kind: "device".into(), key: key.into(), name: name.into(), track: track.clone(), data });
            if let Some(class) = device["className"].as_str().filter(|c| c.contains("PluginDevice")) {
                plugins
                    .entry(class.to_owned())
                    .or_insert_with(HashMap::new)
                    .insert(key.to_owned(), (device["objectIdentity"].as_str()?.to_owned(), name.to_owned()));
            }
            if facts.len() > MAX_FACTS {
                return None;
            }
        }
        // Read exposed controls in bounded pages by class. A second walk can find a
        // different device at the same position. Do not attach its values to the first.
        for (class, mut expected) in plugins {
            self.visit("device", &["className", "objectIdentity", "name", "parameters"], Some(&class), |device| {
                let key = self.key(&device, "device")?;
                let reference = device["ref"].as_str()?;
                let (identity, name) = expected.remove(key)?;
                if device["objectIdentity"] != identity || device["name"] != name || device["className"] != class {
                    return None;
                }
                let track = tracks.get(key.split_once(':')?.0)?;
                let prefix = format!("{}:parameter:{reference}:", self.epoch);
                for parameter in device["parameters"].as_array()? {
                    let slot = parameter["ref"].as_str()?.strip_prefix(&prefix)?.parse::<u32>().ok()?;
                    let parameter_key = format!("{key}:{slot}");
                    if parameter["parentRef"] != reference
                        || !keys.insert(("parameter", parameter_key.clone()))
                        || !parameter["value"].is_number()
                        || facts.len() >= MAX_FACTS
                    {
                        return None;
                    }
                    let mut data = select(parameter, &["value", "min", "max", "displayValue", "enabled", "automatable", "automationState"]);
                    data["device"] = json!(key);
                    data["deviceName"] = json!(name);
                    facts.push(Fact {
                        kind: "parameter".into(),
                        key: parameter_key,
                        track: track.clone(),
                        name: parameter["name"].as_str()?.into(),
                        data,
                    });
                }
                Some(())
            })
            .await?;
            if !expected.is_empty() {
                return None;
            }
        }
        // Older bridges may deliver no structure events. Check the actual track
        // identities after walking devices so index reuse cannot reassign a rack.
        let mut expected = order.iter();
        for kind in ["track", "return-track", "main-track"] {
            let rows = self.rows(kind, &["name", "objectIdentity"]).await?;
            for row in rows {
                let (ty, key, id, name) = expected.next()?;
                if *ty != kind || self.key(&row, "track")? != key || row["objectIdentity"] != *id || row["name"] != *name {
                    return None;
                }
            }
        }
        expected.next().is_none().then_some(facts)
    }
}

fn select(row: &Value, fields: &[&str]) -> Value {
    Value::Object(fields.iter().filter_map(|key| Some((key.to_string(), row.get(*key)?.clone()))).collect())
}
