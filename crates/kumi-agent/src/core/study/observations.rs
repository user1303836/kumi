//! The first study is staged in memory until the model finishes. On later turns refresh
//! only projects that already have reports. A missing source remains explicitly historical.
use super::{db, error, Fact, Request, Snapshot, Source, Studies};
use crate::core::contracts::{Integration, Observation};
use kumi_common::{
    abort::{Signal, SignalExt},
    time::now_ms,
};
use kumi_store::{Connection, StoreError};
use kumi_types::errors::RuntimeError;
use serde_json::{json, Value};
use std::{collections::BTreeMap, rc::Rc, sync::Arc};

pub enum Capture {
    /// The whole source was observed. Never use this for a partial page or failed read.
    Complete(Snapshot),
    /// The saved document is unchanged since the given revision.
    Unchanged(Source),
    /// The old version, if any, can still be read as a historical observation.
    Unavailable(Source, &'static str),
}

impl Capture {
    fn source(&self) -> Source {
        match self {
            Self::Complete(snapshot) => snapshot.source,
            Self::Unchanged(source) | Self::Unavailable(source, _) => *source,
        }
    }

    /// A DAW that exposes only a complete track list still gets a queryable inventory.
    pub fn tracks(observation: &Observation) -> Self {
        match &observation.tracks {
            Some(names) => Self::track_names(names),
            None => Self::Unavailable(Source::Open, "No complete track list was available."),
        }
    }
    pub fn track_names(names: &[String]) -> Self {
        Self::Complete(Snapshot::observed(
            names
                .iter()
                .enumerate()
                .map(|(i, name)| Fact {
                    kind: "track".into(),
                    key: i.to_string(),
                    track: name.clone(),
                    name: name.clone(),
                    data: json!({"index":i}),
                })
                .collect(),
        ))
    }
}

pub(crate) struct Pass {
    project: String,
    pub(super) scan: Arc<Scan>,
}
pub(super) struct Scan {
    pub id: String,
    pub report: Option<String>,
    previous: Vec<db::Version>,
    saved_kinds: BTreeMap<String, i64>,
    pub captures: Vec<Capture>,
    pub at: i64,
}
impl Scan {
    pub fn before(&self, source: Source) -> Option<&db::Version> {
        self.previous.iter().find(|v| v.source == source)
    }
    pub fn capture(&self, source: Source) -> Option<&Capture> {
        self.captures.iter().find(|v| v.source() == source)
    }
    pub fn describe(&self, report: Option<&db::Report>) -> Vec<Value> {
        self.captures
            .iter()
            .map(|capture| {
                let source = capture.source();
                let previous = self.before(source);
                let version = report.and_then(|r|match source {Source::Open=>r.open_version,Source::Saved=>r.saved_version});
                let changed = |new_facts:bool|version.map(|v|new_facts || previous.is_none_or(|p|p.version!=v));
                match capture {
                    Capture::Complete(s) => {
                        let mut kinds = BTreeMap::new();
                        for f in &s.facts {
                            *kinds.entry(f.kind.as_str()).or_insert(0usize) += 1;
                        }
                        json!({"source":source,"items":s.facts.len(),"kinds":kinds,"observed":self.at,
                        "changedSinceStudy":changed(previous.is_none_or(|v|v.revision!=s.revision))})
                    }
                    Capture::Unchanged(_) => json!({"source":source,"changedSinceStudy":changed(false),"observed":self.at,"kinds":self.saved_kinds,"items":previous.map(|v|v.items)}),
                    Capture::Unavailable(_, why) => json!({"source":source,"unavailable":why,"historicalOnly":true}),
                }
            })
            .collect()
    }
    pub fn write(&self, c: &Connection) -> Result<(), StoreError> {
        // Check in the writer's transaction. Forgetting the last report clears both
        // source versions. A new discussion can leave both absent again.
        if db::latest_id(c)? != self.report {
            return Err(StoreError::Sqlite("The study changed during this scan. Ask again to refresh the observations.".into()));
        }
        for capture in &self.captures {
            if let Capture::Complete(snapshot) = capture {
                db::replace(c, snapshot, self.before(snapshot.source), self.at)?;
            }
        }
        Ok(())
    }
    pub fn observed_version(&self, c: &Connection, source: Source) -> Result<Option<i64>, StoreError> {
        let revision = match self.capture(source) {
            Some(Capture::Complete(snapshot)) => Some(&snapshot.revision),
            Some(Capture::Unchanged(_)) => self.before(source).map(|v| &v.revision),
            _ => None,
        };
        Ok(db::version(c, source)?.filter(|v| Some(&v.revision) == revision).map(|v| v.version))
    }
}

impl Studies {
    pub(super) fn active(&self, project: &str) -> Option<Rc<Pass>> {
        self.pass.borrow().upgrade().filter(|p| p.project == project)
    }
    pub(crate) async fn prepare(
        &self,
        project: &str,
        integration: &dyn Integration,
        observation: &Observation,
        request: Request,
        signal: Signal,
    ) -> Result<Option<Rc<Pass>>, RuntimeError> {
        let client = self.database(project, false).await?;
        let (report, previous, saved_kinds) = if let Some(client) = &client {
            client
                .read(|c| {
                    let tx = c.unchecked_transaction()?;
                    let Some(report) = db::latest_id(&tx)? else { return Ok(Default::default()) };
                    let versions =
                        [db::version(&tx, Source::Open)?, db::version(&tx, Source::Saved)?].into_iter().flatten().collect::<Vec<_>>();
                    let kinds = db::kinds(&tx, Source::Saved)?;
                    tx.commit()?;
                    Ok((Some(report), versions, kinds))
                })
                .await
                .map_err(error)?
        } else {
            Default::default()
        };
        if report.is_none() && request == Request::Normal {
            return Ok(None);
        }
        let saved = previous.iter().find(|v| v.source == Source::Saved).map(|v| v.revision.as_str());
        let at = now_ms();
        let mut captures = integration.study_facts(observation, saved, signal.clone()).await;
        signal.check()?;
        // A large project can have tens of thousands of rows. Keep redaction and
        // sorting off the terminal thread and stop promptly when the user cancels.
        let redact = self.redact.clone();
        let cancelled = signal.clone();
        let scan = tokio::task::spawn_blocking(move || {
            for capture in &mut captures {
                if let Capture::Complete(snapshot) = capture {
                    for fact in &mut snapshot.facts {
                        cancelled.check()?;
                        fact.name = safe(&fact.name, &*redact);
                        fact.track = safe(&fact.track, &*redact);
                        clean(&mut fact.data, &*redact);
                    }
                    snapshot.facts.sort_unstable_by(|a, b| (&a.kind, &a.key).cmp(&(&b.kind, &b.key)));
                }
            }
            Ok::<_, RuntimeError>(Arc::new(Scan { id: kumi_store::ids::new_id(), report, previous, saved_kinds, captures, at }))
        })
        .await
        .map_err(error)??;
        signal.check()?;
        if request == Request::Normal {
            if let Some(client) = client {
                let scan = scan.clone();
                client.write(move |c| scan.write(c)).await.map_err(error)?;
            }
        }
        let pass = Rc::new(Pass { project: project.into(), scan });
        *self.pass.borrow_mut() = Rc::downgrade(&pass);
        Ok(Some(pass))
    }
}
fn safe(text: &str, redact: &dyn Fn(&str) -> String) -> String {
    let text = redact(text);
    if kumi_types::notes::suspect_note(&text) {
        "[redacted]".into()
    } else {
        super::plain(&text, 512)
    }
}
fn clean(value: &mut Value, redact: &dyn Fn(&str) -> String) {
    match value {
        Value::String(s) => *s = safe(s, redact),
        Value::Object(map) => map.values_mut().for_each(|v| clean(v, redact)),
        Value::Array(items) => items.iter_mut().for_each(|v| clean(v, redact)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kumi_types::{contracts::ToolResult, place::Places};

    const PROJECT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn stage(store: &Studies, report: &str, names: &[String]) -> Rc<Pass> {
        let scan = Scan {
            id: kumi_store::ids::new_id(),
            report: Some(report.into()),
            previous: vec![],
            saved_kinds: BTreeMap::new(),
            captures: vec![Capture::track_names(names)],
            at: 42,
        };
        let pass = Rc::new(Pass { project: PROJECT.into(), scan: Arc::new(scan) });
        *store.pass.borrow_mut() = Rc::downgrade(&pass);
        pass
    }

    async fn page(store: &Studies, args: Value) -> ToolResult {
        store.reader(PROJECT).execute(args.as_object().unwrap().clone(), Signal::new()).await.unwrap()
    }

    #[tokio::test]
    async fn replacing_the_last_discussion_invalidates_a_scan_even_with_no_source_versions() {
        let home = tempfile::tempdir().unwrap();
        let open = || Studies::new(home.path().into(), Places::LIVE, str::to_owned);
        let a = open();
        let b = open();
        let first = a.keep(PROJECT, "First report").await.unwrap();
        let pass = stage(&a, &first.id, &["Old guide".into()]);
        let client = a.database(PROJECT, false).await.unwrap().unwrap();
        assert!(page(&a, json!({"source":"open"})).await.text.contains("Old guide"));

        b.forget(PROJECT, &first.id).await.unwrap().unwrap();
        let replacement = b.publish(PROJECT, "", "New discussion", true, None).await.unwrap();
        assert!(page(&b, json!({"offset":2})).await.is_error);
        assert!(!page(&b, json!({"id":replacement.id, "offset":2})).await.is_error);
        let scan = pass.scan.clone();
        assert!(client.write(move |c| scan.write(c)).await.is_err());
        assert!(client.read(|c| db::version(c, Source::Open)).await.unwrap().is_none());
        assert!(page(&a, json!({"source":"open"})).await.is_error);
        assert!(a.keep(PROJECT, "Late report from the old scan").await.is_err());
        assert_eq!(b.list(PROJECT).await.unwrap(), [replacement]);
    }

    #[tokio::test]
    async fn a_source_cursor_is_bound_to_one_pass_position_and_filter() {
        let home = tempfile::tempdir().unwrap();
        let store = Studies::new(home.path().into(), Places::LIVE, str::to_owned);
        let report = store.keep(PROJECT, "An arrangement").await.unwrap();
        let mut tracks: Vec<_> = (0..41).map(|i| format!("Track {i}")).collect();
        let first = stage(&store, &report.id, &tracks);
        let args = json!({"source":"open","kind":"track"});
        let start: Value = serde_json::from_str(&page(&store, args.clone()).await.text).unwrap();
        assert_eq!(start["nextOffset"], 40);
        let mut next = json!({"source":"open","kind":"track","offset":40,"cursor":start["cursor"]});
        assert!(page(&store, next.clone()).await.text.contains("Track 40"));
        assert!(page(&store, json!({"source":"open","offset":40})).await.is_error);
        assert!(page(&store, json!({"source":"open","id":report.id})).await.is_error);
        next["track"] = json!("Track 40");
        assert!(page(&store, next.clone()).await.is_error);
        next.as_object_mut().unwrap().remove("track");
        next["offset"] = json!(39);
        assert!(page(&store, next.clone()).await.is_error);
        next["offset"] = json!(40);
        drop(first);
        tracks.swap(0, 40);
        let second = stage(&store, &report.id, &tracks);
        assert!(page(&store, next).await.is_error);

        let client = store.database(PROJECT, false).await.unwrap().unwrap();
        let scan = second.scan.clone();
        client.write(move |c| scan.write(c)).await.unwrap();
        drop(second);
        let stored: Value = serde_json::from_str(&page(&store, args).await.text).unwrap();
        let next = json!({"source":"open","kind":"track","offset":40,"cursor":stored["cursor"]});
        assert!(!page(&store, next.clone()).await.is_error);
        store.forget(PROJECT, &report.id).await.unwrap();
        let other = store.keep(PROJECT, "A different report").await.unwrap();
        let replacement = stage(&store, &other.id, &tracks);
        let scan = replacement.scan.clone();
        client.write(move |c| scan.write(c)).await.unwrap();
        drop(replacement);
        // Both stored captures have version 1, identical content and the very same timestamp.
        assert!(page(&store, next).await.is_error);
    }
}
