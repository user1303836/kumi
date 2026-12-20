use super::super::{
    frame,
    picker::NoteTone,
    render::Cursor,
    screen::Screen,
    style::Style,
    width::{text_width, truncate, truncate_left},
    wrap::{wrap, Span},
};
use super::drawing::{sp, st};
use super::*;
/// A row of a panel's box: its words in a style, or spans of their own, with what's at the right edge.
pub(super) struct Line {
    pub text: String,
    pub style: Style,
    pub detail: Option<Span>,
    pub right: Option<Span>,
    pub band: bool,
    pub spans: Option<Vec<Span>>,
    pub indent: i32,
    pub label_width: i32,
}
impl Line {
    pub(super) fn new(text: impl Into<String>, style: Style) -> Self {
        Self { text: text.into(), style, detail: None, right: None, band: false, spans: None, indent: 0, label_width: 0 }
    }
}
/// `text` wrapped to `width`, as lines in `style`.
pub(super) fn say(lines: &mut Vec<Line>, text: &str, style: Style, width: i32) {
    for row in wrap(&[sp(text, style)], width) {
        let text = row.into_iter().map(|s| s.text).collect::<String>();
        lines.push(Line::new(string::trim_end(&text), style));
    }
}
/// How many columns there are inside the frame of what opens over the conversation, over an input box `boxed` columns
/// wide: `most` at most. Where the box is only a little wider, it takes the box's width, so their frames' sides line up
/// rather than miss by a column or two.
pub(super) fn panel_width(most: i32, boxed: i32) -> i32 {
    /// How much narrower than the box a panel can be before it's drawn as wide as the box.
    const SNAP: i32 = 8;
    let inside = boxed - 2;
    if inside - most <= SNAP {
        inside
    } else {
        most
    }
}
/// The top of the panel and its optional breathing room below the title.
fn position(box_top: i32, lines: usize) -> (i32, i32) {
    let gap = i32::from(lines as i32 + 2 <= box_top - 2);
    ((box_top - 2 - lines as i32 - gap).max(1), gap)
}
/// Leave the end being edited visible next to the name of the list, even in a narrow terminal.
fn filter_label(filter: &str, room: i32) -> String {
    let full = format!("filter: {filter}");
    if text_width(&full) <= room {
        return full;
    }
    truncate_left(filter, room)
}

/// The part of a list that was actually drawn. A mouse release must still point at the same value.
#[derive(Default)]
pub(super) struct PickWindow {
    area: Rect,
    first: usize,
    values: Vec<Option<String>>,
}

impl PickWindow {
    pub(super) fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.area.x && x < self.area.x + self.area.width && y >= self.area.y && y < self.area.y + self.area.height
    }

    pub(super) fn at(&self, x: i32, y: i32) -> Option<&str> {
        if !self.contains(x, y) {
            return None;
        }
        self.values.get((y - self.area.y) as usize)?.as_deref()
    }

    pub(super) fn page(&self) -> i32 {
        self.values.iter().flatten().count().saturating_sub(1).max(1) as i32
    }
}

impl TuiApp {
    /// A click target inside a panel, aligned with draw_lines even when the window is very short.
    pub(super) fn panel_hit(&self, box_top: i32, width: i32, lines: usize, index: usize, activate: impl Fn(TuiApp) + 'static) {
        let (top, gap) = position(box_top, lines);
        let y = top + gap + index as i32;
        if y < box_top - 2 {
            self.hit(1, y, width, activate);
        }
    }
    /// A list to choose from, in its box: its title (with its tabs, or what's typed to filter it), then the rows that
    /// fit around the one chosen.
    pub(super) fn draw_pick(&self, screen: &mut Screen, area: Area, picker: &Picker, window: &mut PickWindow) -> Option<Cursor> {
        let width = panel_width(76, area.boxed);
        let rows = (area.box_top - 5).clamp(1, 14) as usize;
        let mut lines: Vec<Line> = vec![];
        let visible = picker.visible();
        let selected = picker.selected();
        let preview = selected.and_then(|item| item.preview.as_deref()).filter(|_| rows > 1);
        let rows = rows - usize::from(preview.is_some());
        let inner = width - 4;
        let filter = if !picker.filter.is_empty() {
            Some(filter_label(&picker.filter, inner - 2 - (inner / 3).clamp(8, 14)))
        } else if picker.options.filterable && inner >= 32 {
            Some("type to filter".into())
        } else {
            None
        };
        let mut title = Line::new(&picker.title, st::TITLE);
        title.right = filter.map(|f| sp(f, if picker.filter.is_empty() { st::FAINT } else { st::BRIGHT }));
        // Its tabs beside the title, the one showing lit.
        if let Some(tabs) = &picker.tabs {
            let mut spans = vec![sp(&picker.title, st::TITLE), sp("   ", st::FAINT)];
            for (at, name) in tabs.names.iter().enumerate() {
                if at > 0 {
                    spans.push(sp(" · ", st::FAINT));
                }
                spans.push(sp(name, if at == tabs.at { st::ACCENT } else { st::FAINT }));
            }
            let room = inner - title.right.as_ref().map_or(0, |r| text_width(&r.text) + 2);
            let active = tabs.names.get(tabs.at);
            if let Some(active) =
                active.filter(|_| self.0.depth == ColorDepth::None || spans.iter().map(|s| text_width(&s.text)).sum::<i32>() > room)
            {
                let short = format!("{} · {active}", picker.title);
                title.text = if text_width(&short) <= room { short } else { active.clone() };
            } else {
                title.spans = Some(spans);
            }
        }
        lines.push(title);
        if visible.is_empty() {
            let label = if picker.filter.is_empty() {
                "Nothing to choose yet.".into()
            } else {
                format!("Nothing matches “{}”.", picker.filter)
            };
            lines.push(Line::new(label, st::FAINT));
            if rows > 1 && !picker.filter.is_empty() {
                lines.push(Line::new(self.keys_hint(&[(&["list.clear"], "clears the filter")]), st::TEXT));
            }
        }
        let at = selected.and_then(|s| visible.iter().position(|i| std::ptr::eq(*i, s))).unwrap_or(0);
        // Keep the rows under the mouse still until navigation actually crosses the edge.
        let mut first = if window.values.iter().all(Option::is_none) {
            at.saturating_sub(rows / 2)
        } else {
            window.first.clamp((at + 1).saturating_sub(rows), at)
        }
        .min(visible.len().saturating_sub(rows));
        if first > 0 && visible[first - 1].heading && at - first < rows - 1 {
            first -= 1;
        }
        let shown = &visible[first..(first + rows).min(visible.len())];
        let label_width = shown
            .iter()
            .filter(|i| !i.heading && i.detail.as_ref().is_some_and(|s| !s.is_empty()))
            .map(|i| text_width(&i.label))
            .max()
            .unwrap_or(0)
            .min(28);
        for item in shown {
            let right = item.note.as_ref().filter(|s| !s.is_empty()).map(|s| {
                sp(
                    s,
                    match item.note_tone {
                        Some(NoteTone::Accent) => st::ACCENT,
                        Some(NoteTone::Warn) => st::WARN,
                        _ => st::FAINT,
                    },
                )
            });
            if item.heading {
                let mut line = Line::new(&item.label, st::LABEL);
                line.right = right;
                lines.push(line);
                continue;
            }
            let chosen = selected.is_some_and(|s| std::ptr::eq(*item, s));
            let mark = if chosen { "› " } else { "  " };
            if let Some(path) = item.preview.as_deref().filter(|_| preview.is_none()) {
                let label = super::files::path_preview(path, inner - 2);
                let mut line = Line::new(format!("{mark}{label}"), st::ACCENT);
                line.band = chosen;
                lines.push(line);
                continue;
            }
            let mut line = Line::new(
                format!("{mark}{}", item.label),
                if item.inert {
                    st::FAINT
                } else if chosen {
                    st::ACCENT
                } else {
                    st::TEXT
                },
            );
            line.band = chosen;
            line.label_width = label_width + 2;
            line.detail = item.detail.as_ref().filter(|s| !s.is_empty()).map(|s| sp(s, if chosen { st::BRIGHT } else { st::DIM }));
            line.right = right;
            lines.push(line);
        }
        if let Some(path) = preview {
            lines.push(Line::new(super::files::path_preview(path, inner), st::DIM));
        }
        let (top, gap) = position(area.box_top, lines.len());
        let y = top + gap + 1;
        window.area = Rect::new(1, y, width, (shown.len() as i32).min((area.box_top - 2 - y).max(0)));
        window.first = first;
        window.values = shown.iter().map(|item| if item.heading || item.inert { None } else { item.value.clone() }).collect();
        let cursor = self.draw_lines(screen, area.box_top, width, &lines, None);
        if visible.len() > shown.len() {
            let choices = |rows: &[&PickerItem]| rows.iter().filter(|item| !item.heading && !item.inert).count();
            let count = if selected.is_some() {
                format!("{} of {}", choices(&visible[..=at]), choices(&visible))
            } else {
                format!("{}–{} of {}", first + 1, first + shown.len(), visible.len())
            };
            let frame = Rect::new(0, top, width + 2, area.box_top - 1 - top);
            frame::right_words(screen, frame, area.box_top - 2, &[sp(count, st::FAINT)], 2);
        }
        cursor
    }
    /// A panel's `lines` in a frame `width` wide inside, over the conversation, down to the input box, whose top row is
    /// `box_top`: the first line, its title, is set into the frame's top edge, with what it says at its right (what's
    /// typed to filter it, which answer it shows, a job's state), which keeps its room: the title is cut short first.
    /// The cursor where `cursor_at` puts it, when that line shows.
    pub(super) fn draw_lines(
        &self,
        screen: &mut Screen,
        box_top: i32,
        width: i32,
        lines: &[Line],
        cursor_at: Option<(usize, i32)>,
    ) -> Option<Cursor> {
        let x = frame::INSET;
        let inner = width - 4;
        let (top, gap) = position(box_top, lines.len());
        let height = lines.len() as i32 + gap + 1;
        let area = Rect::new(0, top, width + 2, height.min(box_top - 1 - top));
        let bottom = area.y + area.height - 1;
        frame::border(screen, area, &self.frame_line(true), self.corners());
        self.cover(area);
        self.shut_out(area);
        // A drag over it copies what's inside its frame, from where its rows start.
        self.0.state.borrow_mut().select_areas.insert(0, Rect::new(x, top + 1, inner, (area.height - 2).max(0)));
        if let Some(title) = lines.first() {
            let words = title.spans.clone().unwrap_or_else(|| vec![sp(&title.text, title.style)]);
            // As much of what's at its right as the edge holds beside a title cut to nothing, and the title in what's left.
            let right = title.right.as_ref().map(|right| sp(truncate(&right.text, area.width - 2 * frame::INSET - 2), *right.style));
            let kept = right.as_ref().map_or(0, |right| text_width(&right.text) + 2);
            let after = frame::left_words(screen, Rect { width: area.width - kept, ..area }, top, &words);
            if let Some(right) = &right {
                frame::right_words(screen, area, top, std::slice::from_ref(right), after);
            }
            // The title's words in the edge are copied as what's inside the frame is, on their own: a drag on them stays
            // on them.
            if after - 1 > x {
                self.0.state.borrow_mut().select_areas.insert(0, Rect::new(x, top, after - 1 - x, 1));
            }
        }
        let row_of = |index: usize| top + index as i32 + if index > 0 { gap } else { 0 };
        for (index, line) in lines.iter().enumerate().skip(1) {
            let y = row_of(index);
            if y >= bottom {
                continue;
            }
            if line.band {
                screen.fill(Rect::new(1, y, width, 1), &st::SELECTED);
            }
            let start = x + line.indent;
            // A long status or filename at the right must leave a readable label inside the frame.
            let room = inner - line.indent - 2 - (inner / 2).min(12);
            let right = line.right.as_ref().filter(|_| room > 1).map(|r| sp(truncate(&r.text, room), *r.style));
            let end = x + inner - right.as_ref().map(|r| text_width(&r.text) + 2).unwrap_or(0);
            let mut column = if let Some(spans) = &line.spans {
                super::drawing::spans(screen, start, y, spans, Some(Rect::new(start, y, (end - start).max(1), 1)))
            } else {
                screen.put(start, y, &truncate(&line.text, (end - start).max(1)), &line.style)
            };
            if let Some(detail) = &line.detail {
                column = column.max(start + line.label_width) + 2;
                if column < end {
                    screen.put(column, y, &truncate(&detail.text, end - column), &detail.style);
                }
            }
            if let Some(right) = &right {
                screen.put(x + inner - text_width(&right.text), y, &right.text, &right.style);
            }
        }
        cursor_at.filter(|(line, _)| *line > 0 && row_of(*line) < bottom).map(|(line, column)| Cursor { x: x + column, y: row_of(line) })
    }
}
