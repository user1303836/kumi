//! The composer's ways beyond typing: looking back through what was sent for some words (ctrl+r), the draft in the
//! producer's own editor (ctrl+g), and a draft put aside (ctrl+s).

use super::super::{
    editor::{Draft, EditorLayout},
    external_editor,
    width::{cell_width, text_width, truncate_left},
};
use super::drawing::st;
use super::*;
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;

/// The distinct matches in input history, newest first. Only edits to the query need to
/// scan the history again. A redraw during a long answer can reuse the preview as well.
#[derive(Default)]
pub(super) struct Search {
    typed: String,
    query: String,
    all: Vec<usize>,
    matches: Vec<usize>,
    pattern: Option<regex::Regex>,
    current: usize,
    preview: RefCell<Option<SearchPreview>>,
}

/// Up to four rows around the first occurrence, the cursor on the query row above them.
struct SearchPreview {
    width: i32,
    layout: EditorLayout,
    highlight: Vec<(usize, std::ops::Range<usize>)>,
    above: bool,
    below: bool,
}

impl SearchPreview {
    /// Bound layout to a few rows either side of the first match. History can hold a whole
    /// pasted log or a cleared draft much larger than a message Kumi would accept.
    fn new(width: i32, first: String, text: &str, mut hit: std::ops::Range<usize>) -> Self {
        let cells = width.max(1) as usize;
        let start = text[..hit.start].grapheme_indices(true).rev().nth(4 * cells).map_or(0, |(at, _)| at);
        let mut lines = vec![];
        let (mut line, mut used) = (start, 0);
        let mut at = 0;
        let mut end = text.len();
        for (offset, part) in text[start..].grapheme_indices(true) {
            let pos = start + offset;
            let size = cell_width(part);
            if part == "\n" || used + size > width {
                lines.push(line..pos);
                line = pos;
                used = 0;
            }
            if pos <= hit.start {
                at = lines.len();
            } else if lines.len() >= at + 4 {
                end = pos;
                break;
            }
            if part == "\n" {
                line = pos + 1;
            } else {
                // A search can start or end inside a joined character. Light the whole cell.
                if pos < hit.end && pos + part.len() > hit.start {
                    hit.start = hit.start.min(pos);
                    hit.end = hit.end.max(pos + part.len());
                }
                used += size;
            }
        }
        if line < end {
            lines.push(line..end);
        }
        let from = at.saturating_sub(1).min(lines.len().saturating_sub(4));
        let above = from > 0 || start > 0;
        let below = lines.len() > from + 4 || end < text.len();
        let mut highlight = vec![];
        let mut layout = EditorLayout { cursor_row: 0, cursor_column: text_width(&first), rows: vec![first] };
        for range in lines.into_iter().skip(from).take(4) {
            let (begin, stop) = (hit.start.max(range.start), hit.end.min(range.end));
            if begin < stop {
                highlight.push((layout.rows.len(), begin - range.start..stop - range.start));
            }
            layout.rows.push(text[range].into());
        }
        Self { width, layout, highlight, above, below }
    }
}

impl Search {
    /// Newer occurrences of identical requests stand in for older copies.
    fn new(entries: &[String]) -> Self {
        let mut seen = std::collections::HashSet::new();
        let all: Vec<_> = (0..entries.len()).rev().filter(|&at| seen.insert(entries[at].as_str())).collect();
        Search { matches: all.clone(), all, ..Default::default() }
    }

    fn refresh(&mut self, entries: &[String], secrets: &[String]) {
        let query = clean_query(&mut self.typed, secrets);
        if !query.starts_with(&self.query) {
            self.matches.clone_from(&self.all);
        }
        // A literal, case-insensitive search gives us byte ranges in the original text without
        // allocating a lowercase copy of every draft. An oversized paste can still match literally.
        self.pattern = if query.is_empty() || query.len() > 4096 {
            None
        } else {
            regex::RegexBuilder::new(&regex::escape(&query)).case_insensitive(true).build().ok()
        };
        let pattern = &self.pattern;
        self.matches.retain(|&i| {
            entries.get(i).is_some_and(|text| pattern.as_ref().map_or_else(|| text.contains(&query), |pat| pat.is_match(text)))
        });
        self.query = query;
        self.current = 0;
        self.preview.take();
    }

    fn occurrence(&self, text: &str) -> Option<std::ops::Range<usize>> {
        match &self.pattern {
            Some(pattern) => pattern.find(text).map(|hit| hit.range()),
            None => text.find(&self.query).map(|at| at..at + self.query.len()),
        }
    }

    fn found(&self) -> Option<usize> {
        self.matches.get(self.current).copied()
    }

    fn step(&mut self, older: bool) -> bool {
        if self.matches.is_empty() {
            return false;
        }
        let next = if older { (self.current + 1).min(self.matches.len() - 1) } else { self.current.saturating_sub(1) };
        if next != self.current {
            self.current = next;
            self.preview.take();
        }
        true
    }

    fn count(&self, width: i32) -> String {
        let total = self.matches.len();
        if total == 0 {
            String::new()
        } else if width < 32 {
            format!("{}/{total}", self.current + 1)
        } else {
            format!("{} of {total}", self.current + 1)
        }
    }
}

/// ctrl+s: the draft put aside, with its undo steps and the files that were to go with it.
pub(super) struct Stash {
    draft: Draft,
    attachments: Vec<Attachment>,
    pinned: Option<Pin>,
}

const LOOKING: &str = "search: ";
pub(super) const STASH_HINT: &[(&[&str], &str)] = &[(&["composer.stash"], "brings back what you put aside")];

/// An editor that closes sooner than this, leaving the draft unchanged, likely opened a window and didn't wait for it.
const AT_ONCE: Duration = Duration::from_secs(1);

impl State {
    /// Leave the history preview. Once edited, the visible message is the draft.
    pub(super) fn finish_recall(&mut self) {
        if let Some((_, draft)) = self.recall.take() {
            if !self.editor.has_edits() {
                self.editor.restore(draft);
            }
        }
    }
}

impl TuiApp {
    /// What was sent, oldest first, for `look` to go through without copying it.
    fn with_sent<T>(&self, look: impl FnOnce(&[String]) -> T) -> T {
        match &self.0.options.history {
            Some(history) => look(history.borrow().entries()),
            None => look(&[]),
        }
    }

    pub(super) fn searching(&self) -> bool {
        self.0.state.borrow().search.is_some()
    }

    /// ctrl+r: starts looking back through what was sent, newest first; while looking, the next earlier message with the
    /// words typed. The draft stays as it is until a message found is used.
    pub(super) fn search_back(&self) {
        if self.0.voice.as_ref().is_some_and(|voice| voice.active()) {
            self.toast("Finish dictation before searching history", NoticeTone::Info);
            return;
        }
        let state = &mut *self.0.state.borrow_mut();
        if let Some(search) = &mut state.search {
            search.step(true);
        } else {
            state.search = Some(self.with_sent(Search::new));
        }
    }

    /// With no match the arrows keep their normal meaning in the draft or its command menu.
    pub(super) fn step_search(&self, older: bool) -> bool {
        self.0.state.borrow_mut().search.as_mut().is_some_and(|search| search.step(older))
    }

    fn edit_search(&self, edit: impl FnOnce(&mut String)) {
        let state = &mut *self.0.state.borrow_mut();
        if let Some(search) = &mut state.search {
            edit(&mut search.typed);
            self.with_sent(|sent| search.refresh(sent, &state.secrets));
        }
    }

    pub(super) fn search_type(&self, text: &str) {
        self.edit_search(|query| query.push_str(text));
    }

    pub(super) fn search_erase(&self, all: bool) {
        self.edit_search(|query| {
            if all {
                query.clear();
            } else if let Some((at, _)) = query.grapheme_indices(true).next_back() {
                query.truncate(at);
            }
        });
    }

    /// Stops looking. `take`: the message found goes into the box, one step ctrl+- takes back; else the draft stays.
    pub(super) fn search_end(&self, take: bool) {
        let state = &mut *self.0.state.borrow_mut();
        let Some(search) = state.search.take() else { return };
        if let Some(found) = search.found().filter(|_| take).and_then(|at| self.with_sent(|sent| sent.get(at).cloned())) {
            state.finish_recall();
            // A message sent with chips this run goes in with them.
            match state.sent_words.iter().rev().find(|(kept, _)| *kept == found).map(|(_, words)| words.clone()) {
                Some(words) => state.editor.set_composed(&words),
                None => state.editor.set(&found),
            }
            state.menu_dismissed = true;
        }
    }

    /// The box's rows: the draft's, or, while looking, what's looked for (the cursor at its end, where an input method
    /// opens) and the message found.
    pub(super) fn composer_layout(&self, width: i32) -> EditorLayout {
        let state = self.0.state.borrow();
        let Some(search) = &state.search else {
            return state.editor.layout(width);
        };
        if let Some(preview) = search.preview.borrow().as_ref().filter(|preview| preview.width == width) {
            return preview.layout.clone();
        }
        // Leave a cell for the input method just after the end of the query.
        let count = search.count(width);
        let room = width - text_width(LOOKING) - text_width(&count) - 1;
        let query = truncate_left(&search.query.replace(['\n', '\t'], " "), room);
        let first = format!("{LOOKING}{query}");
        let preview = self.with_sent(|sent| {
            let Some(found) = search.found().and_then(|at| sent.get(at)) else {
                let none = if search.query.is_empty() { "Nothing sent yet" } else { "Nothing sent has these words" };
                return SearchPreview::new(width, first, none, 0..0);
            };
            // Prefer the saved chip. When the query is inside it, show the matching lines of the
            // cleaned history instead. Taking the result will still recover the whole chip.
            if let Some((_, words)) = state.sent_words.iter().rev().find(|(kept, _)| kept == found) {
                let labels = words.labels();
                if let Some(hit) = search.occurrence(&labels) {
                    return SearchPreview::new(width, first, &labels, hit);
                }
            }
            SearchPreview::new(width, first, found, search.occurrence(found).unwrap_or_default())
        });
        let layout = preview.layout.clone();
        search.preview.replace(Some(preview));
        layout
    }

    /// The result count stays on the query row, leaving the cursor next to the words being typed.
    pub(super) fn draw_search(&self, screen: &mut Screen, x: i32, y: i32, rows: &[String], box_: Rect) {
        let state = self.0.state.borrow();
        let Some(search) = &state.search else { return };
        let count = search.count(box_.width - 1);
        let preview = search.preview.borrow();
        for (index, row) in rows.iter().enumerate() {
            let y = y + index as i32;
            if index == 0 {
                screen.put_in(x, y, LOOKING, &st::DIM, box_);
                screen.put_in(x + text_width(LOOKING), y, row.strip_prefix(LOOKING).unwrap_or(row), &st::BRIGHT, box_);
                screen.put_in(x + box_.width - text_width(&count) - 1, y, &count, &st::FAINT, box_);
            } else {
                screen.put_in(x, y, row, if search.found().is_some() { &st::TEXT } else { &st::FAINT }, box_);
                let Some(preview) = &*preview else { continue };
                if index == 1 && preview.above {
                    screen.put(x - 1, y, "↑", &st::FAINT);
                }
                if index == 4 && preview.below {
                    screen.put(x - 1, y, "↓", &st::FAINT);
                }
                for (_, range) in preview.highlight.iter().filter(|(at, _)| *at == index) {
                    let left = x + text_width(&row[..range.start]);
                    screen.put_in(left, y, &row[range.clone()], &st::ACCENT, box_);
                }
            }
        }
    }

    pub(super) fn search_hint(&self, width: i32) -> String {
        let browse = &["search.older", "search.newer"][..];
        let full = self.keys_hint(&[
            (browse, "browse"),
            (&["search.back"], "older"),
            (&["search.take"], "uses it"),
            (&["search.cancel"], "goes back"),
        ]);
        if text_width(&full) <= width {
            return full;
        }
        let short = self.keys_hint(&[(browse, "browse"), (&["search.take"], "use"), (&["search.cancel"], "back")]);
        if text_width(&short) <= width {
            short
        } else {
            self.keys_hint(&[(browse, "move"), (&["search.cancel"], "back")])
        }
    }

    /// ctrl+g: the draft in the producer's own editor, on a private file that goes once it's read back. The terminal is
    /// lent to the editor meanwhile. What it saved comes back as the draft, one step ctrl+- takes back.
    pub(super) fn edit_draft(&self) {
        let Some(editor) = self.0.options.editor.clone() else {
            self.notice(
                &self.key_words(
                    "composer.editor",
                    "Set VISUAL or EDITOR to your editor (export EDITOR=nano, say), and {} opens the draft in it.",
                    "Set VISUAL or EDITOR to your editor (export EDITOR=nano, say).",
                ),
                NoticeTone::Info,
            );
            return;
        };
        // The editor gets each chip's whole paste.
        let draft = self.0.state.borrow().editor.expanded();
        let file = tempfile::Builder::new().prefix("kumi-draft-").suffix(".md").tempfile().and_then(|file| {
            std::fs::write(file.path(), &draft)?;
            Ok(file)
        });
        let file = match file {
            Ok(file) => file,
            Err(error) => {
                self.notice(&format!("Kumi couldn't make a file for the draft: {error}"), NoticeTone::Warn);
                return;
            }
        };
        self.task(move |app| async move {
            let path = file.path().to_path_buf();
            let run = app.0.options.run_editor.clone();
            let started = Instant::now();
            let closed = app
                .0
                .tty
                .hand_over(async {
                    match run {
                        Some(run) => run(path.clone()).await,
                        None => external_editor::run(&editor, &path).await.map(|status| status.code().unwrap_or(-1)),
                    }
                })
                .await;
            let at_once = started.elapsed() < AT_ONCE;
            let saved = std::fs::read_to_string(&path);
            drop(file);
            app.taken_back();
            match (closed, saved) {
                (Ok(0), Ok(saved)) if at_once && saved == draft => app.notice(
                    &format!("{editor} closed at once, so the draft is as it was. An editor that opens a window needs to wait for it: code --wait, say."),
                    NoticeTone::Info,
                ),
                (Ok(0), Ok(saved)) => {
                    // An editor ends a file with a new line; the draft didn't have one.
                    let saved = saved.strip_suffix('\n').map(|text| text.strip_suffix('\r').unwrap_or(text)).unwrap_or(&saved);
                    let named = {
                        let state = &mut *app.0.state.borrow_mut();
                        let named = !state.editor.references().is_empty();
                        state.finish_recall();
                        state.editor.set(&sanitize_text(saved, &[]));
                        state.menu_dismissed = true;
                        named
                    };
                    // What the draft named with @ went to the editor as words, and comes back so.
                    if named {
                        app.notice("What you named with @ came back from the editor as words: name it again with @ to send it exactly.", NoticeTone::Info);
                    }
                }
                (Ok(0), Err(error)) => app.notice(&format!("Kumi couldn't read the draft back: {error}"), NoticeTone::Warn),
                // The shell's words for a command it can't find, or can't run.
                (Ok(127 | 126), _) => app.notice(
                    &format!("Kumi couldn't run {editor}. Set VISUAL or EDITOR to an editor this computer has (export EDITOR=nano, say)."),
                    NoticeTone::Warn,
                ),
                (Ok(_), _) => app.notice(&format!("{editor} ended with an error, so the draft is as it was."), NoticeTone::Info),
                (Err(error), _) => app.notice(&format!("Kumi couldn't open {editor}: {error}"), NoticeTone::Warn),
            }
            app.0.scheduler.request();
            Ok(())
        });
    }

    /// Taken back from the producer's editor: all of the screen is drawn again. Pictures go up again too, as a terminal
    /// may drop them with the screen they were on: those up are taken down, and what's shown is uploaded afresh.
    pub(super) fn taken_back(&self) {
        self.redraw_pictures();
        self.0.renderer.borrow_mut().invalidate();
        self.0.state.borrow_mut().status_sent = None;
    }

    /// ctrl+s: puts the draft aside with its files, or, in an empty box, brings back what was put aside. When there's
    /// both, they change places, so nothing is lost. Looking back through what was sent ends first, as ↓ would end it.
    pub(super) fn stash(&self) {
        let state = &mut *self.0.state.borrow_mut();
        state.finish_recall();
        let empty = state.editor.is_empty() && state.attachments.is_empty();
        let put = (!empty).then(|| Stash {
            draft: state.editor.show(""),
            attachments: std::mem::take(&mut state.attachments),
            pinned: state.pinned.clone(),
        });
        if let Some(Stash { draft, attachments, pinned }) = state.stash.take() {
            state.editor.restore(draft);
            state.attachments = attachments;
            state.pinned = pinned;
        }
        state.stash = put;
        state.menu_dismissed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrapped_match_lights_whole_characters_without_laying_out_the_entire_log() {
        let mut text = "track ok\n".repeat(2000);
        text.push_str("ab音e\u{301}cho\n");
        text.push_str(&"track ok\n".repeat(2000));
        let at = text.find("音e").unwrap();
        // "音" occupies the last two cells, "e" is at the start of the next row with an accent.
        let p = SearchPreview::new(4, String::new(), &text, at..at + "音e".len());
        let lit: String = p.highlight.iter().map(|(row, range)| &p.layout.rows[*row][range.clone()]).collect();
        assert_eq!(lit, "音e\u{301}");
        assert!(p.above && p.below);
        assert_eq!(p.layout.rows.len(), 5);
    }
}
