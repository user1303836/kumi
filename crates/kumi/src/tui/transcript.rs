//! Conversation rows and timed repeated-step folding.
use super::{
    activity::{activity_of, blend, blend_steps, Activity},
    markdown::{render_markdown, render_markdown_with, MarkdownCache, MarkdownRow},
    style::{palette, theme, Rgb, Style},
    width::text_width,
    wrap::{wrap_carried, Carry, Span},
};
use kumi_common::js::number;
use kumi_media::audio::BANDS;
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Deref,
    rc::Rc,
};
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub id: String,
    /// Byte offset in the answer's sanitized words when this step started. A conversation kept as words
    /// alone has no such timing, so its steps stay together after the words.
    #[serde(skip)]
    pub after: Option<usize>,
    pub tool: Option<String>,
    pub label: String,
    pub state: StepState,
    pub ms: Option<f64>,
    pub doing: Option<String>,
    pub started_at: Option<f64>,
    pub ended_at: Option<f64>,
    pub folded: Option<f64>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepState {
    Running,
    #[default]
    Done,
    Error,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryKind {
    Note,
    Technique,
    Recipe,
    Lesson,
}
impl MemoryKind {
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Note => "✎",
            Self::Technique => "◆",
            Self::Recipe => "↻",
            Self::Lesson => "✦",
        }
    }
    pub fn color(self) -> Rgb {
        match self {
            Self::Note => palette::NOTE,
            Self::Technique => palette::TECHNIQUE,
            Self::Recipe => palette::RECIPE,
            Self::Lesson => palette::LESSON,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Comparison {
    pub reference: String,
    pub summary: String,
    pub differences: Vec<f64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Best {
    pub label: String,
    pub score: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Take {
    pub label: String,
    pub score: Option<f64>,
    pub silent: Option<bool>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Frame {
    pub at: f64,
    pub zoom: Option<String>,
    pub thumb: Picture,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sound {
    pub from: f64,
    pub to: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WebLine {
    pub lead: String,
    pub title: String,
    pub detail: String,
}
/// What the model is thinking, while it thinks: its reasoning's headline, and since when (perf time).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thinking {
    pub headline: String,
    pub since: f64,
}
/// The headline of a reasoning summary so far: the latest title the model gave it (a line all in bold, or a heading, as
/// each part of a summary begins), else its last line that says anything; without its Markdown. Empty while it has
/// said nothing.
pub fn headline(reasoning: &str) -> String {
    let lines: Vec<&str> = reasoning.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let titled = |line: &&&str| line.starts_with('#') || (line.len() > 4 && line.starts_with("**") && line.ends_with("**"));
    let Some(line) = lines.iter().rev().find(titled).or(lines.last()) else { return String::new() };
    // A heading's marks, and a list's or a quote's when a space follows: a minus sign before a number stays.
    let mut line = *line;
    loop {
        let marked = line.strip_prefix(['-', '*', '+', '>']).filter(|rest| rest.starts_with(' '));
        match marked.or_else(|| line.starts_with('#').then(|| line.trim_start_matches('#'))) {
            Some(rest) => line = rest.trim_start(),
            None => break,
        }
    }
    let plain = line.replace("**", "").replace("__", "").replace('`', "");
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnswerStatus {
    Running,
    Done,
    Stopped,
    Failed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoticeTone {
    Info,
    Warn,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Entry {
    User {
        text: String,
    },
    Assistant {
        text: String,
        steps: Vec<Step>,
        status: AnswerStatus,
        #[serde(rename = "elapsedMs")]
        elapsed_ms: Option<f64>,
        #[serde(rename = "startedAt")]
        started_at: Option<f64>,
        /// While the model thinks between steps: the headline of its reasoning, on a row of its own as a step's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thinking: Option<Thinking>,
        /// Once it's done: its time, its changes and what it cost, on a quiet line under it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        footer: Option<String>,
    },
    Notice {
        text: String,
        tone: NoticeTone,
    },
    Divider {
        text: String,
    },
    Memory {
        what: MemoryKind,
        text: String,
    },
    Heard {
        file: String,
        summary: String,
        bands: Vec<f64>,
        compared: Option<Comparison>,
    },
    Auditioned {
        round: f64,
        best: Option<Best>,
        previous: Option<f64>,
        takes: Vec<Take>,
        gaps: Vec<String>,
    },
    /// A round of a judged run: its head line, then what moved, the verdict and what's next.
    Judged {
        lines: Vec<String>,
        kept: Option<bool>,
        met: bool,
    },
    Watched {
        title: String,
        channel: Option<String>,
        duration: Option<f64>,
        from: f64,
        to: f64,
        chapters: Vec<String>,
        words: String,
        frames: Vec<Frame>,
        sound: Option<Sound>,
        notes: Vec<String>,
        pictures: bool,
    },
    Web {
        lines: Vec<WebLine>,
    },
    /// What's new in Kumi: a heading, a few notes and where the rest are. The producer's only.
    News {
        title: String,
        items: Vec<String>,
        footer: Option<String>,
    },
    /// A background job that ended: its head line ("Job 2 · Burial vocal chops · 5 steps, 3 sources") and its report's
    /// first line, or why it didn't finish.
    Job {
        done: bool,
        head: String,
        line: Option<String>,
    },
}
#[derive(Clone, Debug)]
pub struct Band {
    pub bg: Rgb,
    pub width: i32,
}
#[derive(Clone, Debug)]
pub enum LiveRow {
    Step { activity: Activity, since: f64, label: String, doing: Option<String> },
    Header { label: String, since: Option<f64> },
}
#[derive(Clone, Debug, Default)]
pub struct Row {
    /// Shared: a frame's rows, an answer's kept Markdown among them, are made without copying their words.
    pub spans: Rc<[Span]>,
    pub band: Option<Band>,
    pub trailing: Option<Span>,
    pub live: Option<LiveRow>,
    /// How the row carries on the one above, where wrapping broke a line: copying joins them.
    pub carry: Option<Carry>,
}
thread_local! {static STYLES:RefCell<HashMap<Rgb,Rc<Style>>>=RefCell::new(HashMap::new());}
fn style(color: Rgb) -> Rc<Style> {
    STYLES.with(|styles| styles.borrow_mut().entry(color).or_insert_with(|| Rc::new(Style::fg(color))).clone())
}
fn span(text: impl Into<String>, color: Rgb) -> Span {
    Span::new(text, &style(color))
}
fn row(spans: Vec<Span>) -> Row {
    Row { spans: spans.into(), ..Default::default() }
}
fn wrapped(spans: &[Span], width: i32) -> Vec<Row> {
    wrap_carried(spans, width).into_iter().map(|(spans, carry)| Row { spans: spans.into(), carry, ..Default::default() }).collect()
}
/// Text wrapped to `width` after a lead of two cells: `first` on the first row, two spaces in `rest` on the rows that
/// carry it on.
fn led(spans: &[Span], width: i32, first: Span, rest: Rgb) -> impl Iterator<Item = Row> {
    wrap_carried(spans, (width - 2).max(1)).into_iter().enumerate().map(move |(index, (mut spans, carry))| {
        spans.insert(0, if index == 0 { first.clone() } else { span("  ", rest) });
        Row { spans: spans.into(), carry: carry.map(|carry| Carry { lead: 2, ..carry }), ..Default::default() }
    })
}
pub(super) fn seconds(ms: f64) -> String {
    format!("{}s", number::to_fixed(ms / 1000., 1))
}
pub const FOLD_AFTER_MS: f64 = 3000.;
const FOLD_FADE_MS: f64 = 220.;
fn fold_span(extra: usize) -> f64 {
    FOLD_FADE_MS + extra as f64 * 70f64.min(380. / extra.max(1) as f64)
}
fn alike(a: &Step, b: &Step) -> bool {
    a.after == b.after && a.label == b.label && a.state == b.state && a.state != StepState::Running
}

/// A model can speak before a group of calls and again after them. Keep those breaks in the conversation
/// and in terminal scrollback, even if the provider doesn't put a newline between its replies.
pub(super) fn rounds<'a>(text: &'a str, steps: &'a [Step]) -> impl Iterator<Item = (&'a str, &'a [Step])> {
    let mut start = 0;
    steps.chunk_by(|a, b| a.after == b.after).chain([&[][..]]).map(move |group| {
        let end = group.first().and_then(|step| step.after).unwrap_or(text.len());
        let words = &text[start..end];
        start = end;
        (words, group)
    })
}

pub fn fold_steps(steps: &mut [Step], now: f64) -> bool {
    let mut changed = false;
    let mut start = 0;
    while start < steps.len() {
        let mut end = start + 1;
        while end < steps.len() && alike(&steps[start], &steps[end]) {
            end += 1;
        }
        let waiting: Vec<usize> = (start + 1..end).filter(|i| steps[*i].folded.is_none()).collect();
        if !waiting.is_empty() {
            let due = std::iter::once(start)
                .chain(waiting.iter().copied())
                .map(|i| steps[i].ended_at.unwrap_or(f64::NEG_INFINITY))
                .fold(f64::NEG_INFINITY, f64::max)
                + FOLD_AFTER_MS;
            if now >= due {
                let folded = if due.is_finite() { due } else { now - fold_span(waiting.len()) - 1. };
                for i in waiting {
                    steps[i].folded = Some(folded);
                }
                changed = true;
            }
        }
        start = end;
    }
    changed
}
pub fn steps_change_at(steps: &[Step], now: f64) -> Option<f64> {
    let mut soonest: Option<f64> = None;
    let mut consider = |at: f64| soonest = Some(soonest.map_or(at, |s| s.min(at)));
    let mut start = 0;
    while start < steps.len() {
        let mut end = start + 1;
        while end < steps.len() && alike(&steps[start], &steps[end]) {
            end += 1;
        }
        let members = &steps[start + 1..end];
        let waiting: Vec<_> = members.iter().filter(|step| step.folded.is_none()).collect();
        if !waiting.is_empty() {
            consider(now.max(
                std::iter::once(&steps[start]).chain(waiting).map(|step| step.ended_at.unwrap_or(0.)).fold(f64::NEG_INFINITY, f64::max)
                    + FOLD_AFTER_MS,
            ));
        }
        for step in members {
            if step.folded.is_some_and(|at| now < at + fold_span(members.len()) + 1.) {
                consider(now);
            }
        }
        start = end;
    }
    soonest
}
fn step_row(step: &Step, fade: f64, folded: Option<(usize, f64)>) -> Row {
    let faded = |text: String, color: Rgb| {
        if fade > 0. {
            Span::styled(text, Style::fg(blend_steps(color, palette::GROUND, fade, 5)))
        } else {
            span(text, color)
        }
    };
    let (glyph, color) = if step.state == StepState::Error { ("×", palette::ERROR) } else { ("✓", palette::ACCENT) };
    let mut spans = vec![span("│ ", palette::RULE), faded(glyph.into(), color), faded(format!(" {}", step.label), palette::DIM)];
    if let Some((count, _)) = folded {
        spans.push(span(format!(" ×{count}"), palette::FAINT));
    }
    Row {
        spans: spans.into(),
        trailing: step.ms.map(|ms| faded(seconds(folded.map_or(ms, |(_, ms)| ms)), palette::FAINT)),
        ..Default::default()
    }
}
fn step_rows(steps: &[Step], now: f64) -> Vec<Row> {
    let mut rows = vec![];
    let mut start = 0;
    while start < steps.len() {
        let first = &steps[start];
        if first.state == StepState::Running {
            let label = doing_label(first.tool.as_deref(), &first.label);
            rows.push(Row {
                spans: vec![span("│ ", palette::RULE), span(" ", palette::ACCENT), span(format!(" {label}"), palette::DIM)].into(),
                live: Some(LiveRow::Step {
                    activity: activity_of(first.tool.as_deref()),
                    since: first.started_at.unwrap_or(now),
                    label,
                    doing: first.doing.clone().filter(|s| !s.is_empty()),
                }),
                ..Default::default()
            });
            start += 1;
            continue;
        }
        let mut end = start + 1;
        while end < steps.len() && alike(first, &steps[end]) {
            end += 1;
        }
        let members = &steps[start + 1..end];
        let duration = fold_span(members.len());
        let mut fading = vec![];
        let mut gone = 0;
        let mut gone_ms = 0.;
        for (index, step) in members.iter().enumerate() {
            if let Some(folded) = step.folded {
                let into = now - folded;
                let leaves = FOLD_FADE_MS + (members.len() - 1 - index) as f64 * ((duration - FOLD_FADE_MS) / members.len().max(1) as f64);
                if into >= leaves {
                    gone += 1;
                    gone_ms += step.ms.unwrap_or(0.);
                } else {
                    fading.push((step, (into / FOLD_FADE_MS).clamp(0., 1.)));
                }
            } else {
                fading.push((step, 0.));
            }
        }
        rows.push(step_row(first, 0., (gone > 0).then_some((gone + 1, first.ms.unwrap_or(0.) + gone_ms))));
        for (step, fade) in fading {
            rows.push(step_row(step, fade, None));
        }
        start = end;
    }
    rows
}
pub fn entry_rows(entry: &Entry, width: i32, now: f64) -> Vec<Row> {
    entry_rows_with(entry, width, now, &mut MarkdownCache::default())
}

/// `entry_rows`, with an answer's Markdown kept in `markdown` between calls, so a streaming answer renders only its
/// last line again.
pub fn entry_rows_with(entry: &Entry, width: i32, now: f64, markdown: &mut MarkdownCache) -> Vec<Row> {
    entry_rows_cached(entry, width, now, markdown, &mut HashMap::new())
}

/// The text of an earlier update no longer changes. Keep its rows by byte range until the answer finishes.
type Updates = HashMap<(usize, usize), Vec<MarkdownRow>>;

fn entry_rows_cached(entry: &Entry, width: i32, now: f64, markdown: &mut MarkdownCache, updates: &mut Updates) -> Vec<Row> {
    let inner = width.max(1);
    match entry {
        Entry::User { text } => {
            let lines = wrap_carried(&[span(text, palette::BRIGHT)], inner);
            let band =
                lines.iter().map(|(line, _)| text_width(&line.iter().map(|s| s.text.as_str()).collect::<String>())).max().unwrap_or(0) + 2;
            lines
                .into_iter()
                .map(|(spans, carry)| Row {
                    spans: spans.into(),
                    band: Some(Band { bg: palette::RAISED, width: band }),
                    carry,
                    ..Default::default()
                })
                .collect()
        }
        Entry::Notice { text, tone } => {
            wrapped(&[span(text, if *tone == NoticeTone::Warn { palette::WARN } else { palette::FAINT })], inner)
        }
        Entry::Memory { what, text } => {
            led(&[span(text, palette::DIM)], inner, span(format!("{} ", what.glyph()), what.color()), palette::DIM).collect()
        }
        Entry::News { title, items, footer } => {
            let mut rows = wrapped(
                &[
                    span("── ", palette::RULE),
                    span(title, palette::TEXT),
                    span(format!(" {}", "─".repeat((inner - text_width(title) - 4).max(2) as usize)), palette::RULE),
                ],
                inner,
            );
            for item in items {
                rows.extend(led(&[span(item, palette::DIM)], inner, span("· ", palette::FAINT), palette::FAINT));
            }
            if let Some(footer) = footer {
                rows.extend(wrapped(&[span(footer, palette::FAINT)], inner));
            }
            rows
        }
        Entry::Job { done, head, line } => {
            let mark = if *done { span("✓ ", palette::ACCENT) } else { span("✗ ", palette::WARN) };
            let mut rows: Vec<Row> = led(&[span(head, palette::TEXT)], inner, mark, palette::DIM).collect();
            if let Some(line) = line.as_ref().filter(|line| !line.is_empty()) {
                rows.extend(led(&[span(line, palette::DIM)], inner, span("  ", palette::DIM), palette::DIM));
            }
            rows
        }
        Entry::Divider { text } => wrapped(
            &[
                span("── ", palette::RULE),
                span(text, palette::DIM),
                span(format!(" {}", "─".repeat((inner - text_width(text) - 4).max(2) as usize)), palette::RULE),
            ],
            inner,
        ),
        Entry::Heard { file, summary, bands, compared } => heard_rows(file, summary, bands, compared.as_ref(), inner),
        Entry::Auditioned { round, best, previous, takes, gaps } => auditioned_rows(*round, best.as_ref(), *previous, takes, gaps, inner),
        Entry::Judged { lines, kept, met } => lines
            .iter()
            .enumerate()
            .flat_map(|(index, line)| {
                let color = match (index, kept, met) {
                    (0, Some(false), _) => palette::WARN,
                    (0, _, _) => palette::ACCENT,
                    (_, _, true) if line.contains("within tolerance") => palette::ACCENT,
                    _ if line.trim_start().starts_with("reverted") => palette::WARN,
                    _ => palette::DIM,
                };
                wrapped(&[span(line, color)], inner)
            })
            .collect(),
        Entry::Watched { .. } => watched_rows(entry, inner),
        Entry::Web { lines } => lines
            .iter()
            .flat_map(|line| {
                let mut spans = vec![span(format!("{} ", line.lead), palette::DIM), span(&line.title, palette::TEXT)];
                if !line.detail.is_empty() {
                    spans.push(span(format!(" · {}", line.detail), palette::FAINT));
                }
                wrapped(&spans, inner)
            })
            .collect(),
        Entry::Assistant { text, steps, status, elapsed_ms, started_at, thinking, footer } => {
            let mut rows = vec![];
            // Keep the latest words at the bottom, where the conversation follows them, even after a long
            // stretch of tools. Only the last reply is still streaming and needs its Markdown cache.
            let thinking = thinking
                .as_ref()
                .filter(|_| *status == AnswerStatus::Running && !steps.iter().any(|step| step.state == StepState::Running));
            let mut header = true;
            for (words, calls) in rounds(text, steps) {
                if !words.trim().is_empty() {
                    if !rows.is_empty() {
                        rows.push(Row::default());
                    }
                    let reply = words.trim_matches('\n');
                    let rendered = match calls.first().and_then(|step| step.after) {
                        Some(end) => updates
                            .entry((end, words.len()))
                            .or_insert_with(|| render_markdown(reply, inner, &style(palette::TEXT)))
                            .clone(),
                        None => render_markdown_with(reply, inner, &style(palette::TEXT), markdown, *status == AnswerStatus::Running),
                    };
                    for r in rendered {
                        rows.push(Row {
                            spans: r.spans,
                            band: r.bg.map(|bg| Band { bg, width: inner + 2 }),
                            carry: r.carry,
                            ..Default::default()
                        });
                    }
                }
                if calls.is_empty() && thinking.is_none() {
                    break;
                }
                if !words.is_empty() && !rows.is_empty() {
                    rows.push(Row::default());
                }
                if header {
                    header = false;
                    if *status == AnswerStatus::Running {
                        rows.push(Row {
                            spans: vec![span("▾ ", palette::FAINT), span("working", palette::DIM)].into(),
                            live: Some(LiveRow::Header { label: "working".into(), since: *started_at }),
                            ..Default::default()
                        });
                    } else {
                        let mut spans = vec![
                            span("▾ ", palette::FAINT),
                            span(format!("{} {}", steps.len(), if steps.len() == 1 { "step" } else { "steps" }), palette::DIM),
                        ];
                        // (the answer's own line under it says its time, when it has one)
                        if let Some(ms) = elapsed_ms.filter(|_| footer.is_none() || *status != AnswerStatus::Done) {
                            spans.push(span(format!(" · {}", seconds(ms)), palette::FAINT));
                        }
                        rows.push(row(spans));
                    }
                }
                rows.extend(step_rows(calls, now));
            }
            if let Some(thinking) = thinking {
                rows.push(Row {
                    spans: vec![
                        span("│ ", palette::RULE),
                        span(" ", palette::ACCENT),
                        span(format!(" {}", thinking.headline), palette::DIM),
                    ]
                    .into(),
                    live: Some(LiveRow::Step {
                        activity: Activity::Think,
                        since: thinking.since,
                        label: thinking.headline.clone(),
                        doing: None,
                    }),
                    ..Default::default()
                });
            }
            if *status == AnswerStatus::Stopped {
                rows.push(row(vec![span("stopped", palette::FAINT)]));
            }
            if *status == AnswerStatus::Failed && text.is_empty() {
                rows.push(row(vec![span("Kumi couldn't answer that; see the note below.", palette::FAINT)]));
            }
            if let Some(footer) = footer.as_ref().filter(|_| *status == AnswerStatus::Done) {
                rows.push(row(vec![span(footer, palette::FAINT)]));
            }
            rows
        }
    }
}
const BAND_LABELS: [&str; 10] = ["sub", "bass", "u.bas", "l.mid", "mids", "u.mid", "pres", "bite", "brill", "air"];
fn pad(text: &str, cells: usize) -> String {
    let mut units: Vec<_> = text.encode_utf16().collect();
    units.resize(cells, 32);
    units.truncate(cells);
    String::from_utf16_lossy(&units)
}
/// A file heard (its title, then its spectrum: `analyzer_rows`), or one compared with a reference (its title, then
/// each band's difference over the band's name).
fn heard_rows(file: &str, summary: &str, bands: &[f64], compared: Option<&Comparison>, width: i32) -> Vec<Row> {
    let Some(c) = compared else {
        let mut rows = wrapped(&[span(format!("Heard {file} · {summary}"), palette::DIM)], width);
        rows.extend(analyzer_rows(bands, width));
        return rows;
    };
    let cell = if width >= 60 { 6 } else { 5 };
    let fits = (width / cell).clamp(1, 10) as usize;
    let mut rows = wrapped(&[span(format!("Heard {file} against {}, loudness matched", c.reference), palette::DIM)], width);
    rows.push(row(c
        .differences
        .iter()
        .take(fits)
        .map(|value| {
            span(
                pad(
                    &format!(
                        "{}{}",
                        if *value > 0. {
                            "+"
                        } else if *value < 0. {
                            "−"
                        } else {
                            " "
                        },
                        number::to_fixed(value.abs(), 1)
                    ),
                    cell as usize,
                ),
                if value.abs() >= 1.5 {
                    if *value > 0. {
                        palette::WARN
                    } else {
                        palette::ACCENT
                    }
                } else {
                    palette::FAINT
                },
            )
        })
        .collect()));
    rows.push(row(BAND_LABELS.iter().take(fits).map(|label| span(pad(label, cell as usize), palette::FAINT)).collect()));
    rows
}
/// The analyzer's rows.
const ANALYZER_ROWS: usize = 5;
/// The dB a row spans.
const ANALYZER_STEP: f64 = 5.;
/// The dB at the top row's top edge: its centre is 0 dB, the loudest band.
const ANALYZER_TOP: f64 = ANALYZER_STEP / 2.;
/// The cells left of the plot, where its dB are written.
const ANALYZER_GUTTER: i32 = 5;
/// The widest the analyzer is drawn, gutter and all.
const ANALYZER_WIDTH: i32 = 78;
/// The narrowest plot that still shows the narrowest band (4–6 kHz, 0.6 octave) a cell wide.
const ANALYZER_LEAST: i32 = 30;
/// Where the Hz scale is marked.
const ANALYZER_TICKS: [(f64, &str); 8] =
    [(50., "50"), (100., "100"), (200., "200"), (500., "500"), (1000., "1k"), (2000., "2k"), (5000., "5k"), (10000., "10k")];
const EIGHTHS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
/// One file's spectrum, as an octave analyzer: each of the analysis's bands as wide as it is on a log scale from 20 Hz to
/// 20 kHz, as high as its energy per octave in dB under the loudest band (its share of the whole less its width in
/// octaves, so pink noise draws flat and a narrow band doesn't look quiet), on rows of 5 dB; the Hz scale under them,
/// then the balance's tilt. Nothing where the bands aren't the analysis's, or the width can't show them.
fn analyzer_rows(bands: &[f64], width: i32) -> Vec<Row> {
    let plot = width.min(ANALYZER_WIDTH) - ANALYZER_GUTTER;
    if bands.len() != BANDS.len() || plot < ANALYZER_LEAST {
        return Vec::new();
    }
    let levels: Vec<f64> = bands.iter().zip(&BANDS).map(|(share, band)| share - 10. * (band.to / band.from).log2().log10()).collect();
    let loudest = levels.iter().copied().filter(|level| level.is_finite()).fold(f64::NEG_INFINITY, f64::max);
    if !loudest.is_finite() {
        return Vec::new();
    }
    // A frequency's column: the plot spans 20 Hz to 20 kHz, a factor of 1000, on a log scale.
    let column = |hz: f64| plot as f64 * (hz / 20.).log2() / 1000f64.log2();
    let plot = plot as usize;
    let (bar, grid) = (blend(palette::GROUND, palette::ACCENT, 0.5), blend(palette::GROUND, palette::RULE, 0.5));
    // Every other row is marked with its dB, and a gridline through the cells no band reaches.
    let marked = |row: usize| row.is_multiple_of(2);
    let mut cells: Vec<Vec<(char, Rgb)>> = (0..ANALYZER_ROWS).map(|row| vec![(if marked(row) { '─' } else { ' ' }, grid); plot]).collect();
    let floor = ANALYZER_TOP - ANALYZER_ROWS as f64 * ANALYZER_STEP;
    for (band, level) in BANDS.iter().zip(&levels) {
        // The band's columns, its last left empty between it and the next.
        let from = number::round(column(band.from)) as usize;
        let columns = from..(number::round(column(band.to)) as usize).saturating_sub(1).min(plot).max(from);
        let high = if level.is_finite() { ((level - loudest - floor) / ANALYZER_STEP).clamp(0., ANALYZER_ROWS as f64) } else { 0. };
        let (full, eighths) = (high.floor() as usize, number::round(high.fract() * 8.) as usize);
        for up in 0..full {
            cells[ANALYZER_ROWS - 1 - up][columns.clone()].fill(('█', bar));
        }
        if eighths > 0 && full < ANALYZER_ROWS {
            cells[ANALYZER_ROWS - 1 - full][columns.clone()].fill((EIGHTHS[eighths], bar));
        }
        // Under the scale: a stub, so the band is still there.
        if high == 0. {
            cells[ANALYZER_ROWS - 1][columns].fill(('▁', palette::TRACK));
        }
    }
    let mut rows = wrapped(&[span("energy per octave, dB under the loudest band", palette::FAINT)], width);
    for (index, cells) in cells.iter().enumerate() {
        let label = if marked(index) { signed_whole(ANALYZER_TOP - (index as f64 + 0.5) * ANALYZER_STEP) } else { String::new() };
        rows.push(cells_row(span(format!("{label:>width$} ", width = ANALYZER_GUTTER as usize - 1), palette::FAINT), cells));
    }
    // The Hz scale: a tick for each mark, and its words under it where they don't run into the last.
    let mut axis = vec![('─', palette::RULE); plot];
    let mut words = vec![(' ', palette::FAINT); plot];
    let mut write = |at: usize, text: &str| text.chars().enumerate().for_each(|(offset, letter)| words[at + offset].0 = letter);
    let mut free = 0;
    for (hz, label) in ANALYZER_TICKS {
        let at = column(hz).floor() as usize;
        axis[at] = ('┬', palette::RULE);
        let start = at.saturating_sub((label.len() - 1) / 2);
        if start >= free && start + label.len() <= plot {
            write(start, label);
            free = start + label.len() + 1;
        }
    }
    if free + 2 <= plot {
        write(free, "Hz");
    }
    let gutter = || span(" ".repeat(ANALYZER_GUTTER as usize), palette::FAINT);
    rows.push(cells_row(gutter(), &axis));
    rows.push(cells_row(gutter(), &words));
    // The balance's slope through the bands' centres, as the analysis measures its tilt: 0 for pink noise.
    let points: Vec<(f64, f64)> = BANDS
        .iter()
        .zip(&levels)
        .filter(|(_, level)| level.is_finite())
        .map(|(band, level)| ((band.from * band.to).sqrt().log2(), *level))
        .collect();
    rows.extend(wrapped(
        &[
            span("tilt ", palette::FAINT),
            span(format!("{} dB per octave", signed_tenths(slope(&points))), palette::DIM),
            span(" · pink noise is 0, darker is below", palette::FAINT),
        ],
        width,
    ));
    rows
}
/// `lead`, then the cells up to the last that isn't blank, a span for each run of one colour (blanks join any run).
fn cells_row(lead: Span, cells: &[(char, Rgb)]) -> Row {
    let drawn = cells.iter().rposition(|cell| cell.0 != ' ').map_or(0, |last| last + 1);
    let mut spans = vec![lead];
    let (mut run, mut color) = (String::new(), None);
    for &(letter, cell) in &cells[..drawn] {
        if letter != ' ' {
            if let Some(before) = color.filter(|before| *before != cell) {
                spans.push(span(std::mem::take(&mut run), before));
            }
            color = Some(cell);
        }
        run.push(letter);
    }
    if !run.is_empty() {
        spans.push(span(run, color.unwrap_or(palette::FAINT)));
    }
    row(spans)
}
/// The least-squares slope through `points`.
fn slope(points: &[(f64, f64)]) -> f64 {
    if points.len() < 2 {
        return 0.;
    }
    let count = points.len() as f64;
    let (mean_x, mean_y) = (points.iter().map(|p| p.0).sum::<f64>() / count, points.iter().map(|p| p.1).sum::<f64>() / count);
    let spread: f64 = points.iter().map(|p| (p.0 - mean_x).powi(2)).sum();
    if spread == 0. {
        return 0.;
    }
    points.iter().map(|p| (p.0 - mean_x) * (p.1 - mean_y)).sum::<f64>() / spread
}
/// A whole number of dB as the analyzer writes it: "0", "−10".
fn signed_whole(value: f64) -> String {
    let whole = number::round(value);
    if whole < 0. {
        format!("−{}", number::to_string(-whole))
    } else {
        number::to_string(whole.abs())
    }
}
/// Tenths as the conversation writes them: "−2.0", "1.5", "0.0".
fn signed_tenths(value: f64) -> String {
    let tenths = number::round(value * 10.) / 10.;
    if tenths < 0. {
        format!("−{}", number::to_fixed(-tenths, 1))
    } else {
        number::to_fixed(tenths.abs(), 1)
    }
}
fn auditioned_rows(round: f64, best: Option<&Best>, previous: Option<f64>, takes: &[Take], gaps: &[String], width: i32) -> Vec<Row> {
    let mut spans = vec![span(format!("Round {} · ", number::to_string(round)), palette::DIM)];
    if let Some(best) = best {
        if let Some(previous) = previous {
            spans.push(span(format!("{}% → ", number::to_string(previous)), palette::DIM));
        }
        spans.push(span(
            format!("{}%", number::to_string(best.score)),
            if previous.is_some_and(|p| best.score < p) { palette::WARN } else { palette::ACCENT },
        ));
        if !gaps.is_empty() {
            spans.push(span(format!(" · {}", gaps.join(", ")), palette::DIM));
        }
    } else {
        spans.push(span(
            if takes.iter().all(|take| take.silent == Some(true)) { "the render was silent" } else { "listened" },
            palette::DIM,
        ));
    }
    let mut rows = wrapped(&spans, width);
    if takes.len() > 1 {
        rows.extend(wrapped(
            &[span(
                takes
                    .iter()
                    .map(|take| {
                        format!(
                            "{} {}",
                            take.label,
                            if take.silent == Some(true) {
                                "silent".into()
                            } else {
                                take.score.map(number::to_string).unwrap_or("–".into())
                            }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" · "),
                palette::FAINT,
            )],
            width,
        ));
    }
    rows
}
fn clock(seconds: f64) -> String {
    let whole = seconds.floor().max(0.) as u64;
    let hours = whole / 3600;
    let minutes = whole % 3600 / 60;
    let secs = whole % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}
fn area(picture: &Picture, x0: f64, y0: f64, x1: f64, y1: f64) -> Rgb {
    let mut sum = [0u64; 3];
    let mut count = 0;
    for y in y0.floor() as usize..y1.ceil().max(y0.floor() + 1.) as usize {
        for x in x0.floor() as usize..x1.ceil().max(x0.floor() + 1.) as usize {
            let at = (y.min(picture.height.saturating_sub(1)) * picture.width + x.min(picture.width.saturating_sub(1))) * 3;
            for c in 0..3 {
                sum[c] += picture.rgb.get(at + c).copied().unwrap_or(0) as u64;
            }
            count += 1;
        }
    }
    sum.map(|n| number::round(n as f64 / count as f64) as u8)
}
pub fn picture_rows(picture: &Picture, cells: usize) -> Vec<Vec<Span>> {
    let height = (number::round(cells as f64 * picture.height as f64 / picture.width as f64 / 2.) * 2.).max(2.) as usize;
    let across = picture.width as f64 / cells as f64;
    let down = picture.height as f64 / height as f64;
    (0..height / 2)
        .map(|row| {
            (0..cells)
                .map(|cell| {
                    Span::styled(
                        "▀",
                        Style {
                            fg: Some(area(
                                picture,
                                cell as f64 * across,
                                (row * 2) as f64 * down,
                                (cell + 1) as f64 * across,
                                (row * 2 + 1) as f64 * down,
                            )),
                            bg: Some(area(
                                picture,
                                cell as f64 * across,
                                (row * 2 + 1) as f64 * down,
                                (cell + 1) as f64 * across,
                                (row * 2 + 2) as f64 * down,
                            )),
                            ..Default::default()
                        },
                    )
                })
                .collect()
        })
        .collect()
}
fn watched_rows(entry: &Entry, width: i32) -> Vec<Row> {
    let Entry::Watched { title, channel, duration, from, to, chapters, words, frames, sound, notes, pictures } = entry else {
        unreachable!()
    };
    let mut rows = wrapped(
        &[
            span("Watched ", palette::DIM),
            span(format!("“{title}”"), palette::TEXT),
            span(
                format!(
                    "{}{}",
                    channel.as_ref().filter(|c| !c.is_empty()).map(|c| format!(" · {c}")).unwrap_or_default(),
                    duration.filter(|d| *d != 0.).map(|d| format!(" · {}", clock(d))).unwrap_or_default()
                ),
                palette::DIM,
            ),
        ],
        width,
    );
    let watched = if duration.is_some_and(|d| d != 0. && *from <= 0. && *to >= d - 1.) {
        "the whole video".into()
    } else {
        format!("{}–{}", clock(*from), clock(*to))
    };
    rows.extend(wrapped(
        &[span(
            format!(
                "{watched} · {words}{}",
                sound.as_ref().map(|s| format!(" · kept its sound at {}–{}", clock(s.from), clock(s.to))).unwrap_or_default()
            ),
            palette::FAINT,
        )],
        width,
    ));
    if !chapters.is_empty() {
        rows.extend(wrapped(&[span(format!("chapters: {}", chapters.join(" · ")), palette::FAINT)], width));
    }
    let times = |frame: &Frame| {
        format!("{}{}", clock(frame.at), frame.zoom.as_ref().filter(|s| !s.is_empty()).map(|s| format!(" {s}")).unwrap_or_default())
    };
    if !frames.is_empty() && *pictures && width >= 24 {
        let cells = ((width + 1) / 4 - 1).clamp(10, 24) as usize;
        let across = ((width + 1) as usize / (cells + 1)).max(1);
        let shown = &frames[..frames.len().min(8)];
        for group in shown.chunks(across) {
            let pics: Vec<_> = group.iter().map(|frame| picture_rows(&frame.thumb, cells)).collect();
            let height = pics.iter().map(Vec::len).max().unwrap_or(0);
            for line in 0..height {
                let mut spans = vec![];
                for (index, pic) in pics.iter().enumerate() {
                    if index > 0 {
                        spans.push(span(" ", palette::FAINT));
                    }
                    spans.extend(pic.get(line).cloned().unwrap_or_else(|| vec![span(" ".repeat(cells), palette::FAINT)]));
                }
                rows.push(row(spans));
            }
            rows.push(row(group
                .iter()
                .enumerate()
                .map(|(index, frame)| span(format!("{}{}", if index > 0 { " " } else { "" }, pad(&times(frame), cells)), palette::FAINT))
                .collect()));
        }
        if frames.len() > shown.len() {
            rows.push(row(vec![span(
                format!("and {}", frames[shown.len()..].iter().map(times).collect::<Vec<_>>().join(", ")),
                palette::FAINT,
            )]));
        }
    } else if !frames.is_empty() {
        rows.extend(wrapped(
            &[span(format!("looked at {}", frames.iter().map(times).collect::<Vec<_>>().join(", ")), palette::FAINT)],
            width,
        ));
    }
    for note in notes {
        rows.extend(wrapped(&[span(note, palette::FAINT)], width));
    }
    rows
}
#[derive(Clone)]
struct Cache {
    width: i32,
    revision: u64,
    /// The theme it was laid out in: colours mixed from a theme's (a spectrum's bars and gridlines) are mixed again in
    /// another.
    theme: &'static str,
    /// Shared with each layout made from it: a frame borrows these, it doesn't copy them.
    rows: Rc<[Row]>,
    updates: Updates,
    moving: bool,
}
/// The transcript laid out at one width: each entry's rows as cached, after an empty row once any came before.
pub struct Layout {
    entries: Vec<(bool, Rc<[Row]>)>,
    total: usize,
    gap: Row,
}
impl Layout {
    pub fn len(&self) -> usize {
        self.total
    }
    pub fn is_empty(&self) -> bool {
        self.total == 0
    }
    /// Its rows in order, by reference: drawing walks only to the ones on screen, and copies none.
    pub fn iter(&self) -> impl Iterator<Item = &Row> {
        self.entries.iter().flat_map(|(gap, rows)| gap.then_some(&self.gap).into_iter().chain(rows.iter()))
    }
}
pub struct EntryState {
    entry: RefCell<Entry>,
    /// Its place in the order entries came in, whatever `insert_before` does to their indices.
    pub id: u64,
    revision: Cell<u64>,
    /// The last reply, for /copy, question choices and notifications. Quiet calls separate replies too.
    reply_start: Cell<usize>,
    cache: RefCell<Option<Cache>>,
    /// An answer's Markdown as rendered so far: a streaming answer renders only its last line again.
    markdown: RefCell<MarkdownCache>,
}
impl EntryState {
    pub(super) fn revision(&self) -> u64 {
        self.revision.get()
    }

    /// Append one sanitized chunk. An offset marks the boundary the stream held across a tool call.
    pub(super) fn append_reply(&self, words: &mut String, steps: &mut [Step], (chunk, split): (String, Option<usize>)) {
        if let Some(at) = split {
            // A prefix held back while it might be a secret still belongs before the steps.
            let before = words.len();
            words.push_str(&chunk[..at]);
            for step in steps.iter_mut().rev().take_while(|step| step.after == Some(before)) {
                step.after = Some(words.len());
            }
            if at == chunk.len() {
                return;
            }
            if !words.is_empty() {
                words.push_str("\n\n");
            }
            self.reply_start.set(words.len());
            words.push_str(&chunk[at..]);
        } else {
            words.push_str(&chunk);
        }
    }

    pub(super) fn last_reply<'a>(&self, text: &'a str) -> &'a str {
        let last = text[self.reply_start.get()..].trim_start_matches('\n');
        if last.trim().is_empty() {
            text
        } else {
            last
        }
    }
}
impl Deref for EntryState {
    type Target = RefCell<Entry>;
    fn deref(&self) -> &Self::Target {
        &self.entry
    }
}
pub type EntryRef = Rc<EntryState>;
#[derive(Default)]
pub struct Transcript {
    pub entries: Vec<EntryRef>,
    pub laid_out: usize,
    next_id: u64,
}
impl Transcript {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn add(&mut self, entry: Entry) -> EntryRef {
        self.insert_before(entry, None)
    }
    pub fn insert_before(&mut self, entry: Entry, before: Option<&EntryRef>) -> EntryRef {
        self.next_id += 1;
        let entry = Rc::new(EntryState {
            entry: RefCell::new(entry),
            id: self.next_id,
            revision: Cell::new(0),
            reply_start: Cell::new(0),
            cache: RefCell::new(None),
            markdown: RefCell::new(MarkdownCache::default()),
        });
        let index = before.and_then(|before| self.entries.iter().position(|e| Rc::ptr_eq(e, before))).unwrap_or(self.entries.len());
        self.entries.insert(index, entry.clone());
        entry
    }
    pub fn remove(&mut self, entry: &EntryRef) {
        if let Some(index) = self.entries.iter().position(|e| Rc::ptr_eq(e, entry)) {
            self.entries.remove(index);
        }
    }
    pub fn touch(&self, entry: &EntryRef) {
        entry.revision.set(entry.revision.get().wrapping_add(1));
    }
    pub fn clear(&mut self) {
        self.entries.clear();
    }
    pub fn change_at(&self, now: f64) -> Option<f64> {
        self.entries
            .iter()
            .filter_map(|e| {
                if let Entry::Assistant { steps, .. } = &*e.borrow() {
                    if steps.len() > 1 {
                        return steps_change_at(steps, now);
                    }
                }
                None
            })
            .reduce(f64::min)
    }
    /// Every row, copied: `layout` is what a frame reads.
    pub fn rows(&mut self, width: i32, now: f64) -> Vec<Row> {
        self.layout(width, now).iter().cloned().collect()
    }
    pub fn layout(&mut self, width: i32, now: f64) -> Layout {
        let (mut entries, mut total) = (Vec::with_capacity(self.entries.len()), 0);
        for index in 0..self.entries.len() {
            let rows = self.rows_of(index, width, now);
            let gap = total > 0;
            total += usize::from(gap) + rows.len();
            entries.push((gap, rows));
        }
        Layout { entries, total, gap: Row::default() }
    }

    /// Entry `index`'s rows at `width`, laid out again only when it changed (or its steps fold now).
    pub fn rows_of(&mut self, index: usize, width: i32, now: f64) -> Rc<[Row]> {
        let entry = &self.entries[index];
        let mut moving = false;
        {
            if let Entry::Assistant { steps, .. } = &mut *entry.borrow_mut() {
                if steps.len() > 1 {
                    if fold_steps(steps, now) {
                        entry.revision.set(entry.revision.get().wrapping_add(1));
                    }
                    moving = steps_change_at(steps, now) == Some(now);
                }
            }
        }
        let (revision, drawn_in) = (entry.revision.get(), theme().name);
        let mut cached = entry.cache.borrow_mut();
        if cached.as_ref().is_none_or(|c| c.width != width || c.revision != revision || c.theme != drawn_in || moving || c.moving) {
            self.laid_out += 1;
            let mut updates = match cached.as_mut() {
                Some(last) if last.width == width && last.theme == drawn_in => std::mem::take(&mut last.updates),
                _ => {
                    *entry.markdown.borrow_mut() = MarkdownCache::default();
                    Updates::new()
                }
            };
            let rows = entry_rows_cached(&entry.borrow(), width, now, &mut entry.markdown.borrow_mut(), &mut updates);
            // The kept lines serve while the answer streams; a settled answer's rows are the cache above.
            if !matches!(&*entry.borrow(), Entry::Assistant { status: AnswerStatus::Running, .. }) {
                *entry.markdown.borrow_mut() = MarkdownCache::default();
                updates = Updates::new();
            }
            *cached = Some(Cache { width, revision, theme: drawn_in, rows: rows.into(), updates, moving });
        }
        cached.as_ref().unwrap().rows.clone()
    }

    /// When entry `index`'s steps next fold or move: drawing wakes then, for the entries on screen.
    pub fn change_of(&self, index: usize, now: f64) -> Option<f64> {
        match &*self.entries[index].borrow() {
            Entry::Assistant { steps, .. } if steps.len() > 1 => steps_change_at(steps, now),
            _ => None,
        }
    }

    /// Where `entry` is now: at `hint` (where it was), or looked for outward from there, as entries come in before it
    /// or go.
    pub fn find(&self, entry: &EntryRef, hint: usize) -> Option<usize> {
        let at = |index: usize| self.entries.get(index).is_some_and(|e| Rc::ptr_eq(e, entry));
        if at(hint) {
            return Some(hint);
        }
        (1..=self.entries.len())
            .find_map(|step| [hint.checked_sub(step), hint.checked_add(step)].into_iter().flatten().find(|index| at(*index)))
    }
}

/// The most of the conversation printed into the terminal's scrollback as Kumi quits.
pub const PRINTED_MOST: usize = 200 * 1024;

/// The conversation as the terminal's scrollback keeps it once Kumi quits: each request, each answer as it was written,
/// and a dim line for each run of alike steps, as the conversation folds them. The terminal wraps the lines, so its own
/// selection copies them whole. Past `most` bytes, only the end is kept, from a line's start, after a line that says so.
/// `plain` marks them in ASCII, for a terminal whose symbols may not show.
pub fn printed(entries: &[EntryRef], most: usize, plain: bool) -> String {
    let (asked, [done, failed, running], times, more) =
        if plain { ("> ", ["+", "x", "~"], "x", "...") } else { ("› ", ["✓", "×", "…"], "×", "…") };
    let mut out = String::new();
    for entry in entries {
        match &*entry.borrow() {
            Entry::User { text } => {
                for (index, line) in text.trim_end().lines().enumerate() {
                    out.push_str(&format!("\x1b[1m{}{line}\x1b[22m\n", if index == 0 { asked } else { "  " }));
                }
            }
            Entry::Assistant { text, steps, status, .. } => {
                for (text, steps) in rounds(text, steps) {
                    if !text.trim().is_empty() {
                        out.push_str(&format!("{}\n", text.trim_end()));
                    }
                    let mut start = 0;
                    while start < steps.len() {
                        let mut end = start + 1;
                        while end < steps.len() && alike(&steps[start], &steps[end]) {
                            end += 1;
                        }
                        let step = &steps[start];
                        let glyph = match step.state {
                            StepState::Done => done,
                            StepState::Error => failed,
                            StepState::Running => running,
                        };
                        let count = if end - start > 1 { format!(" {times}{}", end - start) } else { String::new() };
                        out.push_str(&format!("\x1b[2m  {glyph} {}{count}\x1b[22m\n", step.label));
                        start = end;
                    }
                }
                match status {
                    AnswerStatus::Stopped => out.push_str("\x1b[2mstopped\x1b[22m\n"),
                    AnswerStatus::Failed if text.trim().is_empty() => out.push_str("\x1b[2mKumi couldn't answer that.\x1b[22m\n"),
                    _ => {}
                }
            }
            _ => continue,
        }
        out.push('\n');
    }
    if out.len() <= most {
        return out;
    }
    // From the first line that starts inside the last `most` bytes (a line break is never inside a character).
    let from = out.len() - most;
    let from = out.as_bytes()[from..].iter().position(|byte| *byte == b'\n').map_or(out.len(), |at| from + at + 1);
    format!("\x1b[2m{more} the start of this conversation is left out here\x1b[22m\n\n{}", &out[from..])
}

/// A step's words in the transcript, as Kumi and the DAW show its tool: "looked at your Set".
pub fn step_label(tool: &str) -> String {
    kumi_agent::core::presentation::step_label(crate::daw::presentation(), crate::daw::profile(), tool)
}

/// What NOW says while a tool runs: "looking at your Set".
pub fn doing_label(tool: Option<&str>, fallback: &str) -> String {
    kumi_agent::core::presentation::doing_label(crate::daw::presentation(), crate::daw::profile(), tool, fallback)
}
