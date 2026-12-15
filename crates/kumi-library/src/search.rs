//! In-memory sound, preset and Set search, including measured similarity and reasons for each hit.
pub use super::classify::tokens;
use super::{
    classify::{parse_key, ClassFrom, SoundClass, SoundKind, CLASSES},
    features::{VECTOR_GROUPS, VECTOR_LENGTH},
    learn::{extension, PresetEntry, SetEntry, SoundEntry},
    presets::PresetCategory,
    sets::{SetDevice, SetSummary, SetTrack},
    sources::{basename, below, Source},
    store::unpack_vector,
    taste::{colour_name, track_role},
};
use kumi_common::js::{
    number::{round, to_fixed, to_string},
    string::{locale_compare_numeric_base, trim},
};
use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    path::Path,
    rc::Rc,
    sync::LazyLock,
};
fn plain_word(word: &str) -> String {
    word.to_lowercase().chars().filter(|c| *c != '-' && *c != '_' && !kumi_common::js::string::trim(&c.to_string()).is_empty()).collect()
}
pub fn class_for_word(word: &str) -> Option<SoundClass> {
    static WORDS: LazyLock<HashMap<String, SoundClass>> = LazyLock::new(|| {
        let mut words = HashMap::new();
        for class in CLASSES {
            words.insert(class.to_string(), class);
            words.insert(format!("{class}s"), class);
        }
        for (word, class) in [
            ("hihat", "hat"),
            ("hihats", "hat"),
            ("hh", "hat"),
            ("bd", "kick"),
            ("kik", "kick"),
            ("sd", "snare"),
            ("vox", "vocal"),
            ("vocals", "vocal"),
            ("voice", "vocal"),
            ("percussion", "perc"),
            ("crash", "cymbal"),
            ("ride", "cymbal"),
            ("808", "bass"),
            ("sub", "bass"),
            ("piano", "keys"),
            ("chord", "keys"),
            ("chords", "keys"),
            ("riser", "fx"),
            ("sfx", "fx"),
            ("impact", "fx"),
            ("atmos", "texture"),
            ("ambience", "texture"),
            ("drum", "drums"),
            ("break", "drums"),
            ("breaks", "drums"),
        ] {
            words.insert(word.into(), SoundClass::parse(class).unwrap());
        }
        words
    });
    WORDS.get(&plain_word(word)).copied()
}
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Measure {
    Brightness,
    Flatness,
    Attack,
    Decay,
    Seconds,
    Loudness,
    Width,
    Low,
    High,
    Onsets,
}
#[derive(Clone, Copy)]
struct Descriptor {
    measure: Measure,
    high: bool,
    says: &'static str,
}
impl Descriptor {
    fn place(self, rank: f64) -> f64 {
        if self.high {
            rank
        } else {
            1. - rank
        }
    }
}
fn descriptor(word: &str) -> Option<Descriptor> {
    let (measure, high, says) = match plain_word(word).as_str() {
        "dark" => (Measure::Brightness, false, "dark"),
        "warm" => (Measure::Brightness, false, "warm"),
        "muffled" => (Measure::Brightness, false, "muffled"),
        "mellow" => (Measure::Brightness, false, "mellow"),
        "dull" => (Measure::Brightness, false, "dull"),
        "deep" => (Measure::Low, true, "deep"),
        "bright" => (Measure::Brightness, true, "bright"),
        "crisp" => (Measure::Brightness, true, "crisp"),
        "airy" => (Measure::High, true, "airy"),
        "sharp" => (Measure::Attack, false, "sharp"),
        "harsh" => (Measure::Brightness, true, "harsh"),
        "shiny" => (Measure::Brightness, true, "shiny"),
        "punchy" => (Measure::Attack, false, "punchy"),
        "snappy" => (Measure::Decay, false, "snappy"),
        "tight" => (Measure::Decay, false, "tight"),
        "short" => (Measure::Seconds, false, "short"),
        "long" => (Measure::Seconds, true, "long"),
        "boomy" => (Measure::Decay, true, "boomy"),
        "big" => (Measure::Decay, true, "big"),
        "soft" => (Measure::Attack, true, "soft"),
        "slow" => (Measure::Attack, true, "slow"),
        "dusty" => (Measure::Flatness, true, "dusty"),
        "lofi" => (Measure::Flatness, true, "lo-fi"),
        "gritty" => (Measure::Flatness, true, "gritty"),
        "dirty" => (Measure::Flatness, true, "dirty"),
        "crunchy" => (Measure::Flatness, true, "crunchy"),
        "noisy" => (Measure::Flatness, true, "noisy"),
        "distorted" => (Measure::Flatness, true, "distorted"),
        "clean" => (Measure::Flatness, false, "clean"),
        "pure" => (Measure::Flatness, false, "pure"),
        "wide" => (Measure::Width, true, "wide"),
        "stereo" => (Measure::Width, true, "wide"),
        "mono" => (Measure::Width, false, "mono"),
        "narrow" => (Measure::Width, false, "narrow"),
        "loud" => (Measure::Loudness, true, "loud"),
        "quiet" => (Measure::Loudness, false, "quiet"),
        "heavy" => (Measure::Low, true, "heavy"),
        "fat" => (Measure::Low, true, "fat"),
        "thick" => (Measure::Low, true, "thick"),
        "thin" => (Measure::Low, false, "thin"),
        "busy" => (Measure::Onsets, true, "busy"),
        "sparse" => (Measure::Onsets, false, "sparse"),
        _ => return None,
    };
    Some(Descriptor { measure, high, says })
}
pub fn is_descriptor(word: &str) -> bool {
    descriptor(word).is_some()
}
fn measure_of(entry: &SoundEntry, measure: Measure) -> Option<f64> {
    match measure {
        Measure::Brightness => entry.brightness,
        Measure::Flatness => entry.flatness,
        Measure::Attack => entry.attack,
        Measure::Decay => entry.decay,
        Measure::Seconds => entry.seconds,
        Measure::Loudness => entry.loudness,
        Measure::Width => entry.width,
        Measure::Low => entry.low,
        Measure::High => entry.high,
        Measure::Onsets => entry.onsets,
    }
}
fn measure_words(measure: Measure, value: f64) -> String {
    match measure {
        Measure::Brightness => format!(
            "brightness {}",
            if value >= 1000. { format!("{} kHz", to_fixed(value / 1000., 1)) } else { format!("{} Hz", to_string(round(value))) }
        ),
        Measure::Flatness => format!("noise {}%", to_string(round(value * 100.))),
        Measure::Attack => format!("attack {} ms", to_string(round(value))),
        Measure::Decay => format!("decay {} ms", to_string(round(value))),
        Measure::Seconds => format!("{} s", to_fixed(value, if value < 10. { 2 } else { 1 })),
        Measure::Loudness => format!("{} LUFS", to_string(round(value))),
        Measure::Width => format!("width {}%", to_string(round(value * 100.))),
        Measure::Low => format!("low end {}%", to_string(round(value * 100.))),
        Measure::High => format!("highs {}%", to_string(round(value * 100.))),
        Measure::Onsets => format!("{} hits/s", to_fixed(value, 1)),
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LikeSound {
    pub vector: Vec<f64>,
    pub name: String,
    #[serde(default)]
    pub path: Option<String>,
    pub brightness: f64,
    pub attack: f64,
    pub seconds: f64,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundQuery {
    #[serde(default)]
    pub words: Vec<String>,
    #[serde(default)]
    pub like: Option<LikeSound>,
    #[serde(default)]
    pub kind: Option<SoundKind>,
    #[serde(default)]
    pub classes: Vec<SoundClass>,
    #[serde(default)]
    pub bpm: Option<f64>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub min_seconds: Option<f64>,
    #[serde(default)]
    pub max_seconds: Option<f64>,
    #[serde(default)]
    pub folders: Option<Vec<String>>,
    #[serde(default)]
    pub random: bool,
    pub limit: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoundHit {
    pub entry: SoundEntry,
    pub name: String,
    #[serde(rename = "where")]
    pub r#where: String,
    pub score: f64,
    pub why: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closeness: Option<f64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult<T> {
    pub hits: Vec<T>,
    pub matched: usize,
}
fn relative_key(key: &str) -> Option<String> {
    let mut parts = key.split(' ');
    let root = parts.next()?;
    let quality = parts.next()?;
    let notes = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    let index = notes.iter().position(|n| *n == root)?;
    match quality {
        "minor" => Some(format!("{} major", notes[(index + 3) % 12])),
        "major" => Some(format!("{} minor", notes[(index + 9) % 12])),
        _ => None,
    }
}
struct Prepared {
    /// The source it's under: which of the index's `roots`.
    root: usize,
    name: String,
    lower: String,
    /// The letters `lower` has, and those its words start with.
    letters: Letters,
    /// Where it is, as the sounds in its folder share it (held once for them all: a big library has ~30 sounds a folder).
    folder: Rc<Folder>,
    /// The lowercased file name: what follows `folder.hay` in the "label/relative path" a word is looked for in.
    file: String,
    vector: Vec<f32>,
}
/// What the sounds of one folder (of one source) share in the index.
#[derive(Debug, PartialEq)]
struct Folder {
    /// The source's label and the folders down to it, as shown ("Splice / Drums / Kicks").
    where_: String,
    /// Those, lowercased, each: a word of the query names one ("kick" in Kicks).
    folders: Vec<String>,
    /// The lowercased "label/relative path" up to and with its last separator; a sound's `file` follows it.
    hay: String,
}
impl Prepared {
    /// Whether the lowercased "label/relative path" holds `word`, exactly as the one string would.
    fn hay_contains(&self, word: &str) -> bool {
        let mut seen = InFolder::unseen();
        seen.look(&self.folder, word);
        seen.in_place(self, word)
    }
}
/// What a word of a search found in the folder it looked at last: a folder's sounds come together, so a search looks
/// at each folder once for them.
struct InFolder {
    folder: *const Folder,
    /// The folder's part of a sound's place holds the word.
    holds: bool,
    /// One of its folders is named for the word, or for more than one of it ("kick" in Kicks).
    named: bool,
    /// The word has no separator, so a file name (which has none) can hold it whole.
    whole: bool,
    /// A word found across the folder's part and a file name holds a separator where the folder's part ends (it ends
    /// with one). For each of the word's separators where the word up to there ends the folder's part: where the rest
    /// of the word starts, which a file name must start with.
    goes_on: Vec<usize>,
}
impl InFolder {
    fn unseen() -> Self {
        InFolder { folder: std::ptr::null(), holds: false, named: false, whole: false, goes_on: vec![] }
    }
    fn look(&mut self, folder: &Rc<Folder>, word: &str) {
        self.folder = Rc::as_ptr(folder);
        self.holds = folder.hay.contains(word);
        self.whole = !word.contains(['/', '\\']);
        self.goes_on.clear();
        let separators = word.match_indices(['/', '\\']).map(|(at, separator)| at + separator.len());
        self.goes_on.extend(separators.filter(|rest| folder.hay.ends_with(&word[..*rest])));
    }
    /// Whether a sound of the folder holds the word in its place: in the folder's part, in its file's, or across.
    fn in_place(&self, made: &Prepared, word: &str) -> bool {
        self.holds || (self.whole && made.file.contains(word)) || self.goes_on.iter().any(|rest| made.file.starts_with(&word[*rest..]))
    }
}
/// The folders an index has made, by their source's label and their path in it: each made once, shared by its sounds.
type Folders = HashMap<String, Rc<Folder>>;
fn prepared(entry: &SoundEntry, source: &Source, root: usize, made: &mut Folders) -> Prepared {
    let relative = below(&entry.path, &source.path).unwrap_or(&entry.path);
    let name = basename(&entry.path);
    let ext = extension(&entry.path);
    let name = name.strip_suffix(&ext).unwrap_or(&name).to_owned();
    let lower = name.to_lowercase();
    let hay = format!("{}/{relative}", source.label).to_lowercase();
    // Split at its last separator: the folder's part (shared) and the file's.
    let cut = hay.rfind(['/', '\\']).map_or(0, |at| at + 1);
    let file = hay[cut..].to_owned();
    let at = relative.rfind(['/', '\\']).map_or(0, |at| at + 1);
    let key = format!("{}\u{0}{}", source.label, &relative[..at]);
    let folder = made
        .entry(key)
        .or_insert_with(|| {
            let mut folders: Vec<_> = relative.split(['\\', '/']).map(str::to_owned).collect();
            folders.pop();
            let all = std::iter::once(source.label.clone()).chain(folders).collect::<Vec<_>>();
            Rc::new(Folder { where_: all.join(" / "), folders: all.iter().map(|s| s.to_lowercase()).collect(), hay: hay[..cut].to_owned() })
        })
        .clone();
    Prepared {
        root,
        letters: letters_of(&lower),
        lower,
        name,
        folder,
        file,
        vector: entry.vector.as_deref().map(unpack_vector).unwrap_or_default(),
    }
}
/// The ASCII letters and digits a lowercased name has, and those that start one of its words, a bit each: what `@`'s
/// ranking reads to pass over a name without the letters typed, and to rank one letter without reading the name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Letters {
    pub has: u64,
    pub starts: u64,
}

/// The letters of a lowercased name. A word starts where the letter before isn't a letter or a digit.
pub fn letters_of(lower: &str) -> Letters {
    let mut letters = Letters::default();
    let mut previous: Option<char> = None;
    for letter in lower.chars() {
        if let Some(bit) = letter_bit(letter) {
            letters.has |= bit;
            if previous.is_none_or(|previous| !previous.is_alphanumeric()) {
                letters.starts |= bit;
            }
        }
        previous = Some(letter);
    }
    letters
}

/// A letter's bit in [`Letters`]: a to z, then 0 to 9; none for any other.
pub fn letter_bit(letter: char) -> Option<u64> {
    match letter {
        'a'..='z' => Some(1 << (letter as u32 - 'a' as u32)),
        '0'..='9' => Some(1 << (26 + letter as u32 - '0' as u32)),
        _ => None,
    }
}

pub struct SoundIndex {
    /// The library's own entries, shared with its log's reader (not copies).
    pub entries: Vec<Rc<SoundEntry>>,
    /// The sources its sounds are under, the longest path first.
    roots: Vec<Source>,
    prepared: Vec<Prepared>,
    vectors: Vec<f32>,
    has_vector: Vec<bool>,
    weights: [f32; VECTOR_LENGTH],
    mean: [f32; VECTOR_LENGTH],
    scale: [f32; VECTOR_LENGTH],
}
impl SoundIndex {
    pub fn new(entries: impl IntoIterator<Item = impl Into<Rc<SoundEntry>>>, sources: &[Source]) -> Self {
        Self::rooted(entries, sources.iter().filter(|s| Path::new(&s.path).exists()).collect())
    }
    /// The sounds of every one of `sources`, its folder there now or not (the map lays them all out).
    pub fn of_every_source(entries: impl IntoIterator<Item = impl Into<Rc<SoundEntry>>>, sources: &[Source]) -> Self {
        Self::rooted(entries, sources.iter().collect())
    }
    fn rooted(entries: impl IntoIterator<Item = impl Into<Rc<SoundEntry>>>, mut roots: Vec<&Source>) -> Self {
        roots.sort_by_key(|s| std::cmp::Reverse(s.path.encode_utf16().count()));
        let mut made = Folders::new();
        let rows: Vec<_> = entries
            .into_iter()
            .map(Into::into)
            .filter_map(|entry: Rc<SoundEntry>| {
                roots.iter().position(|root| below(&entry.path, &root.path).is_some()).map(|at| {
                    let prepared = prepared(&entry, roots[at], at, &mut made);
                    (entry, prepared)
                })
            })
            .collect();
        Self::from_rows(rows, roots.into_iter().cloned().collect())
    }
    fn from_rows(rows: Vec<(Rc<SoundEntry>, Prepared)>, roots: Vec<Source>) -> Self {
        let count = rows.len();
        let (entries, prepared): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let mut index = Self {
            entries,
            roots,
            prepared,
            vectors: vec![0.; count * VECTOR_LENGTH],
            has_vector: vec![false; count],
            weights: [0.; VECTOR_LENGTH],
            mean: [0.; VECTOR_LENGTH],
            scale: [1.; VECTOR_LENGTH],
        };
        let mut at = 0;
        for part in VECTOR_GROUPS {
            for _ in 0..part.count {
                index.weights[at] = (part.weight * if part.count > 3 { 3. / part.count as f64 } else { 1. }).sqrt() as f32;
                at += 1;
            }
        }
        let (mut squares, mut sums) = ([0_f64; VECTOR_LENGTH], [0_f64; VECTOR_LENGTH]);
        let mut measured = 0;
        for (row, prepared) in index.prepared.iter().enumerate() {
            let vector = &prepared.vector;
            if vector.len() != VECTOR_LENGTH {
                continue;
            }
            index.has_vector[row] = true;
            measured += 1;
            for dimension in 0..VECTOR_LENGTH {
                let value = vector[dimension] as f64;
                sums[dimension] += value;
                squares[dimension] += value * value;
            }
        }
        for dimension in 0..VECTOR_LENGTH {
            let average = sums[dimension] / measured.max(1) as f64;
            index.mean[dimension] = average as f32;
            index.scale[dimension] = (index.weights[dimension] as f64
                / 1e-3_f64.max((squares[dimension] / measured.max(1) as f64 - average * average).max(0.).sqrt()))
                as f32;
        }
        for (row, prepared) in index.prepared.iter().enumerate() {
            if !index.has_vector[row] {
                continue;
            }
            for dimension in 0..VECTOR_LENGTH {
                index.vectors[row * VECTOR_LENGTH + dimension] =
                    ((prepared.vector[dimension] as f64 - index.mean[dimension] as f64) * index.scale[dimension] as f64) as f32;
            }
        }
        index
    }
    pub async fn build(entries: impl IntoIterator<Item = impl Into<Rc<SoundEntry>>>, sources: &[Source]) -> Self {
        Self::build_after(entries, sources, None).await
    }
    /// `build`, taking from `before` what it prepared for each sound that's as it was there (the same file, numbers and
    /// source): made again after a learn added a few sounds, the index prepares only those.
    pub async fn build_after(
        entries: impl IntoIterator<Item = impl Into<Rc<SoundEntry>>>,
        sources: &[Source],
        before: Option<SoundIndex>,
    ) -> Self {
        let mut roots = sources.to_vec();
        roots.sort_by_key(|s| std::cmp::Reverse(s.path.encode_utf16().count()));
        let (before_entries, mut before_prepared, before_roots) =
            before.map(|index| (index.entries, index.prepared.into_iter().map(Some).collect::<Vec<_>>(), index.roots)).unwrap_or_default();
        let before_rows: HashMap<&str, usize> = before_entries.iter().enumerate().map(|(row, entry)| (entry.path.as_str(), row)).collect();
        let mut rows = vec![];
        let mut count = 0;
        // Folders made before and kept stay shared with the sounds made now.
        let mut made_folders = Folders::new();
        for entry in entries.into_iter().map(Into::<Rc<SoundEntry>>::into) {
            if let Some(at) = roots.iter().position(|s| below(&entry.path, &s.path).is_some()) {
                let kept = before_rows
                    .get(entry.path.as_str())
                    .copied()
                    .filter(|row| {
                        before_entries[*row].vector == entry.vector
                            && before_prepared[*row].as_ref().is_some_and(|made| before_roots[made.root] == roots[at])
                    })
                    .and_then(|row| before_prepared[row].take());
                let made = match kept {
                    Some(made) => {
                        let relative = below(&entry.path, &roots[at].path).unwrap_or(&entry.path);
                        let cut = relative.rfind(['/', '\\']).map_or(0, |at| at + 1);
                        made_folders.entry(format!("{}\u{0}{}", roots[at].label, &relative[..cut])).or_insert_with(|| made.folder.clone());
                        Prepared { root: at, ..made }
                    }
                    None => prepared(&entry, &roots[at], at, &mut made_folders),
                };
                rows.push((made, entry));
            }
            count += 1;
            if count % 2000 == 0 {
                tokio::task::yield_now().await;
            }
        }
        if count % 2000 != 0 {
            tokio::task::yield_now().await;
        }
        // Off Kumi's thread: a sleeping NAS holds each check for the network's timeout.
        let paths: Vec<String> = roots.iter().map(|s| s.path.clone()).collect();
        let present: HashSet<String> =
            tokio::task::spawn_blocking(move || paths.into_iter().filter(|path| Path::new(path).exists()).collect())
                .await
                .unwrap_or_default();
        // If a longer source vanished while yielding, the constructor uses the next containing source.
        let rows = rows
            .into_iter()
            .filter_map(|(made, entry)| {
                if present.contains(roots[made.root].path.as_str()) {
                    Some((entry, made))
                } else {
                    roots.iter().position(|s| present.contains(s.path.as_str()) && below(&entry.path, &s.path).is_some()).map(|at| {
                        let made = prepared(&entry, &roots[at], at, &mut made_folders);
                        (entry, made)
                    })
                }
            })
            .collect();
        Self::from_rows(rows, roots)
    }
    pub fn size(&self) -> usize {
        self.entries.len()
    }
    pub fn measured(&self) -> usize {
        self.has_vector.iter().filter(|flag| **flag).count()
    }
    /// A sound's name, by its row: its file's, without the extension.
    pub fn name(&self, row: usize) -> &str {
        &self.prepared[row].name
    }
    /// Where a sound is, by its row: its source's label and the folders down to it ("Splice / Drums / Kicks").
    pub fn place(&self, row: usize) -> &str {
        &self.prepared[row].folder.where_
    }
    pub fn holds(&self, folder: &str) -> bool {
        self.entries.iter().any(|e| below(&e.path, folder).is_some())
    }
    pub fn vector_of(&self, path: &str, size: Option<u64>) -> Option<&SoundEntry> {
        self.entries.iter().find(|e| e.path == path && size.is_none_or(|s| e.size == s)).map(|entry| &**entry)
    }
    fn normalized(&self, vector: &[f64]) -> [f32; VECTOR_LENGTH] {
        std::array::from_fn(|d| ((vector.get(d).copied().unwrap_or(0.) - self.mean[d] as f64) * self.scale[d] as f64) as f32)
    }
    /// A row's score for the query's words, added to `score` word by word: false when a word is found neither in its
    /// name, its place, nor its class. Kept apart from the search's loop, which a search without words runs tight.
    #[inline(never)]
    fn scored_by_words(
        &self,
        row: usize,
        entry: &SoundEntry,
        (naming, classes, plurals): (&[String], &[Option<SoundClass>], &[String]),
        in_folder: &mut [InFolder],
        score: &mut f64,
    ) -> bool {
        let made = &self.prepared[row];
        for (((word, class), plural), seen) in naming.iter().zip(classes).zip(plurals).zip(in_folder.iter_mut()) {
            if seen.folder != Rc::as_ptr(&made.folder) {
                seen.look(&made.folder, word);
                seen.named = made.folder.folders.iter().any(|folder| folder == word || folder == plural);
            }
            let in_name = if made.lower.starts_with(word.as_str()) {
                10.
            } else if made.lower.contains(word.as_str()) {
                5.
            } else {
                0.
            };
            let as_class = class.is_some() && entry.r#class == *class;
            if in_name == 0. && !as_class && !seen.in_place(made, word) {
                return false;
            }
            *score += in_name + if seen.named { 3. } else { 0. } + if as_class { 8. } else { 0. };
        }
        true
    }
    pub fn search(&self, query: &SoundQuery) -> SearchResult<SoundHit> {
        self.search_with_reasons(query, false)
    }
    /// The same ranking with model-facing reasons: no seed name, and only canonical musical values,
    /// caller words or fixed measured-descriptor labels. Callers still bound the projected text.
    pub fn search_indexed(&self, query: &SoundQuery) -> SearchResult<SoundHit> {
        self.search_with_reasons(query, true)
    }
    /// The sounds nearest any of `likes` ("more like these"), the query's other filters as `search` keeps them: each
    /// like gives its nearest in turn, so every one of them contributes, a round's closest first; a sound near several
    /// comes once, and the likes themselves (by path) never. One like ranks as `search` does.
    pub fn search_near(&self, query: &SoundQuery, likes: &[LikeSound], indexed: bool) -> SearchResult<SoundHit> {
        let picks: std::collections::HashSet<&str> = likes.iter().filter_map(|like| like.path.as_deref()).collect();
        let mut lists: Vec<std::vec::IntoIter<SoundHit>> = Vec::with_capacity(likes.len());
        let mut matched = 0;
        for like in likes {
            let mut each = query.clone();
            each.like = Some(like.clone());
            each.limit = query.limit + likes.len();
            let found = self.search_with_reasons(&each, indexed);
            matched = matched.max(found.matched);
            lists.push(found.hits.into_iter());
        }
        let mut seen = std::collections::HashSet::new();
        let mut hits = Vec::with_capacity(query.limit);
        while hits.len() < query.limit {
            let mut round: Vec<SoundHit> = lists
                .iter_mut()
                .filter_map(|list| list.find(|hit| !picks.contains(hit.entry.path.as_str()) && seen.insert(hit.entry.path.clone())))
                .collect();
            if round.is_empty() {
                break;
            }
            round.sort_by(|a, b| compare(b.closeness.unwrap_or(0.), a.closeness.unwrap_or(0.)));
            hits.extend(round.into_iter().take(query.limit - hits.len()));
        }
        SearchResult { hits, matched }
    }
    fn search_with_reasons(&self, query: &SoundQuery, indexed: bool) -> SearchResult<SoundHit> {
        let words = words(&query.words);
        let describing: Vec<_> = words.iter().filter_map(|word| descriptor(word)).collect();
        let naming: Vec<_> = words.into_iter().filter(|word| !is_descriptor(word)).collect();
        let classes: Vec<_> = naming.iter().map(|word| class_for_word(word)).collect();
        // A folder named for a word, or for more than one of it ("kick" in Kicks).
        let plurals: Vec<_> = naming.iter().map(|word| format!("{word}s")).collect();
        let key = query.key.as_ref().filter(|s| !s.is_empty()).map(|s| parse_key(s).unwrap_or_else(|| s.clone()));
        let relative = key.as_deref().and_then(relative_key);
        let folders = query.folders.as_ref();
        let like = query.like.as_ref().map(|like| self.normalized(&like.vector));
        let spread = (2. * self.weights.iter().map(|w| *w as f64 * *w as f64).sum::<f64>()).sqrt();
        let (mut rows, mut scores, mut closeness) = (vec![], vec![], vec![]);
        let mut in_folder: Vec<_> = naming.iter().map(|_| InFolder::unseen()).collect();
        for (row, entry) in self.entries.iter().enumerate() {
            if query.kind.is_some_and(|k| entry.kind != Some(k))
                || (!query.classes.is_empty() && entry.r#class.is_none_or(|c| !query.classes.contains(&c)))
                || query.min_seconds.is_some_and(|min| entry.seconds.is_none_or(|s| s < min))
                || query.max_seconds.is_some_and(|max| entry.seconds.is_none_or(|s| s > max))
                || folders.is_some_and(|f| !f.iter().any(|f| below(&entry.path, f).is_some()))
            {
                continue;
            }
            let mut score = 0.;
            if let Some(bpm) = query.bpm {
                let Some(actual) = entry.bpm else { continue };
                let off = (actual / bpm).log2().abs();
                if off < 0.03 {
                    score += 6.;
                } else if (off - 1.).abs() < 0.03 {
                    score += 2.;
                } else {
                    continue;
                }
            }
            if let Some(key) = &key {
                if entry.key.as_ref() == Some(key) {
                    score += 6.;
                } else if entry.key.is_some() && entry.key == relative {
                    score += 3.;
                } else if entry.key.is_none()
                    && entry.note.as_ref().is_some_and(|note| key.strip_prefix(note_root(note)).is_some_and(|rest| rest.starts_with(' ')))
                {
                    score += 4.;
                } else {
                    continue;
                }
            }
            if !naming.is_empty() && !self.scored_by_words(row, entry, (&naming, &classes, &plurals), &mut in_folder, &mut score) {
                continue;
            }
            if let Some(like) = like {
                if !self.has_vector[row] || query.like.as_ref().and_then(|l| l.path.as_ref()) == Some(&entry.path) {
                    continue;
                }
                let distance = (0..VECTOR_LENGTH)
                    .map(|d| {
                        let delta = self.vectors[row * VECTOR_LENGTH + d] as f64 - like[d] as f64;
                        delta * delta
                    })
                    .sum::<f64>();
                let close = 100. * (-2. * (distance.sqrt() / spread).powi(2)).exp();
                score += close;
                closeness.push(close);
            }
            rows.push(row);
            scores.push(score);
        }
        // Rank each measure once, by position among the matches. Synonyms and opposites share those ranks,
        // while every word still contributes to the score and reasons in the order asked.
        let mut ranks = HashMap::new();
        for describe in &describing {
            let ranked = ranks.entry(describe.measure).or_insert_with(|| {
                let mut values: Vec<_> = rows.iter().filter_map(|row| measure_of(&self.entries[*row], describe.measure)).collect();
                values.sort_unstable_by(|a, b| compare(*a, *b));
                let last = values.len().saturating_sub(1).max(1) as f64;
                rows.iter()
                    .map(|row| {
                        // Ranks are in [0, 1]. A missing measurement contributes nothing in either direction.
                        measure_of(&self.entries[*row], describe.measure)
                            .map_or(-1., |value| values.partition_point(|v| *v < value) as f64 / last)
                    })
                    .collect::<Vec<_>>()
            });
            for (score, &rank) in scores.iter_mut().zip(ranked.iter()) {
                if rank >= 0. {
                    *score += describe.place(rank) * 12.;
                }
            }
        }
        let mut order: Vec<_> = (0..rows.len()).collect();
        let chosen = if query.random {
            order.shuffle(&mut rand::rng());
            order.truncate(query.limit);
            order
        } else {
            let mut chosen = top_by(order, query.limit, |a, b| compare(scores[*b], scores[*a]).then(a.cmp(b)));
            chosen.sort_by(|a, b| {
                compare(scores[*b], scores[*a])
                    .then_with(|| locale_compare_numeric_base(&self.prepared[rows[*a]].name, &self.prepared[rows[*b]].name))
            });
            chosen
        };
        SearchResult {
            matched: rows.len(),
            hits: chosen
                .into_iter()
                .map(|at| {
                    let row = rows[at];
                    let entry = &self.entries[row];
                    let made = &self.prepared[row];
                    let mut why = vec![];
                    if let (Some(bpm), Some(actual)) = (query.bpm, entry.bpm) {
                        why.push(format!(
                            "{} BPM{}",
                            to_string(actual),
                            if (actual / bpm).log2().abs() < 0.03 {
                                ""
                            } else if !indexed {
                                " (half or double)"
                            } else if actual < bpm {
                                " (half time)"
                            } else {
                                " (double time)"
                            }
                        ));
                    }
                    if let Some(key) = &key {
                        if indexed {
                            if let Some(actual) = entry.key.as_deref().and_then(parse_key) {
                                why.push(format!("{}key: {actual}", if entry.key == relative { "relative " } else { "" }));
                            } else if let Some(note) = entry.note.as_deref().and_then(super::classify::parse_note) {
                                why.push(format!("note {}", note.name));
                            }
                        } else {
                            why.push(if entry.key.as_ref() == Some(key) {
                                key.clone()
                            } else if entry.key.is_some() && entry.key == relative {
                                format!("{} (relative key)", entry.key.as_ref().unwrap())
                            } else {
                                format!("note {}", entry.note.as_deref().unwrap_or("undefined"))
                            });
                        }
                    }
                    for (word, class) in naming.iter().zip(&classes) {
                        if made.lower.contains(word) {
                            why.push(format!("“{word}” in its name"));
                        } else if made.hay_contains(word) {
                            why.push(format!("in a “{word}” folder"));
                        } else if class.is_some() && entry.r#class == *class {
                            why.push(format!(
                                "a {} by its {}",
                                entry.r#class.unwrap(),
                                if entry.class_from == Some(ClassFrom::Sound) {
                                    if indexed {
                                        "measured sound"
                                    } else {
                                        "sound"
                                    }
                                } else {
                                    "folder"
                                }
                            ));
                        }
                    }
                    for describe in &describing {
                        if let Some(value) = measure_of(entry, describe.measure) {
                            if (!indexed || value.is_finite()) && describe.place(ranks[&describe.measure][at]) >= 0.6 {
                                why.push(format!(
                                    "{}{}: {}",
                                    if indexed { "measured " } else { "" },
                                    describe.says,
                                    measure_words(describe.measure, value)
                                ));
                            }
                        }
                    }
                    let close = closeness.get(at).copied();
                    if let (Some(close), Some(like)) = (close, &query.like) {
                        if !indexed {
                            why.insert(0, format!("{}% like {}{}", to_string(round(close)), like.name, differences(entry, like)));
                        }
                    }
                    SoundHit {
                        // A hit's own copy: a search gives few.
                        entry: SoundEntry::clone(entry),
                        name: made.name.clone(),
                        r#where: made.folder.where_.clone(),
                        score: round(scores[at] * 10.) / 10.,
                        why,
                        closeness: close.map(round),
                    }
                })
                .collect(),
        }
    }
}
fn words(words: &[String]) -> Vec<String> {
    words.iter().map(|w| trim(w).to_lowercase()).filter(|s| !s.is_empty()).collect()
}
fn compare(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or(Ordering::Equal)
}
fn note_root(note: &str) -> &str {
    let without = note.trim_end_matches(|c: char| c.is_ascii_digit());
    if without.len() != note.len() {
        without.strip_suffix('-').unwrap_or(without)
    } else {
        note
    }
}
fn differences(entry: &SoundEntry, like: &LikeSound) -> String {
    let mut notes = vec![];
    if let Some(brightness) = entry.brightness.filter(|_| like.brightness > 0.) {
        let ratio = brightness / like.brightness;
        if ratio > 1.3 {
            notes.push("brighter");
        } else if ratio < 0.77 {
            notes.push("darker");
        }
    }
    if let Some(attack) = entry.attack.filter(|a| (*a - like.attack).abs() > 10_f64.max(like.attack)) {
        notes.push(if attack > like.attack { "a slower attack" } else { "a faster attack" });
    }
    if let Some(seconds) = entry.seconds.filter(|_| like.seconds > 0.) {
        let ratio = seconds / like.seconds;
        if ratio > 1.6 {
            notes.push("longer");
        } else if ratio < 0.6 {
            notes.push("shorter");
        }
    }
    if notes.is_empty() {
        String::new()
    } else {
        format!(" ({})", notes.join(", "))
    }
}
fn top_by<T>(mut items: Vec<T>, limit: usize, compare: impl Fn(&T, &T) -> Ordering) -> Vec<T> {
    if limit == 0 {
        return vec![];
    }
    if items.len() <= limit.saturating_mul(4) {
        items.sort_by(compare);
        items.truncate(limit);
        return items;
    }
    let mut kept = vec![];
    for item in items {
        if kept.len() < limit {
            kept.push(item);
            if kept.len() == limit {
                kept.sort_by(&compare);
            }
            continue;
        }
        if compare(&item, &kept[limit - 1]) != Ordering::Less {
            continue;
        }
        let mut low = 0;
        let mut high = limit - 1;
        while low < high {
            let middle = (low + high) >> 1;
            if compare(&item, &kept[middle]) == Ordering::Less {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        kept.insert(low, item);
        kept.pop();
    }
    kept
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PresetQuery {
    #[serde(default)]
    pub words: Vec<String>,
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    pub limit: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PresetHit {
    pub entry: PresetEntry,
    pub score: f64,
    pub why: Vec<String>,
}
impl SoundIndex {
    /// Each measured sound's row and its numbers as the search compares them: standardized, each group weighted.
    pub fn compared(&self) -> impl Iterator<Item = (usize, &[f32])> + '_ {
        (0..self.entries.len()).filter_map(|row| self.compared_at(row).map(|numbers| (row, numbers)))
    }
    /// The letters the sound's lowercased name in this row has, and those its words start with.
    pub fn letters(&self, row: usize) -> Letters {
        self.prepared.get(row).map(|prepared| prepared.letters).unwrap_or_default()
    }
    /// The sound in this row as the search names it: its file's name without the extension, that name lowercased as the
    /// search matches it, and where it is ("Splice / Drums / 808").
    pub fn named(&self, row: usize) -> Option<(&str, &str, &str)> {
        self.prepared.get(row).map(|prepared| (prepared.name.as_str(), prepared.lower.as_str(), prepared.folder.where_.as_str()))
    }
    /// The numbers the search compares for the sound in this row: None when it isn't measured.
    pub fn compared_at(&self, row: usize) -> Option<&[f32]> {
        self.has_vector.get(row).is_some_and(|has| *has).then(|| &self.vectors[row * VECTOR_LENGTH..(row + 1) * VECTOR_LENGTH])
    }
}

pub fn search_presets<'a>(entries: impl IntoIterator<Item = &'a PresetEntry>, query: &PresetQuery) -> SearchResult<PresetHit> {
    let words = words(&query.words);
    let device = query.device.as_ref().map(|d| trim(d).to_lowercase()).filter(|d| !d.is_empty());
    // The kind asked for, as a preset's is kept (none: a kind no preset has).
    let category = query.category.as_ref().filter(|c| !c.is_empty()).map(|c| serde_json::from_value::<PresetCategory>(json!(c)).ok());
    let mut found = vec![];
    for entry in entries {
        if category.is_some_and(|wanted| wanted.is_none() || entry.category != wanted) {
            continue;
        }
        let device_name = entry.device.as_deref().unwrap_or("").to_lowercase();
        if device.as_ref().is_some_and(|d| {
            !device_name.contains(d) && !entry.inside.as_ref().is_some_and(|inside| inside.iter().any(|i| i.to_lowercase().contains(d)))
        }) {
            continue;
        }
        let name = entry.name.to_lowercase();
        let mut hay = format!(
            "{}/{}/{} {} {}",
            entry.source,
            entry.folder,
            entry.name,
            entry.device.as_deref().unwrap_or(""),
            entry.about.as_deref().unwrap_or("")
        )
        .to_lowercase();
        // Another DAW's preset is found by what it holds too: a REAPER bank's preset names, the FX in a chain.
        if !super::presets::preset_daws(&entry.format).eq([kumi_types::daw::DawId::Ableton]) {
            for inside in entry.inside.iter().flatten() {
                hay.push(' ');
                hay.push_str(&inside.to_lowercase());
            }
        }
        let mut score = if entry.source == "User Library" || entry.source == "Renoise User Library" { 2. } else { 0. };
        let mut why = vec![];
        let mut missing = false;
        for word in &words {
            if !hay.contains(word) {
                missing = true;
                break;
            }
            if name.starts_with(word) {
                score += 10.;
                why.push(format!("“{word}” in its name"));
            } else if name.contains(word) {
                score += 5.;
                why.push(format!("“{word}” in its name"));
            } else if device_name.contains(word) {
                score += 4.;
                why.push(format!("a {} preset", entry.device.as_deref().unwrap_or("undefined")));
            } else {
                why.push(format!("“{word}” in its folder or notes"));
            }
        }
        if missing {
            continue;
        }
        if let Some(device) = &device {
            score += if device_name == *device { 6. } else { 3. };
            why.push(if device_name.contains(device) {
                format!("a {} preset", entry.device.as_deref().unwrap_or("undefined"))
            } else {
                format!("a rack with {}", query.device.as_deref().unwrap())
            });
        }
        found.push((entry, score, why));
    }
    let matched = found.len();
    // Only the hits kept are copied.
    let kept = top_by(found, query.limit, |a, b| compare(b.1, a.1).then_with(|| locale_compare_numeric_base(&a.0.name, &b.0.name)));
    SearchResult { matched, hits: kept.into_iter().map(|(entry, score, why)| PresetHit { entry: entry.clone(), score, why }).collect() }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetQuery {
    #[serde(default)]
    pub words: Vec<String>,
    #[serde(default)]
    pub min_tempo: Option<f64>,
    #[serde(default)]
    pub max_tempo: Option<f64>,
    #[serde(default)]
    pub key: Option<String>,
    pub limit: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetHit {
    pub entry: SetEntry,
    pub score: f64,
    pub why: Vec<String>,
}
fn set_words(set: &SetSummary) -> Vec<(String, String)> {
    let all: Vec<_> = set.tracks.iter().chain(&set.returns).chain(set.main.iter()).collect();
    let mut words = vec![("its name".into(), set.name.clone())];
    words.extend(all.iter().map(|t| (format!("track “{}”", t.name), t.name.clone())));
    for track in &all {
        for device in &track.devices {
            let where_ = format!(
                "“{}” has {}",
                track.name,
                device
                    .preset
                    .as_ref()
                    .filter(|p| !p.is_empty())
                    .map(|p| format!("{p} ({})", device.name))
                    .unwrap_or_else(|| device.name.clone())
            );
            for text in
                std::iter::once(&device.name).chain(device.preset.iter()).chain(device.inside.iter().flatten()).filter(|s| !s.is_empty())
            {
                words.push((where_.clone(), text.clone()));
            }
        }
    }
    for track in &all {
        for plugin in track.plugins.iter().flatten() {
            words.push((format!("“{}” has {plugin}", track.name), plugin.clone()));
        }
    }
    for track in &all {
        for file in &track.samples {
            let name = basename(file);
            words.push((format!("“{}” plays {name}", track.name), name));
        }
    }
    for instrument in set.instruments.iter().flatten() {
        words.push((format!("instrument “{}”", instrument.name), instrument.name.clone()));
        for inside in instrument.inside.iter().flatten() {
            words.push((format!("instrument “{}” has {inside}", instrument.name), inside.clone()));
        }
    }
    words
}
pub fn search_sets<'a>(entries: impl IntoIterator<Item = &'a SetEntry>, query: &SetQuery) -> SearchResult<SetHit> {
    let words = words(&query.words);
    let key = query.key.as_ref().filter(|k| !k.is_empty()).map(|k| parse_key(k).unwrap_or_else(|| k.clone()));
    let mut found = vec![];
    for entry in entries {
        let Some(set) = &entry.set else { continue };
        if query.min_tempo.is_some_and(|min| set.tempo.is_none_or(|t| t < min))
            || query.max_tempo.is_some_and(|max| set.tempo.is_none_or(|t| t > max))
            || key.as_ref().is_some_and(|k| set.key.as_ref() != Some(k))
        {
            continue;
        }
        let texts = if words.is_empty() { vec![] } else { set_words(set) };
        let (mut score, mut why, mut missing) = (0., vec![], false);
        for word in &words {
            let Some((where_, _)) = texts.iter().find(|(_, text)| text.to_lowercase().contains(word)) else {
                missing = true;
                break;
            };
            score += if where_ == "its name" {
                10.
            } else if where_.starts_with("track") {
                6.
            } else {
                3.
            };
            if !why.contains(where_) {
                why.push(if where_ == "its name" { format!("“{word}” in its name") } else { where_.clone() });
            }
        }
        if !missing {
            found.push(SetHit { entry: entry.clone(), score, why });
        }
    }
    SearchResult {
        matched: found.len(),
        hits: top_by(found, query.limit, |a, b| compare(b.score, a.score).then(b.entry.mtime.cmp(&a.entry.mtime))),
    }
}
/// A device in a line: its preset, name, plug-in type and what's inside it.
pub fn describe_device(device: &SetDevice) -> String {
    let mut text =
        device.preset.as_ref().filter(|p| !p.is_empty()).map(|p| format!("{p} ({})", device.name)).unwrap_or_else(|| device.name.clone());
    if let Some(plugin) = device.plugin.as_ref().filter(|p| !p.is_empty() && p.as_str() != "Max for Live") {
        text.push_str(&format!(" [{plugin}]"));
    }
    if let Some(inside) = device.inside.as_ref().filter(|i| !i.is_empty()) {
        text.push_str(&format!(": {}", inside.join(", ")));
    }
    text
}
pub fn describe_track(track: &SetTrack) -> Value {
    let mut row = json!({"name":track.name,"kind":track.kind,"devices":track.devices.iter().map(describe_device).collect::<Vec<_>>(),"clips":track.clips});
    if let Some(role) = track_role(track) {
        row["role"] = json!(role);
    }
    if let Some(group) = track.group.as_ref().filter(|g| !g.is_empty()) {
        row["group"] = json!(group);
    }
    if let Some(color) = track.color {
        row["colour"] = json!(format!("{} (colour {})", colour_name(color).unwrap_or_else(|| "colour".into()), to_string(color)));
    }
    if !track.samples.is_empty() {
        row["samples"] = json!(&track.samples[..track.samples.len().min(12)]);
    }
    if track.frozen == Some(true) {
        row["frozen"] = json!(true);
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        sources::SourceKind,
        store::{pack_vector, Entry},
    };

    fn sound(path: &str, number: f32) -> SoundEntry {
        let numbers: Vec<f32> = (0..VECTOR_LENGTH).map(|dimension| number + dimension as f32).collect();
        SoundEntry {
            file: Entry { path: path.into(), size: 1, mtime: 1, gone: None },
            vector: Some(pack_vector(&numbers)),
            ..Default::default()
        }
    }

    #[test]
    fn repeated_descriptors_rank_only_the_matches_and_keep_ties_and_missing_measurements() {
        let source = Source { path: "/L".into(), label: "Samples".into(), kind: SourceKind::Folder };
        let entries = [Some(50.), Some(100.), Some(200.), Some(200.), Some(400.), None]
            .into_iter()
            .enumerate()
            .map(|(i, brightness)| SoundEntry { brightness, seconds: Some(i as f64), ..sound(&format!("/L/{i}.wav"), i as f32) });
        let index = SoundIndex::of_every_source(entries, &[source]);
        let mut query = SoundQuery {
            words: ["dark", "bright", "warm", "dark"].map(str::to_owned).into(),
            min_seconds: Some(1.),
            limit: 5,
            ..Default::default()
        };
        let found = index.search_indexed(&query);
        let scores: Vec<_> = found.hits.iter().map(|hit| (hit.name.as_str(), hit.score, hit.why.len())).collect();
        assert_eq!(scores, [("1", 36., 3), ("2", 28., 3), ("3", 28., 3), ("4", 12., 1), ("5", 0., 0)]);
        // A filter skipped the first row. Similarity must still follow each match through the sort.
        query.like = Some(LikeSound { vector: (0..VECTOR_LENGTH).map(|i| (i + 4) as f64).collect(), ..Default::default() });
        let found = index.search_indexed(&query);
        let same = found.hits.iter().find(|hit| hit.name == "4").unwrap();
        assert_eq!((same.closeness, same.score), (Some(100.), 112.));
    }

    /// Every row as the index keeps it (its entry, source, what was prepared, its standardized numbers), and the rest.
    fn rows(index: &SoundIndex) -> Vec<String> {
        let row = |row: usize| {
            let made = &index.prepared[row];
            let hay = format!("{}{}", made.folder.hay, made.file);
            let (name, lower, place, folders, vector) = (&made.name, &made.lower, &made.folder.where_, &made.folder.folders, &made.vector);
            let standardized = &index.vectors[row * VECTOR_LENGTH..(row + 1) * VECTOR_LENGTH];
            format!(
                "{:?} {:?} {name} {lower} {place} {hay} {folders:?} {vector:?} {standardized:?}",
                index.entries[row], index.roots[made.root]
            )
        };
        let all = format!("{:?} {:?} {:?} {:?} {:?}", index.roots, index.has_vector, index.weights, index.mean, index.scale);
        (0..index.size()).map(row).chain([all]).collect()
    }

    #[tokio::test]
    async fn an_index_made_again_from_the_one_before_is_the_index_made_afresh_preparing_only_what_changed() {
        let root = tempfile::tempdir().unwrap();
        let (samples, pack) = (root.path().join("Samples"), root.path().join("Samples").join("Pack"));
        std::fs::create_dir_all(&pack).unwrap();
        let (samples, pack) = (samples.to_string_lossy().into_owned(), pack.to_string_lossy().into_owned());
        let source = |path: &str, label: &str| Source { path: path.into(), label: label.into(), kind: SourceKind::Folder };
        let sources = vec![source(&samples, "Samples"), source(&pack, "Pack")];
        let first: Vec<SoundEntry> =
            (0..40).map(|i| sound(&format!("{}/Kicks/Kick {i}.wav", if i % 2 == 0 { &samples } else { &pack }), i as f32)).collect();
        let mut second = first.clone();
        // Measured again with other numbers, gone, and new; the rest as they were.
        second[2].vector = Some(pack_vector(&[9.; VECTOR_LENGTH]));
        second.remove(4);
        second.push(sound(&format!("{samples}/Snares/Snare.wav"), 3.));
        let before = SoundIndex::build(first.clone(), &sources).await;
        let buffers: HashMap<String, usize> =
            before.entries.iter().zip(&before.prepared).map(|(entry, made)| (entry.path.clone(), made.name.as_ptr() as usize)).collect();
        let again = SoundIndex::build_after(second.clone(), &sources, Some(before)).await;
        assert_eq!(rows(&again), rows(&SoundIndex::build(second.clone(), &sources).await));
        for (entry, made) in again.entries.iter().zip(&again.prepared) {
            let kept = buffers.get(&entry.path) == Some(&(made.name.as_ptr() as usize));
            assert_eq!(kept, entry.path != first[2].path && !entry.path.ends_with("Snare.wav"), "{}", entry.path);
        }
        // A source called something else now: what's under it is prepared again.
        let renamed = vec![source(&samples, "Samples"), source(&pack, "Pack 2")];
        let again = SoundIndex::build_after(second.clone(), &renamed, Some(again)).await;
        assert_eq!(rows(&again), rows(&SoundIndex::build(second.clone(), &renamed).await));
        assert!(again.prepared.iter().any(|made| made.folder.where_.starts_with("Pack 2 / ")));
        // One gone from the disk: what was under it is under the source around it.
        std::fs::remove_dir_all(&pack).unwrap();
        let again = SoundIndex::build_after(second.clone(), &renamed, Some(again)).await;
        assert_eq!(rows(&again), rows(&SoundIndex::build(second, &renamed).await));
        assert!(again.prepared.iter().all(|made| made.folder.where_.starts_with("Samples")));
    }

    /// A sound's place is held as its folder's part, shared by the folder's sounds, and its file's. A word is found in it
    /// exactly as in the one lowercased "label/relative path" it was: every piece of that string (across the separator
    /// between the parts too, and at either edge), with case folded as the whole was (a Greek final sigma, a dotted İ),
    /// separators repeated or mixed, and words it doesn't hold. Its folders and where it is are as they were.
    #[test]
    fn a_word_is_found_in_a_sounds_place_as_in_the_one_string_it_was() {
        let source = Source { path: "/L".into(), label: "Splice Ⅱ".into(), kind: SourceKind::Folder };
        let paths = [
            "/L/Drums/Kicks/Kick 1.wav",
            "/L/Drums/Kicks/Kick 3.wav",
            "/L/Drums//Kicks/KICK 2.WAV",
            "/L/Drums\\Snares\\Snare.wav",
            "/L/Drums/Mixed\\Hat/x.wav",
            "/L/Top.wav",
            "/L/ΟΔΟΣ/ΣΑΣ.wav",
            "/L/İstanbul/Ünal.AIF",
            "/L/a/b/c/d/e.wav",
            "/L/Drums/Kicks/",
            "/L/Drums\\Kicks/Kick 4.wav",
        ];
        let absent = ["kicks/kick 9", "snare/", "ΣΑΣ", "zz", "drums/kicks/kick 1.wav!", "splice ⅱ//"];
        let mut made = Folders::new();
        let mut kept = vec![];
        for path in paths {
            let entry = sound(path, 0.);
            let ours = prepared(&entry, &source, 0, &mut made);
            let relative = below(path, &source.path).unwrap_or(path);
            let one = format!("{}/{relative}", source.label).to_lowercase();
            assert_eq!(format!("{}{}", ours.folder.hay, ours.file), one, "{path}");
            assert!(ours.folder.hay.ends_with(['/', '\\']), "{path}");
            let starts: Vec<usize> = one.char_indices().map(|(at, _)| at).chain([one.len()]).collect();
            for (i, from) in starts.iter().enumerate() {
                for to in &starts[i..] {
                    let word = &one[*from..*to];
                    assert!(ours.hay_contains(word), "{path}: {word:?}");
                }
            }
            for word in absent {
                assert_eq!(ours.hay_contains(word), one.contains(word), "{path}: {word:?}");
            }
            let mut folders: Vec<_> = relative.split(['\\', '/']).map(str::to_owned).collect();
            folders.pop();
            let all = std::iter::once(source.label.clone()).chain(folders).collect::<Vec<_>>();
            assert_eq!(ours.folder.where_, all.join(" / "), "{path}");
            assert_eq!(ours.folder.folders, all.iter().map(|s| s.to_lowercase()).collect::<Vec<_>>(), "{path}");
            kept.push(ours);
        }
        // One folder's sounds share it; another folder has its own, even one that only its separators tell apart
        // (repeated, or of the other kind).
        assert!(Rc::ptr_eq(&kept[0].folder, &kept[1].folder));
        assert!(Rc::ptr_eq(&kept[0].folder, &kept[9].folder));
        assert!(!Rc::ptr_eq(&kept[0].folder, &kept[2].folder));
        assert!(!Rc::ptr_eq(&kept[0].folder, &kept[3].folder));
        assert!(!Rc::ptr_eq(&kept[0].folder, &kept[10].folder));
    }
}
