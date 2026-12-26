//! One project's study.db. Reports and the producer's words are historical. Each source
//! (the open project or the saved document) has its own replaceable, queryable observations.
//! Run writes on Store's writer so a failed scan never publishes half a project.

use crate::{params, Connection, OptionalExtension, StoreError};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) const MIGRATIONS: &[&str] = &["
CREATE TABLE reports (
    id TEXT NOT NULL UNIQUE,
    at INTEGER NOT NULL,
    title TEXT NOT NULL,
    producer TEXT NOT NULL,
    analysis TEXT NOT NULL,
    discussion INTEGER NOT NULL,
    open_version INTEGER,
    saved_version INTEGER
) STRICT;
CREATE TABLE sources (
    source TEXT PRIMARY KEY CHECK(source IN ('open','saved')),
    revision TEXT NOT NULL,
    version INTEGER NOT NULL,
    at INTEGER NOT NULL,
    items INTEGER NOT NULL
) STRICT;
CREATE TABLE facts (
    source TEXT NOT NULL REFERENCES sources(source) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    key TEXT NOT NULL,
    track TEXT NOT NULL COLLATE NOCASE,
    name TEXT NOT NULL,
    data TEXT NOT NULL CHECK(json_valid(data)),
    changed INTEGER NOT NULL,
    PRIMARY KEY (source, kind, key)
) STRICT, WITHOUT ROWID;
CREATE INDEX by_track ON facts(source, track, kind);
"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Open,
    Saved,
}
impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Saved => "saved",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Version {
    pub source: Source,
    pub revision: String,
    pub version: i64,
    pub at: i64,
    pub items: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fact {
    pub kind: String,
    /// Stable within its source and kind. Names are neither unique nor permanent.
    pub key: String,
    pub track: String,
    pub name: String,
    pub data: Value,
}

#[derive(Debug)]
pub struct Snapshot {
    pub source: Source,
    pub revision: String,
    pub facts: Vec<Fact>,
}

impl Snapshot {
    /// Content identity for live observations that have no change counter of their own.
    pub fn observed(facts: Vec<Fact>) -> Self {
        let mut revision = blake3::Hasher::new();
        for f in &facts {
            serde_json::to_writer(&mut revision, f).expect("a fact serializes");
        }
        Self { source: Source::Open, revision: revision.finalize().to_hex().to_string(), facts }
    }
}

pub fn version(c: &Connection, source: Source) -> Result<Option<Version>, StoreError> {
    Ok(c.query_row("SELECT revision,version,at,items FROM sources WHERE source=?", [source.name()], |r| {
        Ok(Version { source, revision: r.get(0)?, version: r.get(1)?, at: r.get(2)?, items: r.get(3)? })
    })
    .optional()?)
}

/// A completed scan replaces just this source. A second Kumi may have published newer data or
/// forgotten this project while we were reading it. Only advance from the version we saw.
pub fn replace(c: &Connection, snapshot: &Snapshot, previous: Option<&Version>, at: i64) -> Result<bool, StoreError> {
    let source = snapshot.source.name();
    let current = version(c, snapshot.source)?;
    if current.as_ref() != previous || current.is_some_and(|v| v.revision == snapshot.revision) {
        return Ok(false);
    }
    let next = previous.map_or(1, |v| v.version + 1);
    c.execute(
        "INSERT INTO sources (source,revision,version,at,items) VALUES (?,?,?,?,?)
         ON CONFLICT(source) DO UPDATE SET revision=excluded.revision,version=excluded.version,at=excluded.at,items=excluded.items",
        params![source, snapshot.revision, next, at, snapshot.facts.len() as i64],
    )?;
    // Stage just the keys. A duplicate means we couldn't tell two objects apart. Roll back
    // instead of silently dropping one. Unchanged payloads need no writes to the WAL.
    c.execute_batch("CREATE TEMP TABLE IF NOT EXISTS seen (kind TEXT, key TEXT, PRIMARY KEY(kind,key)) WITHOUT ROWID; DELETE FROM seen;")?;
    let mut seen = c.prepare("INSERT INTO seen VALUES(?,?)")?;
    let mut put = c.prepare(
        "INSERT INTO facts (source,kind,key,track,name,data,changed) VALUES(?,?,?,?,?,?,?)
         ON CONFLICT(source,kind,key) DO UPDATE SET track=excluded.track,name=excluded.name,data=excluded.data,changed=excluded.changed
         WHERE facts.track COLLATE BINARY <> excluded.track OR facts.name <> excluded.name OR facts.data <> excluded.data",
    )?;
    for f in &snapshot.facts {
        seen.execute([&f.kind, &f.key])?;
        put.execute(params![source, f.kind, f.key, f.track, f.name, f.data.to_string(), next])?;
    }
    c.execute(
        "DELETE FROM facts WHERE source=? AND NOT EXISTS (SELECT 1 FROM seen WHERE seen.kind=facts.kind AND seen.key=facts.key)",
        [source],
    )?;
    c.execute("DELETE FROM seen", [])?;
    Ok(true)
}

/// Summarize the facts in a saved document we can reuse without scanning it again.
pub fn kinds(c: &Connection, source: Source) -> Result<std::collections::BTreeMap<String, i64>, StoreError> {
    let mut stmt = c.prepare("SELECT kind,count(*) FROM facts WHERE source=? GROUP BY kind")?;
    let rows = stmt.query_map([source.name()], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Stream only the requested slice to the reader. It can stop at the end of a page without
/// decoding the rest of a large arrangement. A version pins the page to the same observation.
pub fn visit(
    c: &Connection,
    source: Source,
    version: i64,
    kind: Option<&str>,
    track: Option<&str>,
    mut take: impl FnMut(Fact) -> bool,
) -> Result<(), StoreError> {
    let mut query = String::from(
        "SELECT kind,key,track,name,data FROM facts WHERE source=?1 AND EXISTS(SELECT 1 FROM sources WHERE source=?1 AND version=?2)",
    );
    let source = source.name();
    let mut values: Vec<&dyn rusqlite::ToSql> = vec![&source, &version];
    if let Some(kind) = kind.as_ref() {
        query.push_str(" AND kind=?");
        values.push(kind);
    }
    if let Some(track) = track.as_ref() {
        query.push_str(" AND track=?");
        values.push(track);
    }
    query.push_str(" ORDER BY kind,key");
    let mut stmt = c.prepare(&query)?;
    let mut rows = stmt.query(values.as_slice())?;
    while let Some(r) = rows.next()? {
        let data = serde_json::from_str(&r.get::<_, String>(4)?).map_err(|e| StoreError::Io(e.to_string()))?;
        if !take(Fact { kind: r.get(0)?, key: r.get(1)?, track: r.get(2)?, name: r.get(3)?, data }) {
            break;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub at: i64,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub entry: Entry,
    pub producer: String,
    pub analysis: String,
    pub discussion: bool,
    pub open_version: Option<i64>,
    pub saved_version: Option<i64>,
}

pub fn insert(c: &Connection, report: &Report) -> Result<(), StoreError> {
    c.execute(
        "INSERT INTO reports (id,at,title,producer,analysis,discussion,open_version,saved_version) VALUES (?,?,?,?,?,?,?,?)",
        params![
            report.entry.id,
            report.entry.at,
            report.entry.title,
            report.producer,
            report.analysis,
            report.discussion,
            report.open_version,
            report.saved_version
        ],
    )?;
    Ok(())
}
fn entry(r: &rusqlite::Row<'_>) -> rusqlite::Result<Entry> {
    Ok(Entry { id: r.get(0)?, at: r.get(1)?, title: r.get(2)? })
}
pub fn list(c: &Connection) -> Result<Vec<Entry>, StoreError> {
    let mut stmt = c.prepare("SELECT id,at,title FROM reports ORDER BY rowid DESC")?;
    let rows = stmt.query_map([], entry)?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}
pub fn has_reports(c: &Connection) -> Result<bool, StoreError> {
    Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM reports)", [], |r| r.get(0))?)
}
/// Reports have fresh, immutable IDs. Pin a scan to the report it started under,
/// including when neither source has been observed yet. A rowid can be reused.
pub fn latest_id(c: &Connection) -> Result<Option<String>, StoreError> {
    Ok(c.query_row("SELECT id FROM reports ORDER BY rowid DESC LIMIT 1", [], |r| r.get(0)).optional()?)
}
pub fn read(c: &Connection, id: Option<&str>) -> Result<Option<Report>, StoreError> {
    Ok(c.query_row(
        "SELECT id,at,title,producer,analysis,discussion,open_version,saved_version FROM reports
         WHERE (?1 IS NULL OR id=?1) ORDER BY rowid DESC LIMIT 1",
        [id],
        |r| {
            Ok(Report {
                entry: entry(r)?,
                producer: r.get(3)?,
                analysis: r.get(4)?,
                discussion: r.get(5)?,
                open_version: r.get(6)?,
                saved_version: r.get(7)?,
            })
        },
    )
    .optional()?)
}
pub fn forget(c: &Connection, id: &str) -> Result<Option<Entry>, StoreError> {
    let forgotten = c.query_row("DELETE FROM reports WHERE id=? RETURNING id,at,title", [id], entry).optional()?;
    if forgotten.is_some() && !has_reports(c)? {
        c.execute("DELETE FROM sources", [])?;
    }
    Ok(forgotten)
}
