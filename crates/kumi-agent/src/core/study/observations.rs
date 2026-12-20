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
use std::{rc::Rc, sync::Arc};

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
            Some(names) => Self::Complete(Snapshot::observed(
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
            )),
            None => Self::Unavailable(Source::Open, "No complete track list was available."),
        }
    }
}

pub(crate) struct Pass {
    project: String,
    pub(super) scan: Arc<Scan>,
}
pub(super) struct Scan {
    pub previous: Vec<db::Version>,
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
    pub fn describe(&self) -> Vec<Value> {
        self.captures
            .iter()
            .map(|capture| {
                let source = capture.source();
                let previous = self.before(source);
                match capture {
                    Capture::Complete(s) => {
                        let mut kinds = std::collections::BTreeMap::new();
                        for f in &s.facts {
                            *kinds.entry(f.kind.as_str()).or_insert(0usize) += 1;
                        }
                        json!({"source":source,"items":s.facts.len(),"kinds":kinds,"observed":self.at,
                        "changed":previous.is_some_and(|v|v.revision!=s.revision)})
                    }
                    Capture::Unchanged(_) => json!({"source":source,"unchanged":true,"items":previous.map(|v|v.items)}),
                    Capture::Unavailable(_, why) => json!({"source":source,"unavailable":why,"historicalOnly":true}),
                }
            })
            .collect()
    }
    pub fn write(&self, c: &Connection) -> Result<(), StoreError> {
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
        let previous = if let Some(client) = &client {
            client
                .read(|c| {
                    if !db::has_reports(c)? {
                        return Ok(None);
                    }
                    Ok(Some([db::version(c, Source::Open)?, db::version(c, Source::Saved)?].into_iter().flatten().collect::<Vec<_>>()))
                })
                .await
                .map_err(error)?
        } else {
            None
        };
        if previous.is_none() && request == Request::Normal {
            return Ok(None);
        }
        let previous = previous.unwrap_or_default();
        let saved = previous.iter().find(|v| v.source == Source::Saved).map(|v| v.revision.as_str());
        let at = now_ms();
        let mut captures = integration.study_facts(observation, saved, signal.clone()).await;
        signal.check()?;
        for capture in &mut captures {
            if let Capture::Complete(snapshot) = capture {
                for fact in &mut snapshot.facts {
                    fact.name = self.safe(&fact.name);
                    fact.track = self.safe(&fact.track);
                    self.clean(&mut fact.data);
                }
                snapshot.facts.sort_unstable_by(|a, b| (&a.kind, &a.key).cmp(&(&b.kind, &b.key)));
            }
        }
        let scan = Arc::new(Scan { previous, captures, at });
        if request == Request::Normal {
            if let Some(client) = client {
                let scan = scan.clone();
                client
                    .write(move |c| {
                        if db::has_reports(c)? {
                            scan.write(c)?;
                        }
                        Ok(())
                    })
                    .await
                    .map_err(error)?;
            }
        }
        let pass = Rc::new(Pass { project: project.into(), scan });
        *self.pass.borrow_mut() = Rc::downgrade(&pass);
        Ok(Some(pass))
    }
    fn safe(&self, text: &str) -> String {
        let text = (self.redact)(text);
        if kumi_types::notes::suspect_note(&text) {
            "[redacted]".into()
        } else {
            super::plain(&text, 512)
        }
    }
    fn clean(&self, value: &mut Value) {
        match value {
            Value::String(s) => *s = self.safe(s),
            Value::Object(map) => map.values_mut().for_each(|v| self.clean(v)),
            Value::Array(items) => items.iter_mut().for_each(|v| self.clean(v)),
            _ => {}
        }
    }
}
