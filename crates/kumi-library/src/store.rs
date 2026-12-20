//! The library on disk: one log per kind (sounds, presets, Sets), a line of JSON per file, appended
//! as each is learned, so learning that stops (Kumi quits, the computer sleeps) carries on where it
//! was. A file learned again adds a line that replaces the one before; one that's gone adds a line
//! saying so; now and then the log is written afresh with only what stands. A reader keeps its place
//! and reads only what was added since.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::io::{self, SeekFrom};
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::DecodePaddingMode;
use base64::Engine;
use indexmap::IndexSet;
use kumi_common::js::json::{stringify, stringify_pretty};
use serde::de::{DeserializeOwned, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

/// Node's EPERM, EBUSY and EACCES.
fn is_busy(error: &io::Error) -> bool {
    #[cfg(unix)]
    {
        matches!(error.raw_os_error(), Some(libc::EPERM | libc::EBUSY | libc::EACCES))
    }
    #[cfg(windows)]
    {
        // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION
        matches!(error.raw_os_error(), Some(5 | 32 | 33)) || error.kind() == io::ErrorKind::PermissionDenied
    }
    #[cfg(not(any(unix, windows)))]
    {
        error.kind() == io::ErrorKind::PermissionDenied
    }
}

/// Put a written file in place; on Windows a reader holding the old one briefly refuses it, so it's tried again.
async fn replace(from: &Path, to: &Path) -> io::Result<()> {
    let mut attempt: u64 = 0;
    loop {
        match tokio::fs::rename(from, to).await {
            Ok(()) => return Ok(()),
            Err(error) => {
                if attempt >= 5 || !is_busy(&error) {
                    return Err(error);
                }
                tokio::time::sleep(Duration::from_millis(100 * (attempt + 1))).await;
                attempt += 1;
            }
        }
    }
}

/// Every entry is about one file, as it was when learned.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub mtime: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone: Option<bool>,
}

impl Entry {
    /// The line that says a file is gone.
    pub fn gone(path: impl Into<String>) -> Entry {
        Entry { path: path.into(), size: 0, mtime: 0, gone: Some(true) }
    }
}

/// What a log's entries share with `Entry`: the path that names the file.
pub trait LogEntry: Serialize + DeserializeOwned {
    fn path(&self) -> &str;
}

/// An entry a log reader holds and hands out shared: the sounds' index takes the same entries, not copies (a big
/// library's sounds would otherwise be in memory twice). It reads and writes as the entry itself.
#[derive(Debug, PartialEq)]
pub struct Held<T>(pub std::rc::Rc<T>);

impl<T> Clone for Held<T> {
    fn clone(&self) -> Self {
        Held(std::rc::Rc::clone(&self.0))
    }
}

impl<T> std::ops::Deref for Held<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Serialize> Serialize for Held<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Held<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(deserializer).map(|entry| Held(std::rc::Rc::new(entry)))
    }
}

impl<T: LogEntry> LogEntry for Held<T> {
    fn path(&self) -> &str {
        self.0.path()
    }
}

impl LogEntry for Entry {
    fn path(&self) -> &str {
        &self.path
    }
}

/// A log's entries as its lines leave them: in order, each found by its path. An entry is found by its own path, not by
/// a copy of it (a map's keys would hold a big library's paths a second time).
#[derive(Debug)]
pub struct Entries<T>(IndexSet<ByPath<T>>);

/// An entry known by its path: two are the same entry when their paths are.
#[derive(Debug)]
struct ByPath<T>(T);

impl<T: LogEntry> PartialEq for ByPath<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0.path() == other.0.path()
    }
}

impl<T: LogEntry> Eq for ByPath<T> {}

/// As its path's text hashes, so a path finds it.
impl<T: LogEntry> Hash for ByPath<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.path().hash(state)
    }
}

impl<T: LogEntry> Borrow<str> for ByPath<T> {
    fn borrow(&self) -> &str {
        self.0.path()
    }
}

impl<T> Default for Entries<T> {
    fn default() -> Self {
        Entries(IndexSet::default())
    }
}

impl<T: LogEntry> Entries<T> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn clear(&mut self) {
        self.0.clear()
    }
    pub fn get(&self, path: &str) -> Option<&T> {
        self.0.get(path).map(|entry| &entry.0)
    }
    pub fn contains_key(&self, path: &str) -> bool {
        self.0.contains(path)
    }
    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &str> + ExactSizeIterator {
        self.0.iter().map(|entry| entry.0.path())
    }
    pub fn values(&self) -> impl DoubleEndedIterator<Item = &T> + ExactSizeIterator {
        self.0.iter().map(|entry| &entry.0)
    }
    pub fn into_values(self) -> impl DoubleEndedIterator<Item = T> + ExactSizeIterator {
        self.0.into_iter().map(|entry| entry.0)
    }
    /// The entry in its path's place: where the entry with that path was, or at the end.
    pub fn insert(&mut self, entry: T) {
        self.0.replace(ByPath(entry));
    }
    pub fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) {
        self.0.retain(|entry| keep(&entry.0))
    }
    fn reserve(&mut self, more: usize) {
        self.0.reserve(more)
    }
}

impl<T: LogEntry> std::ops::Index<&str> for Entries<T> {
    type Output = T;
    fn index(&self, path: &str) -> &T {
        self.get(path).expect("no entry with that path")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    kumi_library: String,
    version: u32,
    generation: String,
    created: i64,
}

/// Files Kumi writes that only this user can read: the library says what's on their computer.
const PRIVATE: u32 = 0o600;

async fn make_private_dir(folder: &Path) -> io::Result<()> {
    let mut builder = tokio::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(folder).await
}

async fn open_private(path: &Path, append: bool) -> io::Result<tokio::fs::File> {
    let mut options = tokio::fs::OpenOptions::new();
    options.create(true);
    if append {
        options.append(true);
    } else {
        options.write(true).truncate(true);
    }
    #[cfg(unix)]
    options.mode(PRIVATE);
    #[cfg(not(unix))]
    let _ = PRIVATE;
    options.open(path).await
}

async fn write_private(path: &Path, text: &str) -> io::Result<()> {
    let mut file = open_private(path, false).await?;
    file.write_all(text.as_bytes()).await?;
    file.flush().await
}

fn as_io(error: serde_json::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

/// Read the header and the entries through the same handle, even if a learner replaces the file meanwhile.
async fn open_log(file: &Path, kind: &str, version: u32, for_update: bool) -> io::Result<Option<(Header, tokio::fs::File)>> {
    let mut handle = match tokio::fs::File::open(file).await {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut buffer = vec![0u8; 512];
    let mut filled = 0;
    while filled < buffer.len() {
        let count = handle.read(&mut buffer[filled..]).await?;
        if count == 0 {
            break;
        }
        filled += count;
    }
    let line = buffer[..filled].split(|&b| b == b'\n').next().unwrap_or_default();
    let header = std::str::from_utf8(line).ok().and_then(parse_header);
    // An unreadable catalog is not an empty catalog. Only an explicit rebuild
    // may replace an unknown format. Reads can still report it as unavailable.
    if for_update
        && filled != 0
        && (line.len() == buffer.len() || header.as_ref().is_none_or(|h| h.kumi_library != kind || h.generation.is_empty()))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Kumi couldn't recognize this library's header. The library was left in place.",
        ));
    }
    let Some(header) = header else { return Ok(None) };
    if for_update && header.version > version {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "This library was written by a newer version of Kumi."));
    }
    Ok((header.kumi_library == kind && header.version == version).then_some((header, handle)))
}

fn parse_header(line: &str) -> Option<Header> {
    let value: Value = serde_json::from_str(line).ok()?;
    let kumi_library = value.get("kumiLibrary")?.as_str()?.to_string();
    let version = value.get("version")?.as_f64()?;
    let generation = value.get("generation")?.as_str()?.to_string();
    let created = value.get("created").and_then(Value::as_i64).unwrap_or(0);
    let version = if version.fract() != 0.0 || version < 0.0 || version > u32::MAX as f64 { u32::MAX } else { version as u32 };
    Some(Header { kumi_library, version, generation, created })
}

/// A log of entries of one kind, at one version: an older version's log is started afresh.
#[derive(Debug, Clone)]
pub struct Log<T> {
    pub file: PathBuf,
    pub kind: String,
    pub version: u32,
    entry: PhantomData<T>,
}

impl<T: LogEntry> Log<T> {
    pub fn new(file: impl Into<PathBuf>, kind: &str, version: u32) -> Self {
        Log { file: file.into(), kind: kind.to_string(), version, entry: PhantomData }
    }

    /// What stands in the log now, by path.
    pub async fn load(&self) -> Entries<T> {
        self.try_load().await.unwrap_or_default()
    }

    /// Learning rewrites the whole log at the end. A read error must never look like an empty library.
    pub(crate) async fn try_load(&self) -> io::Result<Entries<T>> {
        let mut reader = LogReader::new(&self.file, &self.kind, self.version);
        reader.read(true).await?;
        Ok(reader.entries)
    }

    /// Add entries (learned, or gone) at the end; start a fresh log for an older version.
    pub async fn append<E: Serialize>(&self, entries: &[E]) -> io::Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let mut text = String::new();
        if let Some((_, mut handle)) = open_log(&self.file, &self.kind, self.version, true).await? {
            // Delimit a complete last row or a torn write before appending the new batch.
            handle.seek(SeekFrom::End(-1)).await?;
            if handle.read_u8().await? != b'\n' {
                text.push('\n');
            }
        } else {
            self.write(std::iter::empty()).await?;
        }
        for entry in entries {
            text.push_str(&stringify(&serde_json::to_value(entry).map_err(as_io)?));
            text.push('\n');
        }
        let mut file = open_private(&self.file, true).await?;
        file.write_all(text.as_bytes()).await?;
        file.flush().await
    }

    /// The log written afresh with only `entries`: a new generation, which readers load whole.
    pub async fn write<'a, I>(&self, entries: I) -> io::Result<()>
    where
        I: IntoIterator<Item = &'a T>,
        T: 'a,
    {
        let folder = self.file.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        make_private_dir(&folder).await?;
        let header = Header {
            kumi_library: self.kind.clone(),
            version: self.version,
            generation: uuid::Uuid::new_v4().to_string(),
            created: kumi_common::time::now_ms(),
        };
        let temporary = folder.join(format!(".{}-{}", self.kind, uuid::Uuid::new_v4()));
        let written = async {
            // A line at a time through a buffer: the log is never held whole in memory (nor its lines, nor their join).
            // A megabyte of it: a 100 MB log is a hundred writes, not tokio's default's 12,800.
            let mut file = tokio::io::BufWriter::with_capacity(1 << 20, open_private(&temporary, false).await?);
            file.write_all(stringify(&serde_json::to_value(&header).map_err(as_io)?).as_bytes()).await?;
            file.write_all(b"\n").await?;
            for entry in entries {
                file.write_all(stringify(&serde_json::to_value(entry).map_err(as_io)?).as_bytes()).await?;
                file.write_all(b"\n").await?;
            }
            file.flush().await?;
            replace(&temporary, &self.file).await
        }
        .await;
        if let Err(error) = written {
            let _ = tokio::fs::remove_file(&temporary).await;
            return Err(error);
        }
        Ok(())
    }
}

/// What a line says of its file, as a JSON value of it says: its `path` when that's text, and whether its `gone` is
/// truthy (JavaScript's truthiness; a key said twice, its last). Read through without keeping the rest, which is
/// checked as a value's would be (a number out of range is no line): the line is then read once, as its entry.
#[derive(Default)]
struct Line {
    path: Option<String>,
    gone: bool,
}

impl<'de> Deserialize<'de> for Line {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Line, D::Error> {
        struct Keys;
        impl<'de> Visitor<'de> for Keys {
            type Value = Line;
            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Line, A::Error> {
                let mut line = Line::default();
                while let Some(key) = map.next_key::<Key>()? {
                    let seen = map.next_value_seed(Through { text: key == Key::Path })?;
                    match key {
                        Key::Path => line.path = seen.text,
                        Key::Gone => line.gone = seen.truthy,
                        Key::Other => {}
                    }
                }
                Ok(line)
            }
        }
        deserializer.deserialize_map(Keys)
    }
}

/// A line's key, as far as reading a line goes.
#[derive(PartialEq)]
enum Key {
    Path,
    Gone,
    Other,
}

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Key, D::Error> {
        struct Name;
        impl Visitor<'_> for Name {
            type Value = Key;
            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a key")
            }
            fn visit_str<E>(self, key: &str) -> Result<Key, E> {
                Ok(match key {
                    "path" => Key::Path,
                    "gone" => Key::Gone,
                    _ => Key::Other,
                })
            }
        }
        deserializer.deserialize_str(Name)
    }
}

/// A value read through, as a JSON value would be read: its truthiness, and its text when that's asked for and it's a
/// string. Nothing else is kept.
struct Through {
    text: bool,
}

struct Seen {
    truthy: bool,
    text: Option<String>,
}

impl Seen {
    fn of(truthy: bool) -> Seen {
        Seen { truthy, text: None }
    }
}

impl<'de> DeserializeSeed<'de> for Through {
    type Value = Seen;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Seen, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Through {
    type Value = Seen;
    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a value")
    }
    fn visit_bool<E>(self, flag: bool) -> Result<Seen, E> {
        Ok(Seen::of(flag))
    }
    fn visit_i64<E>(self, number: i64) -> Result<Seen, E> {
        Ok(Seen::of(number != 0))
    }
    fn visit_u64<E>(self, number: u64) -> Result<Seen, E> {
        Ok(Seen::of(number != 0))
    }
    fn visit_f64<E>(self, number: f64) -> Result<Seen, E> {
        Ok(Seen::of(number != 0.0 && !number.is_nan()))
    }
    fn visit_str<E>(self, text: &str) -> Result<Seen, E> {
        Ok(Seen { truthy: !text.is_empty(), text: self.text.then(|| text.to_owned()) })
    }
    fn visit_unit<E>(self) -> Result<Seen, E> {
        Ok(Seen::of(false))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Seen, A::Error> {
        while items.next_element_seed(Through { text: false })?.is_some() {}
        Ok(Seen::of(true))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Seen, A::Error> {
        while map.next_key_seed(Through { text: false })?.is_some() {
            map.next_value_seed(Through { text: false })?;
        }
        Ok(Seen::of(true))
    }
}

/// Apply a log's lines to `entries`; a line cut off by a crash is left out. A path's last line decides: gone, it
/// leaves; learned, it goes to the end, so the entries come out as applying the lines one by one leaves them. The
/// entries are gone through once for all the lines (removing one entry at a time moves every entry after it).
fn apply_lines<T: LogEntry>(text: &str, entries: &mut Entries<T>) {
    // Each path's last line, numbered; None is gone.
    let mut last: HashMap<String, (usize, Option<T>)> = HashMap::new();
    for (number, line) in text.split('\n').enumerate() {
        if line.is_empty() {
            continue;
        }
        let Ok(Line { path: Some(path), gone }) = serde_json::from_str::<Line>(line) else { continue };
        let entry = if gone {
            None
        } else {
            // TS: kept a line as parsed; one that isn't an entry of this kind is left out here. One that reads only as
            // a value (a key said twice) is read that way, as every line once was.
            let read = serde_json::from_str::<T>(line).or_else(|_| serde_json::from_value::<T>(serde_json::from_str(line)?));
            let Ok(entry) = read else { continue };
            Some(entry)
        };
        last.insert(path, (number, entry));
    }
    if last.keys().any(|path| entries.contains_key(path)) {
        entries.retain(|entry| !last.contains_key(entry.path()));
    }
    // A line's entry has the line's path (both read its last "path"), so it's found by it.
    let mut learned: Vec<(usize, T)> = last.into_values().filter_map(|(number, entry)| entry.map(|entry| (number, entry))).collect();
    learned.sort_unstable_by_key(|(number, _)| *number);
    entries.reserve(learned.len());
    for (_, entry) in learned {
        entries.insert(entry);
    }
}

/// What a reader's refresh found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Refreshed {
    pub changed: bool,
    pub reloaded: bool,
}

/// Reading a log as it grows: the first read loads it whole, later ones only what was appended since
/// (or the whole again when it was written afresh). `changed` says whether anything did.
#[derive(Debug)]
pub struct LogReader<T> {
    pub file: PathBuf,
    pub kind: String,
    pub version: u32,
    generation: Option<String>,
    offset: u64,
    /// Work already applied, still to report if a caller stopped waiting between chunks.
    pending: Refreshed,
    pub entries: Entries<T>,
}

impl<T: LogEntry> LogReader<T> {
    pub fn new(file: impl Into<PathBuf>, kind: &str, version: u32) -> Self {
        LogReader {
            file: file.into(),
            kind: kind.to_string(),
            version,
            generation: None,
            offset: 0,
            pending: Refreshed::default(),
            entries: Entries::new(),
        }
    }

    pub async fn refresh(&mut self) -> io::Result<Refreshed> {
        self.read(false).await
    }

    /// A one-time load can take a valid last line without a newline. A reader following appends must wait for it.
    async fn read(&mut self, final_line: bool) -> io::Result<Refreshed> {
        let Some((header, mut handle)) = open_log(&self.file, &self.kind, self.version, final_line).await? else {
            let had = self.pending.changed || !self.entries.is_empty();
            self.entries.clear();
            self.generation = None;
            self.offset = 0;
            self.pending = Refreshed::default();
            return Ok(Refreshed { changed: had, reloaded: had });
        };
        let size = handle.metadata().await?.len();
        if self.generation.as_deref() != Some(header.generation.as_str()) || size < self.offset {
            self.entries.clear();
            self.offset = 0;
            self.generation = Some(header.generation);
            self.pending = Refreshed { changed: true, reloaded: true };
        }
        if size > self.offset {
            handle.seek(SeekFrom::Start(self.offset)).await?;
            self.apply_chunks(handle, size - self.offset, final_line).await?;
        }
        Ok(std::mem::take(&mut self.pending))
    }

    /// Keep one chunk and any unfinished line. Commit the offset with the entries, before yielding to the screen.
    async fn apply_chunks(&mut self, mut input: impl tokio::io::AsyncRead + Unpin, mut left: u64, final_line: bool) -> io::Result<()> {
        const CHUNK: u64 = 1 << 20;
        let mut buffer = Vec::with_capacity(left.min(CHUNK) as usize);
        while left > 0 {
            let start = buffer.len();
            let count = (&mut input).take(left.min(CHUNK)).read_to_end(&mut buffer).await?;
            if count == 0 {
                break;
            }
            left -= count as u64;
            let end = if final_line && left == 0 {
                buffer.len()
            } else {
                memchr::memrchr(b'\n', &buffer[start..]).map_or(0, |at| start + at + 1)
            };
            if end > 0 {
                let from = if self.offset == 0 { memchr::memchr(b'\n', &buffer[..end]).map_or(0, |at| at + 1) } else { 0 };
                apply_lines(&String::from_utf8_lossy(&buffer[from..end]), &mut self.entries);
                self.offset += end as u64;
                self.pending.changed = true;
                buffer.drain(..end);
            }
            if left > 0 {
                tokio::task::yield_now().await;
            }
        }
        Ok(())
    }
}

/// A small JSON file written whole (state, settings of the library's own): unreadable is None.
pub async fn read_json<T: DeserializeOwned>(file: &Path) -> Option<T> {
    let bytes = tokio::fs::read(file).await.ok()?;
    serde_json::from_str(&String::from_utf8_lossy(&bytes)).ok()
}

pub async fn write_json<V: Serialize>(file: &Path, value: &V) -> io::Result<()> {
    write_whole(file, &format!("{}\n", stringify_pretty(&serde_json::to_value(value).map_err(as_io)?, 1))).await
}

/// The same on one line, for a big file only code reads (the sounds' map).
pub async fn write_compact_json<V: Serialize>(file: &Path, value: &V) -> io::Result<()> {
    write_whole(file, &format!("{}\n", serde_json::to_string(value).map_err(as_io)?)).await
}

/// A file written whole beside it, then put in its place, readable only by the producer.
async fn write_whole(file: &Path, text: &str) -> io::Result<()> {
    let folder = file.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    make_private_dir(&folder).await?;
    let temporary = folder.join(format!(".{}.json", uuid::Uuid::new_v4()));
    let written = async {
        write_private(&temporary, &text).await?;
        replace(&temporary, file).await
    }
    .await;
    if let Err(error) = written {
        let _ = tokio::fs::remove_file(&temporary).await;
        return Err(error);
    }
    Ok(())
}

/// Numbers as compact text in a log: a Float32 vector in base64.
pub fn pack_vector<V: Copy + Into<f64>>(values: &[V]) -> String {
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for value in values {
        bytes.extend_from_slice(&((*value).into() as f32).to_le_bytes());
    }
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Node's base64 reading: the alphabet's characters (URL-safe ones too), whatever else is around them.
static LENIENT: LazyLockEngine = LazyLockEngine::new();

struct LazyLockEngine(std::sync::LazyLock<GeneralPurpose>);

impl LazyLockEngine {
    const fn new() -> Self {
        LazyLockEngine(std::sync::LazyLock::new(|| {
            GeneralPurpose::new(
                &base64::alphabet::STANDARD,
                GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent).with_decode_allow_trailing_bits(true),
            )
        }))
    }
}

pub fn unpack_vector(text: &str) -> Vec<f32> {
    let clean: String = text
        .chars()
        .take_while(|c| *c != '=')
        .filter_map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '+' | '/' => Some(c),
            '-' => Some('+'),
            '_' => Some('/'),
            _ => None,
        })
        .collect();
    let clean = &clean[..clean.len() - clean.len() % 4 + if clean.len() % 4 >= 2 { clean.len() % 4 } else { 0 }];
    let bytes = LENIENT.0.decode(clean).unwrap_or_default();
    bytes.chunks_exact(4).map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use indexmap::IndexMap;

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct Sound {
        path: String,
        size: u64,
        mtime: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        class: Option<String>,
    }

    impl LogEntry for Sound {
        fn path(&self) -> &str {
            &self.path
        }
    }

    fn sound(path: &str, class: &str) -> Sound {
        Sound { path: path.into(), size: 10, mtime: 20, class: Some(class.into()) }
    }

    #[tokio::test]
    async fn a_log_is_appended_read_back_and_written_afresh_and_a_reader_reads_only_what_was_added() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sounds.jsonl");
        let log: Log<Sound> = Log::new(&file, "sounds", 1);
        assert!(log.load().await.is_empty());
        log.append(&[sound("/a.wav", "kick"), sound("/b.wav", "hat")]).await.unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("{\"kumiLibrary\":\"sounds\",\"version\":1,\"generation\":\""), "{text}");
        assert!(text.ends_with("{\"path\":\"/a.wav\",\"size\":10,\"mtime\":20,\"class\":\"kick\"}\n{\"path\":\"/b.wav\",\"size\":10,\"mtime\":20,\"class\":\"hat\"}\n"), "{text}");
        let mut reader: LogReader<Sound> = LogReader::new(&file, "sounds", 1);
        assert_eq!(reader.refresh().await.unwrap(), Refreshed { changed: true, reloaded: true });
        assert_eq!(reader.entries.keys().collect::<Vec<_>>(), vec!["/a.wav", "/b.wav"]);
        assert_eq!(reader.refresh().await.unwrap(), Refreshed { changed: false, reloaded: false });
        // A temporary read failure leaves the catalog available, including its read position.
        let backup = dir.path().join("saved");
        std::fs::rename(&file, &backup).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(reader.refresh().await.is_err());
        assert!(log.try_load().await.is_err());
        assert_eq!(reader.entries.keys().collect::<Vec<_>>(), ["/a.wav", "/b.wav"]);
        std::fs::remove_dir(&file).unwrap();
        std::fs::rename(&backup, &file).unwrap();
        assert_eq!(reader.refresh().await.unwrap(), Refreshed::default());
        // Learned again: the newer line replaces the older, at the end. Gone: it leaves.
        log.append(&[serde_json::to_value(sound("/a.wav", "snare")).unwrap(), serde_json::to_value(Entry::gone("/b.wav")).unwrap()])
            .await
            .unwrap();
        assert_eq!(reader.refresh().await.unwrap(), Refreshed { changed: true, reloaded: false });
        assert_eq!(reader.entries.get("/a.wav").and_then(|entry| entry.class.clone()).as_deref(), Some("snare"));
        assert!(!reader.entries.contains_key("/b.wav"));
        let loaded = log.load().await;
        assert_eq!(loaded.len(), 1);
        // Written afresh: a new generation, read whole.
        log.write(loaded.values()).await.unwrap();
        assert_eq!(reader.refresh().await.unwrap(), Refreshed { changed: true, reloaded: true });
        assert_eq!(reader.entries.len(), 1);
        // Another version's log starts afresh.
        let newer: Log<Sound> = Log::new(&file, "sounds", 2);
        assert!(newer.load().await.is_empty());
        newer.append(&[sound("/c.wav", "clap")]).await.unwrap();
        assert_eq!(newer.load().await.len(), 1);
        // A rollback mustn't silently replace a newer library during learning or a log append.
        assert!(log.try_load().await.is_err());
        assert!(log.append(&[sound("/d.wav", "snare")]).await.is_err());
        assert_eq!(newer.load().await.keys().collect::<Vec<_>>(), ["/c.wav"]);
        assert_eq!(reader.refresh().await.unwrap(), Refreshed { changed: true, reloaded: true });
        assert!(reader.entries.is_empty());
        use serde_json::json;
        // A future or damaged header can be longer than this reader knows or have a different shape.
        for header in [
            json!({"kumiLibrary":"sounds","version":3}),
            json!({"kumiLibrary":"sounds","version":3,"generation":"long".repeat(200)}),
            json!({"kumiLibrary":"sets","version":1,"generation":"saved"}),
            json!({"kumiLibrary":"sounds","version":1,"generation":""}),
        ] {
            let original = format!("{header}\n{}\n", json!({"path":"/keep.wav"}));
            tokio::fs::write(&file, &original).await.unwrap();
            assert!(log.try_load().await.is_err(), "{header}");
            assert!(log.append(&[sound("/d.wav", "snare")]).await.is_err(), "{header}");
            assert_eq!(tokio::fs::read_to_string(&file).await.unwrap(), original);
        }
        tokio::fs::write(&file, "").await.unwrap();
        log.append(&[sound("/first.wav", "snare")]).await.unwrap();
        assert!(log.try_load().await.unwrap().contains_key("/first.wav"));
    }

    /// JavaScript's truthiness, for a line's `gone`.
    fn truthy(value: &Value) -> bool {
        match value {
            Value::Null => false,
            Value::Bool(flag) => *flag,
            Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0 && !number.is_nan()),
            Value::String(text) => !text.is_empty(),
            Value::Array(_) | Value::Object(_) => true,
        }
    }

    /// What applying a log's lines one at a time leaves, each read as a JSON value first (as every line once was).
    fn apply_one_by_one(text: &str, entries: &mut IndexMap<String, Sound>) {
        for line in text.split('\n') {
            let Ok(value) = serde_json::from_str::<Value>(line) else { continue };
            let Some(path) = value.get("path").and_then(Value::as_str).map(str::to_string) else { continue };
            if value.get("gone").is_some_and(truthy) {
                entries.shift_remove(&path);
            } else if let Ok(entry) = serde_json::from_value::<Sound>(value) {
                entries.shift_remove(&path);
                entries.insert(path, entry);
            }
        }
    }

    /// Entries as a map by path kept them: one learned again takes the place of the one before, a new one goes at the
    /// end, and each is found by its path.
    #[test]
    fn an_entry_learned_again_takes_its_paths_place() {
        let mut entries = Entries::new();
        for sound in [sound("/a.wav", "kick"), sound("/b.wav", "hat"), sound("/c.wav", "clap")] {
            entries.insert(sound);
        }
        entries.insert(sound("/b.wav", "snare"));
        entries.insert(sound("/d.wav", "tom"));
        assert_eq!(entries.keys().collect::<Vec<_>>(), ["/a.wav", "/b.wav", "/c.wav", "/d.wav"]);
        assert_eq!(entries.get("/b.wav").and_then(|sound| sound.class.as_deref()), Some("snare"));
        assert_eq!(entries["/d.wav"].class.as_deref(), Some("tom"));
        assert!(entries.get("/e.wav").is_none() && !entries.contains_key("/e.wav"));
        entries.retain(|sound| sound.path != "/a.wav");
        let classes: Vec<_> = entries.into_values().map(|sound| sound.class.unwrap()).collect();
        assert_eq!(classes, ["snare", "clap", "tom"]);
    }

    /// Each entry with the path it's found by.
    fn found(entries: &Entries<Sound>) -> Vec<(&str, &Sound)> {
        entries.values().map(|sound| (sound.path(), sound)).collect()
    }

    #[tokio::test]
    async fn lines_applied_together_leave_what_applying_them_one_by_one_does() {
        use rand::{Rng, SeedableRng};
        let mut random = rand::rngs::StdRng::seed_from_u64(245);
        for round in 0..200 {
            let paths = random.random_range(1..40);
            let mut text = String::new();
            for number in 0..random.random_range(0..120) {
                let path = format!("/s/{}.wav", random.random_range(0..paths));
                let line = match random.random_range(0..20) {
                    0..=4 => stringify(&serde_json::to_value(sound(&path, &format!("c{number}"))).unwrap()),
                    5..=7 => stringify(&serde_json::to_value(Entry::gone(&path)).unwrap()),
                    // Not a sound: left out, so it neither replaces nor removes.
                    8 => format!("{{\"path\":\"{path}\",\"size\":\"big\"}}"),
                    9 => format!("{{\"path\":\"{path}\",\"size\":1"),
                    // Gone as JavaScript reads it: any truthy value; with a falsy one, a sound's line like any other.
                    10 => format!("{{\"path\":\"{path}\",\"gone\":{}}}", ["1", "\"yes\"", "[]", "{}", "-2.5"][random.random_range(0..5)]),
                    11 => format!(
                        "{{\"path\":\"{path}\",\"size\":10,\"mtime\":20,\"gone\":{}}}",
                        ["0", "\"\"", "null", "false", "-0.0"][random.random_range(0..5)]
                    ),
                    // A key said twice says its last.
                    12 => format!("{{\"path\":\"{path}\",\"size\":10,\"mtime\":20,\"class\":\"a\",\"class\":\"c{number}\"}}"),
                    13 => format!("{{\"path\":\"/s/0.wav\",\"path\":\"{path}\",\"size\":10,\"mtime\":20,\"gone\":true,\"gone\":false}}"),
                    // A key written with escapes is the same key.
                    14 => format!("{{\"p\\u0061th\":\"{path}\",\"g\\u006fne\":true}}"),
                    // No path, a path that isn't text, or not an object: left out.
                    15 => format!("{{\"size\":10,\"mtime\":20,\"class\":\"c{number}\"}}"),
                    16 => "{\"path\":7,\"size\":10,\"mtime\":20}".to_string(),
                    17 => ["[1,2]", "\"/s/1.wav\"", "5", "null", "{}"][random.random_range(0..5)].to_string(),
                    // What no JSON value holds, anywhere in the line: a number out of range, half a surrogate pair.
                    18 => format!("{{\"path\":\"{path}\",\"size\":10,\"mtime\":20,\"peak\":[1e400]}}"),
                    _ => format!("{{\"path\":\"{path}\",\"size\":10,\"mtime\":20,\"about\":\"\\ud800\"}}"),
                };
                text.push_str(&line);
                text.push('\n');
            }
            let before: Vec<_> = (0..random.random_range(0..20)).map(|index| sound(&format!("/s/{index}.wav"), "old")).collect();
            let entries = |sounds: &[Sound]| {
                let mut entries = Entries::new();
                sounds.iter().cloned().for_each(|sound| entries.insert(sound));
                entries
            };
            let mut expected: IndexMap<_, _> = before.iter().map(|sound| (sound.path.clone(), sound.clone())).collect();
            apply_one_by_one(&text, &mut expected);
            // Each entry is found by the path the line was applied by: the one the entry itself has.
            let expected: Vec<_> = expected.iter().map(|(path, sound)| (path.as_str(), sound)).collect();
            let mut whole = entries(&before);
            apply_lines(&text, &mut whole);
            assert_eq!(found(&whole), expected, "round {round}");
            assert!(expected.iter().all(|(path, sound)| whole.get(path) == Some(sound)), "round {round}");
            // A reader's chunks, split anywhere between lines, leave the same.
            let mut chunked = entries(&before);
            let mut at = 0;
            while at < text.len() {
                let from = (at + random.random_range(1..400)).min(text.len() - 1);
                let end = text[from..].find('\n').map(|found| from + found).unwrap_or(text.len() - 1);
                apply_lines(&text[at..=end], &mut chunked);
                at = end + 1;
            }
            assert_eq!(found(&chunked), expected, "round {round}, chunked");
        }
    }

    #[tokio::test]
    async fn a_log_written_afresh_is_its_header_then_a_line_per_entry() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sounds.jsonl");
        let log: Log<Sound> = Log::new(&file, "sounds", 1);
        log.write([sound("/a.wav", "kick"), sound("/b.wav", "hat")].iter()).await.unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        let (header, rest) = text.split_once('\n').unwrap();
        let header: Value = serde_json::from_str(header).unwrap();
        assert_eq!((header["kumiLibrary"].as_str(), header["version"].as_u64()), (Some("sounds"), Some(1)));
        assert_eq!(
            rest,
            "{\"path\":\"/a.wav\",\"size\":10,\"mtime\":20,\"class\":\"kick\"}\n{\"path\":\"/b.wav\",\"size\":10,\"mtime\":20,\"class\":\"hat\"}\n"
        );
        log.write(std::iter::empty()).await.unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.ends_with("}\n") && text.matches('\n').count() == 1, "{text}");
    }

    #[tokio::test]
    async fn stopping_between_chunks_leaves_the_next_refresh_to_finish_the_log() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sounds.jsonl");
        let log: Log<Sound> = Log::new(&file, "sounds", 1);
        log.append(&[sound("/a.wav", "kick")]).await.unwrap();
        let mut reader = LogReader::<Sound>::new(&file, "sounds", 1);
        reader.refresh().await.unwrap();
        // A complete line, one spanning chunks and one waiting for its newline.
        let more = [sound("/b.wav", "hat"), sound("/c.wav", &"音".repeat(400_000)), sound("/d.wav", "tom")]
            .map(|entry| serde_json::to_string(&entry).unwrap())
            .join("\n");
        let mut appending = std::fs::OpenOptions::new().append(true).open(&file).unwrap();
        appending.write_all(more.as_bytes()).unwrap();
        {
            // A slice always reads immediately, so the first yield is between chunks.
            let mut applying = std::pin::pin!(reader.apply_chunks(more.as_bytes(), more.len() as u64, false));
            assert!(futures::poll!(&mut applying).is_pending());
        }
        assert_eq!(reader.entries.keys().collect::<Vec<_>>(), ["/a.wav", "/b.wav"]);
        assert_eq!(reader.refresh().await.unwrap(), Refreshed { changed: true, reloaded: false });
        assert_eq!(reader.entries.keys().collect::<Vec<_>>(), ["/a.wav", "/b.wav", "/c.wav"]);
        assert!(!reader.refresh().await.unwrap().changed);
        let loaded = log.load().await;
        assert_eq!(loaded.keys().collect::<Vec<_>>(), ["/a.wav", "/b.wav", "/c.wav", "/d.wav"]);
        drop(appending);
        // A later learn can follow a valid unterminated row or a torn write.
        log.append(&[sound("/e.wav", "bass")]).await.unwrap();
        assert!(reader.refresh().await.unwrap().changed);
        assert_eq!(reader.entries.keys().collect::<Vec<_>>(), ["/a.wav", "/b.wav", "/c.wav", "/d.wav", "/e.wav"]);
        std::fs::OpenOptions::new().append(true).open(&file).unwrap().write_all(br#"{"path":"/broken"#).unwrap();
        log.append(&[sound("/f.wav", "ride")]).await.unwrap();
        assert!(reader.refresh().await.unwrap().changed);
        assert_eq!(reader.entries.keys().collect::<Vec<_>>(), ["/a.wav", "/b.wav", "/c.wav", "/d.wav", "/e.wav", "/f.wav"]);
        assert_eq!(found(&reader.entries), found(&log.load().await));
    }

    #[tokio::test]
    async fn a_line_that_isnt_utf8_reads_lossily_and_its_neighbours_whole() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sounds.jsonl");
        let log: Log<Sound> = Log::new(&file, "sounds", 1);
        log.append(&[sound("/a.wav", "kick")]).await.unwrap();
        let mut bytes = std::fs::read(&file).unwrap();
        bytes.extend_from_slice(b"{\"path\":\"/b\xff.wav\",\"size\":10,\"mtime\":20}\n");
        bytes.extend_from_slice(b"{\"path\":\"/c.wav\",\"size\":10,\"mtime\":20,\"class\":\"hat\"}\n");
        std::fs::write(&file, bytes).unwrap();
        let mut reader: LogReader<Sound> = LogReader::new(&file, "sounds", 1);
        reader.refresh().await.unwrap();
        assert_eq!(reader.entries.keys().collect::<Vec<_>>(), ["/a.wav", "/b\u{fffd}.wav", "/c.wav"]);
        assert_eq!(log.load().await.keys().collect::<Vec<_>>(), ["/a.wav", "/b\u{fffd}.wav", "/c.wav"]);
    }

    #[tokio::test]
    async fn json_files_are_written_with_one_space_of_indent_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("deeper").join("state.json");
        write_json(&file, &serde_json::json!({ "last": { "sounds": 7 }, "list": [1, 2] })).await.unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\n \"last\": {\n  \"sounds\": 7\n },\n \"list\": [\n  1,\n  2\n ]\n}\n");
        let read: Option<Value> = read_json(&file).await;
        assert_eq!(read.unwrap()["last"]["sounds"], 7);
        let none: Option<Value> = read_json(&dir.path().join("missing.json")).await;
        assert!(none.is_none());
    }

    #[test]
    fn vectors_pack_to_base64_and_back() {
        let packed = pack_vector(&[1.0f32, -2.5, 0.0]);
        assert_eq!(packed, "AACAPwAAIMAAAAAA");
        assert_eq!(unpack_vector(&packed), vec![1.0, -2.5, 0.0]);
        assert_eq!(unpack_vector("AACAPwAAIM"), vec![1.0]);
        assert_eq!(unpack_vector(""), Vec::<f32>::new());
    }
}
