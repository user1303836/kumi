//! Producer-authored defaults and project decisions. Only the current version is searchable.
//! A choice documents an example. Several choices can address one topic without becoming a rule.
//! Use Store's writer for mutations. Reads of the active set each take one SQLite snapshot.

use crate::{ids::new_id, in_savepoint, params, Connection, OptionalExtension, StoreError};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const FILE: &str = "decisions.db";

pub(crate) const MIGRATIONS: &[&str] = &["
CREATE TABLE decisions (
    id TEXT PRIMARY KEY,
    project TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version > 0),
    at INTEGER NOT NULL,
    stopped INTEGER NOT NULL CHECK (stopped IN (0,1)),
    topic TEXT NOT NULL,
    draft TEXT NOT NULL CHECK (json_valid(draft)),
    kind TEXT GENERATED ALWAYS AS (json_extract(draft,'$.kind')) VIRTUAL NOT NULL,
    CHECK ((kind='default') = (project=''))
) STRICT;
CREATE INDEX by_project ON decisions(project, at DESC);
CREATE UNIQUE INDEX active_rule ON decisions(project,topic) WHERE stopped=0 AND kind<>'choice';

CREATE TABLE decision_history (
    id TEXT NOT NULL REFERENCES decisions(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    at INTEGER NOT NULL,
    stopped INTEGER NOT NULL,
    draft TEXT NOT NULL,
    PRIMARY KEY (id,version)
) STRICT, WITHOUT ROWID;
"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Default,
    #[default]
    Decision,
    Correction,
    Exception,
    Choice,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Decision => "decision",
            Self::Correction => "correction",
            Self::Exception => "exception",
            Self::Choice => "choice",
        }
    }
}

/// Keep the actual words intact. Topic matching has a separate, normalized key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub kind: Kind,
    pub topic: String,
    pub text: String,
    pub context: String,
    pub before: String,
    pub alternatives: Vec<String>,
    pub kept: String,
    pub why: String,
    pub protected: String,
    /// An optional project report ID. Its text is never imported here.
    pub study: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    pub id: String,
    /// Strictly increasing even when undo restores earlier words.
    pub version: i64,
    /// None only for a deliberately authored producer default.
    pub project: Option<String>,
    pub at: i64,
    pub stopped: bool,
    pub draft: Draft,
}

fn invalid(message: &str) -> StoreError {
    StoreError::Sqlite(message.into())
}

fn stale() -> StoreError {
    invalid("This decision changed or is unavailable here. Refresh the list before trying again.")
}

fn scope(project: Option<&str>) -> Result<&str, StoreError> {
    match project {
        None => Ok(""),
        Some(id) if id.trim().is_empty() || id.contains('\0') => Err(invalid("A project decision needs a project ID.")),
        Some(id) => Ok(id),
    }
}

fn normalized(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase().replace('♯', "#").replace('♭', "b")
}

impl Draft {
    fn fields(&self) -> impl Iterator<Item = &str> {
        [&self.text, &self.context, &self.before, &self.kept, &self.why, &self.protected]
            .into_iter()
            .chain(&self.alternatives)
            .map(String::as_str)
    }

    fn topic_key(&self, project: Option<&str>) -> Result<String, StoreError> {
        if project.is_none() != (self.kind == Kind::Default) || (project.is_none() && !self.study.is_empty()) {
            return Err(invalid("Only a producer default without a project study can be global."));
        }
        let key = normalized(&self.topic);
        let choice = self.kind == Kind::Choice && !self.kept.trim().is_empty();
        if key.is_empty() || (!choice && self.text.trim().is_empty()) {
            return Err(invalid("Give the decision a topic and describe what to keep."));
        }
        if self.topic.contains('\0') || self.study.contains('\0') || self.fields().any(|s| s.contains('\0')) {
            return Err(invalid("A decision cannot contain a null character."));
        }
        Ok(key)
    }
}

fn encode(draft: &Draft) -> Result<String, StoreError> {
    serde_json::to_string(draft).map_err(|e| StoreError::Sqlite(e.to_string()))
}

fn decode(row: &rusqlite::Row<'_>, column: usize) -> rusqlite::Result<Draft> {
    serde_json::from_str(&row.get::<_, String>(column)?)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(column, rusqlite::types::Type::Text, Box::new(e)))
}

fn decision(row: &rusqlite::Row<'_>) -> rusqlite::Result<Decision> {
    let project: String = row.get(1)?;
    Ok(Decision {
        id: row.get(0)?,
        project: (!project.is_empty()).then_some(project),
        version: row.get(2)?,
        at: row.get(3)?,
        stopped: row.get(4)?,
        draft: decode(row, 5)?,
    })
}

/// Inspect an exact scope, including stopped decisions. A missing project never grants access to a project row.
pub fn read(c: &Connection, project: Option<&str>, id: &str) -> Result<Option<Decision>, StoreError> {
    Ok(c.query_row(
        "SELECT id,project,version,at,stopped,draft FROM decisions WHERE project=?1 AND id=?2",
        params![scope(project)?, id],
        decision,
    )
    .optional()?)
}

/// Management view, including stopped and shadowed rows, for the producer and just this project.
pub fn list(c: &Connection, project: Option<&str>) -> Result<Vec<Decision>, StoreError> {
    let mut stmt = c.prepare(
        "SELECT id,project,version,at,stopped,draft FROM decisions
        WHERE project IN ('',?1) ORDER BY project<>'' DESC, at DESC, id DESC",
    )?;
    let rows = stmt.query_map([scope(project)?], decision)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Apply overrides and permissions in the same snapshot, before matching, ranking or
/// limiting. An absent project and an excluded default each bind NULL, which matches
/// no project. Only deliberate lookup can surface a choice overridden by a correction.
fn ranked(
    c: &Connection,
    project: Option<&str>,
    include_defaults: bool,
    automatic: bool,
    limit: usize,
    rank: impl Fn(&Decision, &str) -> Option<(u8, bool, usize, usize)>,
) -> Result<Vec<Decision>, StoreError> {
    scope(project)?;
    let limit = limit.min(32);
    if limit == 0 || (project.is_none() && !include_defaults) {
        return Ok(Vec::new());
    }
    let mut stmt = c.prepare(
        "SELECT d.id,d.project,d.version,d.at,d.stopped,d.draft,d.topic FROM decisions d
         LEFT JOIN decisions p ON p.project=?1 AND p.topic=d.topic AND p.stopped=0 AND p.kind<>'choice'
         WHERE d.project IN (?1,?2) AND d.stopped=0
           AND (d.project<>'' OR p.id IS NULL)
           AND (NOT ?3 OR d.kind<>'choice' OR p.id IS NULL OR p.kind NOT IN ('correction','exception'))
         ORDER BY d.at DESC, d.id DESC",
    )?;
    let mut hits = Vec::with_capacity(limit);
    let mut rows = stmt.query(params![project, include_defaults.then_some(""), automatic])?;
    while let Some(row) = rows.next()? {
        let item = decision(row)?;
        let topic: String = row.get(6)?;
        let Some(score) = rank(&item, &topic) else { continue };
        // Keep the best whole records, newest first within a tie.
        let position = hits.partition_point(|(previous, _)| *previous >= score);
        if position < limit {
            hits.insert(position, (score, item));
            hits.truncate(limit);
        }
    }
    Ok(hits.into_iter().map(|(_, item)| item).collect())
}

/// Explicit lookup requires every term. An empty query lists the eligible records.
pub fn search(c: &Connection, project: Option<&str>, query: &str, limit: usize) -> Result<Vec<Decision>, StoreError> {
    let query = normalized(query);
    ranked(c, project, true, false, limit, |item, topic| {
        let relevance = if query.is_empty() {
            0
        } else if topic == query {
            3
        } else if topic.contains(&query) {
            2
        } else {
            let fields = item.draft.fields().map(normalized).collect::<Vec<_>>();
            if !query.split_whitespace().all(|term| topic.contains(term) || fields.iter().any(|s| s.contains(term))) {
                return None;
            }
            1
        };
        Some((u8::from(item.project.is_some()), item.draft.kind != Kind::Choice, relevance, 0))
    })
}

fn cjk(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff)
}

/// Match words rather than fragments ("hat" and "that"), and adjacent characters
/// for scripts commonly written without spaces. Keep accidentals and signed octaves.
fn terms(text: &str) -> impl Iterator<Item = &str> {
    let words = text
        .split(|c: char| cjk(c) || !(c.is_alphanumeric() || matches!(c, '#' | '-')))
        .filter(|word| word.len() > 1 && word.chars().any(char::is_alphabetic));
    let pairs = text
        .char_indices()
        .zip(text.char_indices().skip(1))
        .filter_map(move |((i, a), (j, b))| (cjk(a) && cjk(b)).then(|| &text[i..j + b.len_utf8()]));
    words.chain(pairs)
}

const FILLER: &str = "about after again all also and any are as at back be been before but by can could did do does doing done \
    earlier for from get got had has have help here how in into is it its just keep kumi last like made make me more my of on one \
    or our out please project set should show so some song tell than that the their them then there these they this those time to \
    track try up us use used want was we were what when where which will with would you your \
    して てく くだ ださ さい です ます した する もう これ それ この その いて よう くれ お願 願い しま どう 教え えて \
    这个 那个 帮我 请问 我想 我们 可以 一下 怎么 什么 之前 现在 的是 我的 你的";

// The request can be long. Keep a bounded vocabulary and count a repeated word once.
fn request_terms(text: &str) -> HashSet<&str> {
    let mut words = HashSet::new();
    for word in terms(text) {
        if !FILLER.split_ascii_whitespace().any(|s| s == word) {
            words.insert(word);
            if words.len() == 32 {
                break;
            }
        }
    }
    words
}

/// Automatic context keeps standing instructions even without a word match. A choice
/// needs a relevant cue. Corrections and exceptions matching the request go first.
pub fn for_request(
    c: &Connection,
    project: Option<&str>,
    request: &str,
    include_defaults: bool,
    limit: usize,
) -> Result<Vec<Decision>, StoreError> {
    let request = normalized(request);
    let words = request_terms(&request);
    let overlap = |text: &str| terms(text).filter(|term| words.contains(*term)).collect::<HashSet<_>>().len();
    ranked(c, project, include_defaults, true, limit, |item, topic| {
        let title = overlap(topic);
        let content = item.draft.fields().map(|s| overlap(&normalized(s))).max().unwrap_or(0);
        let priority = match (item.draft.kind, title + content > 0) {
            (Kind::Choice, false) => return None,
            (Kind::Choice, true) => 2,
            (_, false) => 1,
            (Kind::Correction | Kind::Exception, true) => 4,
            (_, true) => 3,
        };
        Some((priority, item.project.is_some(), title, content))
    })
}

fn changed(result: rusqlite::Result<usize>) -> Result<(), StoreError> {
    match result {
        Ok(1) => Ok(()),
        Ok(_) => Err(stale()),
        Err(e) if e.sqlite_error().is_some_and(|err| err.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE) => {
            Err(invalid("This scope already has an active rule for that topic. Edit the existing rule or choose another topic."))
        }
        Err(e) => Err(e.into()),
    }
}

pub fn create(c: &Connection, project: Option<&str>, draft: &Draft, at: i64) -> Result<Decision, StoreError> {
    let key = draft.topic_key(project)?;
    let id = new_id();
    changed(c.execute(
        "INSERT INTO decisions(id,project,version,at,stopped,topic,draft) VALUES (?1,?2,1,?3,0,?4,?5)",
        params![id, scope(project)?, at, key, encode(draft)?],
    ))?;
    Ok(Decision { id, project: project.map(str::to_owned), version: 1, at, stopped: false, draft: draft.clone() })
}

enum Change<'a> {
    Edit(&'a Draft),
    Stop,
    Undo,
}

fn change(c: &Connection, project: Option<&str>, id: &str, version: i64, at: i64, change: Change<'_>) -> Result<Decision, StoreError> {
    // Undo must keep its prior version when the restored topic now has a different winner.
    in_savepoint(c, |c| {
        let mut item = read(c, project, id)?.filter(|item| item.version == version).ok_or_else(stale)?;
        match change {
            Change::Undo => {
                let previous = c
                    .query_row(
                        "DELETE FROM decision_history WHERE id=?1 AND version=(SELECT MAX(version) FROM decision_history WHERE id=?1)
                     RETURNING draft,stopped",
                        [id],
                        |row| Ok((decode(row, 0)?, row.get(1)?)),
                    )
                    .optional()?
                    .ok_or_else(|| invalid("There is no earlier edit or stop to undo."))?;
                (item.draft, item.stopped) = previous;
            }
            Change::Edit(_) | Change::Stop => {
                c.execute(
                    "INSERT INTO decision_history(id,version,at,stopped,draft)
                     SELECT id,version,at,stopped,draft FROM decisions WHERE id=?1",
                    [id],
                )?;
                match change {
                    Change::Edit(draft) => item.draft = draft.clone(),
                    Change::Stop if !item.stopped => item.stopped = true,
                    _ => return Err(invalid("This decision is already stopped.")),
                }
            }
        }
        let key = item.draft.topic_key(project)?;
        changed(c.execute(
            "UPDATE decisions SET version=version+1,at=?1,stopped=?2,topic=?3,draft=?4
             WHERE id=?5 AND project=?6 AND version=?7",
            params![at, item.stopped, key, encode(&item.draft)?, id, scope(project)?, version],
        ))?;
        item.version += 1;
        item.at = at;
        Ok(item)
    })
}

/// A correction supersedes the old words and keeps the same identity. Editing a stopped rule leaves it stopped.
pub fn edit(c: &Connection, project: Option<&str>, id: &str, version: i64, draft: &Draft, at: i64) -> Result<Decision, StoreError> {
    change(c, project, id, version, at, Change::Edit(draft))
}

pub fn stop(c: &Connection, project: Option<&str>, id: &str, version: i64, at: i64) -> Result<Decision, StoreError> {
    change(c, project, id, version, at, Change::Stop)
}

/// Restore the prior state as a new version. Undo never restores a removed decision.
pub fn undo(c: &Connection, project: Option<&str>, id: &str, version: i64, at: i64) -> Result<Decision, StoreError> {
    change(c, project, id, version, at, Change::Undo)
}

/// Delete the decision and its entire undo history by cascade. Separate reports and conversations are unaffected.
pub fn remove(c: &Connection, project: Option<&str>, id: &str, version: i64) -> Result<(), StoreError> {
    changed(c.execute("DELETE FROM decisions WHERE project=?1 AND id=?2 AND version=?3", params![scope(project)?, id, version]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    fn draft(kind: Kind, topic: &str, text: &str) -> Draft {
        Draft { kind, topic: topic.into(), text: text.into(), ..Draft::default() }
    }

    #[test]
    fn overrides_apply_before_search_and_are_limited_to_the_current_project() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_decisions(dir.path().join(FILE)).unwrap();
        store
            .write_wait(|c| {
                let global = create(c, None, &draft(Kind::Default, "Snare timing", "ticks"), 90)?;
                let a = Some("A");
                let local = create(c, a, &draft(Kind::Exception, "  SNARE  timing ", "milliseconds"), 10)?;
                assert!(create(c, a, &draft(Kind::Correction, "snare timing", "samples"), 11).is_err());
                assert!(create(c, None, &local.draft, 11).is_err());
                assert!(create(c, Some(""), &global.draft, 11).is_err());
                assert!(read(c, Some("B"), &local.id)?.is_none());
                assert!(remove(c, Some("B"), &local.id, local.version).is_err());
                assert!(search(c, a, "ticks", 10)?.is_empty());
                assert_eq!(search(c, a, "", 1)?, [local.clone()]);
                assert_eq!(search(c, Some("B"), "snare timing", 1)?, [global.clone()]);
                assert_eq!(list(c, a)?, [local.clone(), global.clone()]);
                let stopped = stop(c, a, &local.id, 1, 12)?;
                assert_eq!(search(c, a, "ticks", 10)?, [global]);
                assert!(for_request(c, a, "snare timing", false, 10)?.is_empty());
                assert_eq!(read(c, a, &local.id)?, Some(stopped));
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn undo_preserves_identity_and_does_not_overwrite_another_rule() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_decisions(dir.path().join(FILE)).unwrap();
        store
            .write_wait(|c| {
                let a = Some("A");
                let original = draft(Kind::Decision, "Low C♯3", "pickup");
                let first = create(c, a, &original, 4)?;
                let correction = draft(Kind::Correction, "low C#3", "switch");
                let edited = edit(c, a, &first.id, 1, &correction, 4)?;
                assert!(search(c, a, "pickup", 5)?.is_empty());
                assert!(edit(c, a, &first.id, 1, &original, 4).is_err());
                let stopped = stop(c, a, &first.id, 2, 4)?;
                let other = create(c, a, &original, 4)?;
                assert!(undo(c, a, &first.id, 3, 4).is_err());
                assert_eq!(read(c, a, &first.id)?, Some(stopped));
                remove(c, a, &other.id, 1)?;
                let resumed = undo(c, a, &first.id, 3, 4)?;
                assert_eq!(resumed, Decision { version: 4, ..edited });
                let restored = undo(c, a, &first.id, 4, 4)?;
                assert!(remove(c, a, &first.id, 1).is_err());
                assert_eq!(restored, Decision { version: 5, ..first });
                assert!(undo(c, a, &restored.id, 5, 4).is_err());
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn automatic_choices_need_a_cue_and_a_local_correction_can_exclude_them() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_decisions(dir.path().join(FILE)).unwrap();
        store
            .write_wait(|c| {
                let a = Some("A");
                let global = create(c, None, &draft(Kind::Default, "count", "give three options"), 80)?;
                let choice = Draft {
                    before: "sustained".into(),
                    alternatives: vec!["short".into(), "long".into()],
                    why: "前ノリ".into(),
                    protected: "D♭4".into(),
                    kept: "short".into(),
                    context: "bridge".into(),
                    study: "report9".into(),
                    ..draft(Kind::Choice, "スネア", "keep the hat before this")
                };
                let example = create(c, a, &choice, 10)?;
                create(c, Some("B"), &choice, 95)?;
                assert!(for_request(c, a, "Please keep that before this", false, 2)?.is_empty());
                assert_eq!(for_request(c, a, "Can we play Db4?", true, 1)?, [example.clone()]);
                assert_eq!(for_request(c, a, "スネアを強く", false, 4)?, [example.clone()]);
                assert_eq!(search(c, a, "bridge Db4 前ノリ", 4)?, [example.clone()]);
                assert!(search(c, a, "report9", 4)?.is_empty());
                let direction = create(c, a, &draft(Kind::Correction, "スネア", "leave this to me"), 30)?;
                assert_eq!(for_request(c, a, "スネアを強く", true, 4)?, [direction, global]);
                assert_eq!(search(c, a, "Db4", 4)?, [example]);
                assert!(for_request(c, None, "count", false, 3)?.is_empty());
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn a_stale_window_cannot_restore_a_removed_decision_or_its_earlier_words() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let first = Store::open_decisions(&path).unwrap();
        let second = Store::open_decisions(&path).unwrap();
        let saved = first.write_wait(|c| create(c, None, &draft(Kind::Default, "Replies", &"前".repeat(900)), 11)).unwrap();
        let prior = saved.clone();
        let edited = second.write_wait(move |c| edit(c, None, &prior.id, 1, &draft(Kind::Default, "Replies", "short"), 11)).unwrap();
        first
            .write_wait(move |c| {
                assert!(stop(c, None, &saved.id, saved.version, 11).is_err());
                remove(c, None, &edited.id, edited.version)?;
                assert!(undo(c, None, &saved.id, 2, 11).is_err());
                Ok(())
            })
            .unwrap();
        drop(first);
        drop(second);
        Store::open_decisions(&path)
            .unwrap()
            .read(|c| {
                assert!(list(c, None)?.is_empty());
                assert_eq!(c.query_row("SELECT count(*) FROM decision_history", [], |r| r.get::<_, i64>(0))?, 0);
                Ok(())
            })
            .unwrap();
        Connection::open(&path).unwrap().pragma_update(None, "user_version", 777).unwrap();
        assert!(matches!(Store::open_decisions(&path), Err(StoreError::Newer { found: 777, .. })));
    }
}
