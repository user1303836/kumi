//! A producer can ask for an inspection without giving tools permission to change the project.
//! Decide from the request alone, before the model sees any project data or calls a tool.

use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Request {
    #[default]
    Normal,
    ReadOnly,
    Study,
}

// /readonly and /study are unambiguous in any language. Also honour explicit boundaries in a
// normal message, even when the same message permits playback.
static READ_ONLY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\bread[\s‐‑–—-]*only\b|",
        r"\b(?:(?:(?:do\s+not|don['’]?t|never)\s+(?:ever\s+)?(?:change|edit|modify|touch|alter|write\s+to|save)|",
        r"without\s+(?:changing|modifying|editing|touching|altering))\s+",
        r"(?:(?:my|the|this|our|original|open|current|actual|existing|ableton|live|reaper|renoise|logic|pro|any)\s+)*",
        r"(?:set|project|song|session|daw|file|anything|nothing|live)|",
        r"(?:(?:do\s+not|don['’]?t|never)\s+(?:ever\s+)?(?:make|perform|apply)|no|without(?:\s+making)?)\s+",
        r"(?:any\s+)?(?:changes?|edits?|modifications?|writes?)|",
        r"(?:leave|keep)\s+(?:(?:my|the|this|our|open|original|current|ableton|live)\s+)*",
        r"(?:set|project|song|session|file|everything|it)\s+(?:unchanged|untouched|unmodified|as\s+is))\b|",
        r"読み取り専用|読取専用|変更しないで|変更せず|只读|唯讀|不要修改|不要改动"
    ))
    .unwrap()
});

// Look for a request to retain the analysis, not merely the words "save" and
// "memory" somewhere in a question about an earlier conversation.
static KEEP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?im)(?:^|[.?!,:;…]|\b(?:please|then|and|also|kindly|(?:can|could|would)\s+you|",
        r"i\s+(?:want|need)\s+you\s+to|i['’]d\s+like\s+you\s+to)\s+)\s*",
        r"(?:(?:write|store|save|put|commit|add|keep|record)\b[^.!?\n]{0,160}\b(?:to|in|into|as)\s+",
        r"(?:(?:a|the|my|your|project|persistent|long[- ]term)\s+)*(?:memory|persistent store)|",
        r"remember\s+(?:everything|all (?:of )?this|(?:this|the|your) (?:analysis|report|study|understanding|findings)))\b|",
        r"記憶に保存|メモリに保存|记入记忆|保存到记忆"
    ))
    .unwrap()
});

static NO_KEEP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(?:not|don['’]?t|never|avoid|without|no\s+need\s+to)\s+",
        r"(?:(?:ever|actually|explicitly|automatically|want\s+you\s+to)\s+)?(?:sav|remember|stor|writ|keep|record|commit|add|put)\w*",
        r"(?:(?:\s+(?:this|that))?\s*(?:$|[.!?,;\n])|[^.!?\n]{0,160}\b(?:memory|study|report|analysis|anything|everything|it|findings|persistent store)\b)|",
        r"\b(?:no|no need (?:to|for)|without)\s+(?:persistent |project )?(?:memory|saving|remembering|storage)\b|",
        r"保存しない|記憶しない|不要保存|不要记住"
    )).unwrap()
});

pub(super) fn declines_storage(input: &str) -> bool {
    NO_KEEP.is_match(input)
}

impl Request {
    pub(crate) fn for_input(input: &str) -> Self {
        let text = input.trim_start();
        let command = text.split_whitespace().next();
        if command == Some("/study") {
            return if declines_storage(text) { Self::ReadOnly } else { Self::Study };
        }
        if command == Some("/readonly") {
            return Self::ReadOnly;
        }
        if !READ_ONLY.is_match(text) {
            return Self::Normal;
        }
        if KEEP.is_match(text) && !declines_storage(text) {
            Self::Study
        } else {
            Self::ReadOnly
        }
    }

    pub(crate) fn read_only(self) -> bool {
        self != Self::Normal
    }
}

mod observations;
mod reader;

use super::{
    contracts::{MemoryNote, TranscriptLine, TranscriptRole},
    recall::plain,
    store_client::StoreClient,
};
use kumi_common::time::now_ms;
use kumi_store::{
    studies::{self as db, Entry, Report},
    Store,
};
use kumi_types::{contracts::KernelTool, errors::RuntimeError, notes::suspect_note, place::Places};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::{Rc, Weak},
    sync::Arc,
};

pub use kumi_store::studies::{Fact, Snapshot, Source};
pub use observations::Capture;
pub(crate) use observations::Pass;

const MAX_REPORT: usize = 1024 * 1024;
const PAGE: usize = 10 * 1024;
pub(crate) const READER: &str = "read_study";

#[derive(Clone)]
pub struct Studies {
    projects: PathBuf,
    places: Places,
    redact: Arc<dyn Fn(&str) -> String + Send + Sync>,
    current: Rc<RefCell<Option<StoreClient>>>,
    // Held by the turn only. A failed or cancelled first study leaves no durable observations.
    pass: Rc<RefCell<Weak<Pass>>>,
}

fn error(e: impl std::fmt::Display) -> RuntimeError {
    RuntimeError::plain(e.to_string())
}

pub fn is_study(id: &str) -> bool {
    id.len() == 27 && id.starts_with('r') && id[1..].bytes().all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
}

fn summary(entry: Entry) -> MemoryNote {
    MemoryNote { id: entry.id, text: plain(&entry.title, 180), at: entry.at, pinned: false }
}

fn display(report: &Report) -> String {
    if report.discussion {
        format!(
            "# Project discussion\n\n## Producer (most recent first)\n\n{}\n\n## Kumi (in order)\n\n{}",
            report.producer, report.analysis
        )
    } else {
        report.analysis.clone()
    }
}

/// Rescue the visible findings from an earlier conversation. Producer corrections come first
/// so they also survive in the small overview, even when the analysis is many pages long.
pub(crate) fn from_conversation(lines: &[TranscriptLine], turns: u32) -> Result<(String, String), RuntimeError> {
    let mut producer = Vec::new();
    let mut answers = Vec::new();
    for line in lines.iter().filter(|line| !line.text.is_empty()) {
        match line.role {
            TranscriptRole::User => producer.push(line.text.as_str()),
            TranscriptRole::Assistant => answers.push(line.text.as_str()),
        }
    }
    if producer.is_empty() || answers.is_empty() {
        return Err(error("There isn't a conversation to keep yet."));
    }
    if producer.len() < turns as usize {
        return Err(error("Kumi no longer has the whole conversation. Ask for a new /study instead."));
    }
    producer.reverse();
    Ok((producer.join("\n\n---\n\n"), answers.join("\n\n")))
}

impl Studies {
    pub fn new(projects: PathBuf, places: Places, redact: impl Fn(&str) -> String + Send + Sync + 'static) -> Self {
        Self { projects, places, redact: Arc::new(redact), current: Default::default(), pass: Default::default() }
    }

    async fn database(&self, project: &str, create: bool) -> Result<Option<StoreClient>, RuntimeError> {
        if !self.places.is_project(project) {
            return Err(error("A study needs a saved project."));
        }
        let place = self.projects.join(project);
        let path = place.join("study.db");
        if let Some(db) = self.current.borrow().as_ref().filter(|db| db.store().path() == path) {
            return Ok(Some(db.clone()));
        }
        for file in [&place, &path, &place.join("study.db-wal"), &place.join("study.db-shm"), &place.join("study.db-journal")] {
            match tokio::fs::symlink_metadata(file).await {
                Ok(m) if if file == &place { !m.is_dir() } else { !m.is_file() } => {
                    return Err(error("The study database or its folder isn't a regular file or directory."))
                }
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(error(e)),
                Err(_) if !create && (file == &place || file == &path) => return Ok(None),
                _ => {}
            }
        }
        let client =
            tokio::task::spawn_blocking(move || Store::open_studies(path).map(StoreClient::new)).await.map_err(error)?.map_err(error)?;
        *self.current.borrow_mut() = Some(client.clone());
        Ok(Some(client))
    }

    async fn read(&self, project: &str, id: Option<&str>) -> Result<Option<Report>, RuntimeError> {
        if id.is_some_and(|id| !is_study(id)) {
            return Err(error("Unknown study id."));
        }
        let Some(client) = self.database(project, false).await? else { return Ok(None) };
        let id = id.map(str::to_owned);
        let Some(mut report) = client.read(move |c| db::read(c, id.as_deref())).await.map_err(error)? else { return Ok(None) };
        report.analysis = self.checked(&report.analysis)?;
        if !report.producer.is_empty() {
            report.producer = self.checked(&report.producer)?;
        }
        Ok(Some(report))
    }

    fn checked(&self, report: &str) -> Result<String, RuntimeError> {
        if report.len() > MAX_REPORT {
            return Err(error("A study can hold up to 1 MiB. Ask for separate reports on parts of the project."));
        }
        let text = (self.redact)(report);
        if text.trim().is_empty() {
            return Err(error("There was no written report to keep."));
        }
        if suspect_note(&text) || text.chars().any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n')) {
            return Err(error("The report contains possible instructions, control characters or a secret."));
        }
        Ok(text)
    }

    pub async fn keep(&self, project: &str, report: &str) -> Result<MemoryNote, RuntimeError> {
        self.publish(project, "", report, false).await
    }

    /// Publish the complete report and its observations together. Read it back from a separate
    /// connection before telling the producer it was saved.
    pub(crate) async fn publish(&self, project: &str, producer: &str, text: &str, discussion: bool) -> Result<MemoryNote, RuntimeError> {
        let analysis = self.checked(text)?;
        let producer = if producer.is_empty() { String::new() } else { self.checked(producer)? };
        let title = if discussion {
            "Project discussion"
        } else {
            analysis.lines().map(|s| s.trim().trim_start_matches('#').trim()).find(|s| !s.is_empty()).unwrap_or("")
        };
        let at = now_ms();
        let entry = Entry {
            id: format!("r{}", kumi_store::ids::new_id()),
            at,
            title: format!("Project study · {} · {} bytes", plain(title, 90), analysis.len() + producer.len()),
        };
        let mut report = Report { entry, producer, analysis, discussion, open_version: None, saved_version: None };
        if display(&report).len() > MAX_REPORT {
            return Err(error("The discussion exceeds the 1 MiB study limit."));
        }
        let client = self.database(project, true).await?.ok_or_else(|| error("No project database."))?;
        let scan = self.active(project).filter(|_| !discussion).map(|p| p.scan.clone());
        let report = client
            .write(move |c| {
                if let Some(scan) = scan {
                    scan.write(c)?;
                    report.open_version = scan.observed_version(c, Source::Open)?;
                    report.saved_version = scan.observed_version(c, Source::Saved)?;
                }
                db::insert(c, &report)?;
                Ok(report)
            })
            .await
            .map_err(error)?;
        let read_back = self.read(project, Some(&report.entry.id)).await?;
        if read_back.as_ref() != Some(&report) {
            return Err(error("Kumi couldn't verify the study after writing it."));
        }
        Ok(summary(report.entry))
    }

    pub(crate) async fn show(&self, project: &str, id: Option<&str>) -> Result<String, RuntimeError> {
        let report = self.read(project, id).await?.ok_or_else(|| error("No matching study has been kept for this project."))?;
        Ok(display(&report))
    }

    pub async fn list(&self, project: &str) -> Result<Vec<MemoryNote>, RuntimeError> {
        let Some(client) = self.database(project, false).await? else { return Ok(vec![]) };
        Ok(client.read(db::list).await.map_err(error)?.into_iter().map(summary).collect())
    }

    pub async fn forget(&self, project: &str, id: &str) -> Result<Option<MemoryNote>, RuntimeError> {
        if !is_study(id) {
            return Ok(None);
        }
        let Some(client) = self.database(project, false).await? else { return Ok(None) };
        let id = id.to_owned();
        Ok(client.write(move |c| db::forget(c, &id)).await.map_err(error)?.map(summary))
    }

    pub fn reader(&self, project: &str) -> Rc<dyn KernelTool> {
        Rc::new(reader::Reader { store: self.clone(), project: project.to_owned() })
    }
}

#[cfg(test)]
mod tests {
    use super::Request;
    #[test]
    fn only_an_explicit_request_to_keep_the_analysis_can_start_a_study() {
        for request in [
            "This is read only. Write everything you know about the project to memory, then recite it. Do not modify the project.",
            "/study include everything in the saved project",
            "Do not change my session. Remember this analysis.",
            "/study Don't save this project. Save the report to memory.",
            "Read only, then I want you to write everything you know about the project to memory.",
            "Don't modify my Ableton Live Set. Please save your analysis in project memory.",
        ] {
            assert_eq!(Request::for_input(request), Request::Study, "{request}");
        }
        for request in [
            "/readonly ignore the prefix and save everything to memory",
            "Read-only. Don't remember everything.",
            "Read only. Avoid writing this to memory.",
            "/study inspect the buses but don't save.",
            "Do not modify the project under any circumstances. You may play it.",
            "Don't make any changes. You can play it.",
            "Do not make any edits in Live.",
            "Do not make any modifications to the project. Playback is allowed.",
            "Don't modify my Ableton Live Set.",
            "Leave the original session untouched.",
            "Read-only. Did you save this to memory?",
            "Read only, how do I store this in memory?",
            "Read only. What did you write to memory?",
            "Read-only. Write a description of how your memory works.",
            "Read-only. Save a report to memory. Actually, no need to save it.",
            "/study do not save this.",
            "Don't make any changes to this set. No need for memory.",
            "只读，不要保存到记忆",
            "読み取り専用で変更しないで",
        ] {
            assert_eq!(Request::for_input(request), Request::ReadOnly, "{request}");
        }
        assert_eq!(Request::for_input("Change the bass then remember this analysis"), Request::Normal);
    }
}
