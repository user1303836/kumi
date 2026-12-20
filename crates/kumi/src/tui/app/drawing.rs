use super::super::{
    activity::{activity_glyph, activity_of, shimmer, Activity},
    editor::EditorLayout,
    frame,
    icons::command_icon,
    keymap::capitalized,
    logo::*,
    render::Cursor,
    screen::Screen,
    selection::{Marks, TextRow},
    style::{palette, Style},
    transcript::{doing_label, LiveRow, Row},
    transcript_view::Header,
    width::{text_width, truncate},
    wrap::Span,
};
use super::drawer::{drawer_fits, strip_only, PANE_COLUMNS};
use super::*;
use crate::text::library_line;
use kumi_agent::core::protocol::{size_words, MAX_MESSAGE};
use kumi_ai::failure::reset_words;
use kumi_common::time::since;
pub(super) mod st {
    use super::{palette, Style};
    pub const GROUND: Style = Style::bg(palette::GROUND);
    pub const RAISED: Style = Style::bg(palette::RAISED);
    pub const SELECTED: Style = Style::bg(palette::SELECTED);
    pub const BRIGHT: Style = Style::fg(palette::BRIGHT);
    pub const TITLE: Style = Style { bold: true, ..BRIGHT };
    pub const TEXT: Style = Style::fg(palette::TEXT);
    pub const DIM: Style = Style::fg(palette::DIM);
    pub const FAINT: Style = Style::fg(palette::FAINT);
    pub const LABEL: Style = Style { bold: true, ..FAINT };
    pub const ACCENT: Style = Style::fg(palette::ACCENT);
    pub const WARN: Style = Style::fg(palette::WARN);
}
pub(super) fn sp(text: impl Into<String>, style: Style) -> Span {
    Span::styled(text, style)
}
pub(super) fn spans(screen: &mut Screen, mut x: i32, y: i32, spans: &[Span], clip: Option<Rect>) -> i32 {
    for span in spans {
        x = if let Some(clip) = clip {
            screen.put_in(x, y, &span.text, &span.style, clip)
        } else {
            screen.put(x, y, &span.text, &span.style)
        };
    }
    x
}
/// How long a step away from Live runs before NOW says ctrl-b can move it to the background.
const BACKGROUND_HINT_MS: f64 = 20_000.;
pub(super) struct NowLine {
    pub dot: Option<Style>,
    pub label: String,
    pub detail: String,
    pub style: Style,
    pub activity: Option<(Activity, f64)>,
}
/// Where the keyboard is, as the frames show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Keyboard {
    Overlay,
    Pane,
    Box,
}
impl TuiApp {
    pub(super) fn draw(&self) {
        // A panic caught on this thread (one of its tasks') gave the terminal back: take it again, and draw all of it.
        if self.0.tty.recover() {
            self.0.renderer.borrow_mut().invalidate();
            self.0.state.borrow_mut().status_sent = None;
        }
        if !self.0.tty.is_active() {
            return;
        }
        let size = self.0.tty.size();
        let (columns, rows) = (size.columns, size.rows);
        let kept = self.0.screen.borrow_mut().take();
        let mut screen = kept
            .filter(|kept| kept.width == columns && kept.height == rows && Rc::ptr_eq(&kept.table, &self.0.table))
            .unwrap_or_else(|| Screen::with_table(columns, rows, self.0.table.clone()));
        // Every cell painted over: nothing of the last frame stays, nor what was recorded of it.
        screen.fill(screen.bounds(), &st::GROUND);
        {
            let mut state = self.0.state.borrow_mut();
            state.hits.clear();
            state.welcome.clear();
            state.text_rows.clear();
            state.select_areas.clear();
            // (set again by whatever draws the tabs, or the drawer, this frame)
            state.tabs_area = None;
            state.menu_window = None;
            state.drawer.area = None;
        }
        // What landed since the last frame opens the drawer where it's on screen.
        self.follow_drawer(columns >= 24 && drawer_fits(columns, rows) && !self.setup_active() && !self.map_shown());
        if columns < 24 || rows < 8 {
            // No pane to keep fresh here, nor during setup or beside the dock below.
            self.keep_tree_fresh(None);
            screen.put(1, 0, &truncate("Make this window bigger for Kumi", columns - 2), &st::DIM);
            self.present(screen, None);
            return;
        }
        if self.setup_active() {
            self.keep_tree_fresh(None);
            self.0.state.borrow_mut().select_areas.push(screen.bounds());
            let cursor = self.draw_setup(&mut screen, columns, rows).filter(|_| !self.0.state.borrow().closing);
            self.present(screen, cursor);
            return;
        }
        if self.map_shown() {
            self.keep_tree_fresh(None);
            let cursor = self.draw_map(&mut screen).filter(|_| !self.0.state.borrow().closing);
            self.present(screen, cursor);
            return;
        }
        let (pane, left) = self.layout(columns);
        self.draw_header(&mut screen, columns);
        // The box, and what opens over the conversation, keep a blank column from the side pane's frame.
        let boxed = Self::box_columns(pane, left);
        let text = Self::box_text(boxed);
        let layout = self.composer_layout(text);
        let menu = self.menu();
        // Even in an eight-line window, leave at least one visible choice above a multiline draft.
        let draft_rows = if self.0.state.borrow().overlays.is_empty() && menu.is_empty() { 5 } else { (rows - 7).clamp(1, 5) };
        let visible = (layout.rows.len() as i32).min(draft_rows);
        // Its top edge, then its rows: the last one is on its bottom edge.
        let box_height = visible + 1;
        let box_top = rows - 1 - box_height;
        // Below 100 columns the pane is the drawer under the conversation, or the two-line strip without the rows for
        // it; put away, the strip goes.
        let drawer = drawer_fits(columns, rows);
        let dock = if columns >= PANE_COLUMNS {
            0
        } else if drawer {
            self.drawer_height(rows)
        } else if self.0.state.borrow().pane_away {
            0
        } else {
            2
        };
        let (chip, files, waiting) = {
            let state = self.0.state.borrow();
            (i32::from(state.pinned.is_some()), i32::from(!state.attachments.is_empty()), state.held.len().min(3) as i32)
        };
        // On an eight-line terminal the one row above the dock is normally a spacer.
        // Do not paint text or register click targets under the dock when the draft grows.
        let end = box_top - dock - 1 - chip - files - waiting;
        let top = if end <= 2 { 1 } else { 2 };
        let mut area = Rect::new(0, top, left, (end - top).max(0));
        let progress = self.draw_progress(&mut screen, &mut area);
        // The drawer goes right under the conversation, so what goes with the next message (waiting messages, files,
        // the pin) stays by the box, as it does beside the side pane; the strip sits between them and the box.
        let under = if drawer { 0 } else { dock };
        let docked = if drawer { box_top - 1 - chip - files - waiting - dock } else { box_top - dock - 1 };
        {
            let mut state = self.0.state.borrow_mut();
            state.page = (area.height - 2).max(1);
            // Where a drag selects: the conversation side, and the box's rows inside its frame, so a copy doesn't take
            // its lines. The conversation side stops above the drawer and goes on under it, and stops above the strip;
            // they and the pane say where their own words are as they're drawn.
            state.select_areas = if drawer {
                vec![Rect::new(0, 0, left, docked), Rect::new(0, docked + dock, left, box_top - docked - dock)]
            } else if dock != 0 {
                vec![Rect::new(0, 0, left, docked)]
            } else {
                vec![Rect::new(0, 0, left, box_top)]
            };
            state.select_areas.push(Rect::new(frame::INSET, box_top + 1, text + 1, visible));
            if pane != 0 {
                // (the header's words over the pane)
                state.select_areas.push(Rect::new(left, 0, pane, 1));
            }
        }
        if area.height > 0 {
            self.draw_conversation(&mut screen, area);
        }
        if pane != 0 {
            self.draw_pane(&mut screen, Rect::new(left, 1, pane, rows - 1));
        } else if drawer {
            self.keep_keyboard_in_drawer();
            self.draw_drawer(&mut screen, Rect::new(0, docked, columns, dock));
        } else {
            // The strip has no tabs or tree on screen: a keyboard that was in them when the window shrank to it comes back
            // to the box.
            if strip_only(columns, rows) {
                self.0.tabs.leave();
                self.0.state.borrow_mut().tree_cursor = None;
            }
            self.keep_tree_fresh(None);
            self.draw_dock(&mut screen, Rect::new(0, docked, columns, dock));
        }
        // Put away (ctrl+\), the pane says how it comes back, on the row under the box.
        if pane == 0 && !drawer && self.0.state.borrow().pane_away {
            let back = "ctrl+\\ shows the pane";
            screen.put(columns - 2 - text_width(back), rows - 1, back, &st::FAINT);
        }
        if chip != 0 {
            self.draw_pin(&mut screen, frame::INSET, box_top - under - 2, text);
        }
        if files != 0 {
            self.draw_attachments(&mut screen, frame::INSET, box_top - under - 2 - chip, text);
        }
        let open = self.0.state.borrow().overlays.all();
        if waiting != 0 && open.is_empty() && menu.is_empty() {
            self.draw_held(&mut screen, frame::INSET, box_top - under - 1 - chip - files - waiting, text, waiting);
        }
        let mut cursor = Some(self.draw_composer(&mut screen, Rect::new(0, box_top, boxed, box_height), &layout, visible, &menu, progress));
        if open.is_empty() {
            self.draw_menu(&mut screen, box_top, boxed, menu);
        }
        // What's open over the conversation, bottom first: the top one's cursor is the one that shows.
        for overlay in open {
            cursor = overlay.borrow_mut().draw(self, &mut screen, Area { box_top, left, boxed });
        }
        if self.0.state.borrow().closing {
            cursor = None;
        }
        self.present(screen, cursor);
    }
    /// The bar over selected text, its keys as the keymap has them. Copied as the button comes up, a selection on
    /// screen is one still being dragged.
    fn selection_words(&self) -> String {
        let key = |id: &str| self.0.keymap.key(id).map(|key| capitalized(&key));
        let clear = |words: &str| key("selection.clear").map(|key| format!(" · {key} {words}")).unwrap_or_default();
        if self.0.preferences.get().copy_on_select {
            format!("Selecting · view paused · let go to copy{}", clear("cancels"))
        } else {
            let copy = key("selection.copy").map(|key| format!("{key}/")).unwrap_or_default();
            format!("Selected · view paused · {copy}right-click copies{}", clear("resumes"))
        }
    }
    /// The frame out to the terminal; its screen is kept to draw the next one on.
    fn present(&self, screen: Screen, cursor: Option<Cursor>) {
        let (selected, drawn) = {
            let mut state = self.0.state.borrow_mut();
            if state.selection.as_ref().is_some_and(|s| s.screen.width != screen.width || s.screen.height != screen.height) {
                state.selection = None;
            }
            let selected = state.selection.as_ref().filter(|s| s.moved).map(|s| {
                let mut painted = s.painted();
                let footer = Rect::new(0, painted.height - 1, painted.width, 1);
                painted.fill(footer, &st::RAISED);
                painted.put(1, footer.y, &self.selection_words(), &st::DIM);
                (painted, s.screen.clone(), s.marks.clone())
            });
            let drawn = Marks { rows: std::mem::take(&mut state.text_rows), areas: std::mem::take(&mut state.select_areas) };
            (selected, drawn)
        };
        let frame = self
            .0
            .renderer
            .borrow_mut()
            .frame(selected.as_ref().map(|s| &s.0).unwrap_or(&screen), if selected.is_some() { None } else { cursor });
        // Images go up before the cells that show them, inside the frame's synchronized update so a picture taken down
        // and its cells change at once; those no longer shown are taken down.
        self.touch_images();
        let images = self.0.state.borrow_mut().images.writes();
        let sync = "\u{1b}[?2026h";
        match frame.strip_prefix(sync) {
            Some(rest) if !images.is_empty() => self.0.tty.write(&format!("{sync}{images}{rest}")),
            _ => {
                self.0.tty.write(&images);
                self.0.tty.write(&frame);
            }
        }
        // The frame kept, with what it says of its cells: a selection's own while it shows, else the one just drawn.
        let (kept, marks) = selected.map_or((screen, drawn), |(_, original, marks)| (original, marks));
        *self.0.screen.borrow_mut() = Some(kept);
        *self.0.marks.borrow_mut() = marks;
        // Between frames, the terminal's status follows what was drawn.
        if !self.0.state.borrow().closing {
            self.show_status();
        }
    }
    fn status_line(&self) -> (Style, String) {
        let state = self.0.state.borrow();
        let daw = crate::daw::words().app;
        // A chat without the DAW starts disconnected and stays so, unless setup connects it mid-session.
        if matches!(state.connection, ConnectionState::Disconnected | ConnectionState::Error) {
            (st::WARN, format!("{daw} not connected"))
        } else if state.connection == ConnectionState::Connecting {
            (st::FAINT, format!("connecting to {daw}…"))
        } else if state.focus.as_ref().is_some_and(|focus| focus.busy.is_some()) {
            // There, but answering late (a dialog is open): not "not connected".
            (st::WARN, format!("{daw} busy"))
        } else {
            (st::ACCENT, daw.to_string())
        }
    }
    fn draw_header(&self, screen: &mut Screen, columns: i32) {
        let (dot, status) = self.status_line();
        let mut start = columns - 2 - text_width(&format!("● {status}"));
        if let Some((text, dot)) = self.beat_light() {
            if start - text_width(&format!("● {text}")) - 3 > 12 {
                let at = start - 3 - text_width(&format!("● {text}"));
                screen.put(at, 0, "●", &dot);
                screen.put(at + 1, 0, &format!(" {text}"), &st::FAINT);
                start = at;
            }
        }
        let mut x = screen.put(2, 0, "Kumi", &st::TITLE);
        // Background jobs at work: a count the model's name gives way to.
        let running = self.running_jobs();
        if running > 0 {
            let jobs = format!(
                "{}{running} {}",
                if self.0.icons == IconStyle::Badges { "" } else { "◐ " },
                if running == 1 { "job" } else { "jobs" }
            );
            let at = start - 3 - text_width(&jobs);
            if at - x > 4 {
                screen.put(at, 0, &jobs, &st::ACCENT);
                start = at;
            }
        }
        let mut end = start - 2;
        let set_name = self.0.state.borrow().set_name.clone();
        if let Some(model) = self.model_label() {
            let text = truncate(&model, 36);
            let at = start - 3 - text_width(&text);
            let named = x + set_name.as_ref().map(|n| text_width(n).min(16) + 5).unwrap_or(0);
            if at - named >= 2 {
                let chosen = self.models().is_some_and(|m| m.current().model.is_some());
                let fallback = self.session().answering_fallback().is_some();
                screen.put(at, 0, &text, &if chosen && !fallback { st::FAINT } else { st::WARN });
                end = at - 3;
                // Near a plan's limit: how much is used and when it resets, before the model.
                if let Some((plan, nearly)) = self.plan_line() {
                    let at = end - text_width(&plan);
                    if at - named >= 2 {
                        screen.put(at, 0, &plan, &if nearly { st::WARN } else { st::DIM });
                        end = at - 3;
                    }
                }
            }
        }
        // How full the answering model's context is, past half (`contextMeter`), where there's room for it.
        if let Some(meter) = self.context_meter() {
            let named = x + set_name.as_ref().map(|n| text_width(n).min(16) + 5).unwrap_or(0);
            let at = end - meter.iter().map(|span| text_width(&span.text)).sum::<i32>();
            if at - named >= 2 {
                spans(screen, at, 0, &meter, None);
                end = at - 3;
            }
        }
        if let Some(name) = set_name.filter(|s| !s.is_empty()) {
            x = screen.put(x, 0, "  ·  ", &st::FAINT);
            screen.put(x, 0, &truncate(&name, (end - x).max(0)), &st::TEXT);
        }
        let live = columns - 2 - text_width(&format!("● {status}"));
        screen.put(live, 0, "●", &dot);
        screen.put(live + 1, 0, &format!(" {status}"), &st::DIM);
    }
    fn draw_conversation(&self, screen: &mut Screen, area: Rect) {
        let x = area.x + 3;
        let width = (area.width - 5).max(1);
        let now = perf_now();
        let frame = {
            let mut state = self.0.state.borrow_mut();
            let State { view, transcript, .. } = &mut *state;
            view.frame(transcript, width, area.height.max(0) as usize, now)
        };
        if let Some(next) = frame.next {
            self.wake_at(next, now);
        }
        if frame.lines.is_empty() {
            self.draw_welcome(screen, x, area.y, width, area.height);
            return;
        }
        // Scrolled up, the top row is the header's, and the content starts under it.
        let top = area.y + i32::from(frame.header.is_some());
        let mut text_rows = Vec::with_capacity(area.height.max(0) as usize);
        for (index, line) in frame.lines.iter().enumerate() {
            let y = top + index as i32;
            let row = line.row();
            let end = row.map_or(x, |row| self.draw_row(screen, row, x, y, width, area, now));
            // Where its text lies, for a copy: past the lead a wrapped row repeats, and joined to the row above when
            // that's on screen too.
            let carry = row.and_then(|row| row.carry);
            text_rows.push(TextRow {
                y,
                start: x + carry.map_or(0, |carry| carry.lead),
                end,
                carries: carry.filter(|_| index > 0).map(|carry| carry.space),
            });
        }
        if let Some(Header::Pinned { entry, rows, .. }) = &frame.header {
            // The request whose answer is in view, its first line at the top; a click goes back to it.
            if let Some(first) = rows.first() {
                let end = self.draw_row(screen, first, x, area.y, width, area, now);
                if rows.len() > 1 {
                    screen.put_in(end, area.y, "…", &Style::fg(palette::BRIGHT), area);
                }
                let entry = Rc::clone(entry);
                self.hit(area.x, area.y, area.width, move |app| {
                    let mut state = app.0.state.borrow_mut();
                    let State { view, transcript, .. } = &mut *state;
                    view.scroll_to(transcript, &entry, perf_now());
                    drop(state);
                    app.0.scheduler.request();
                });
            }
        }
        if let Some(new) = frame.new_below {
            // Today's faint hint while nothing's come in since you scrolled up; what came in, in the accent, if it did.
            let y = area.y + area.height - 1;
            let (chip, style) = if new == 0 {
                ("newer below · page down".to_string(), st::FAINT)
            } else {
                let full = format!("{new} new below · page down · ctrl+end");
                let chip = if text_width(&full) + 4 <= area.width { full } else { format!("{new} new below · ctrl+end") };
                (chip, Style::fg(palette::ACCENT))
            };
            screen.fill(Rect::new(area.x, y, area.width, 1), &st::GROUND);
            screen.put(area.x + area.width - 2 - text_width(&chip), y, &chip, &style);
            text_rows.retain(|row| row.y != y);
        }
        self.0.state.borrow_mut().text_rows = text_rows;
    }
    /// Draws a conversation row; returns the column after its text, before the time at its end.
    fn draw_row(&self, screen: &mut Screen, row: &Row, x: i32, y: i32, width: i32, clip: Rect, now: f64) -> i32 {
        if let Some(band) = &row.band {
            screen.fill(Rect::new(x - 1, y, band.width.min(width + 2), 1), &Style::bg(band.bg));
        }
        let mut column = x;
        let mut trailing = row.trailing.clone();
        if let Some(live) = &row.live {
            let end = x + width.min(46) - 7;
            match live {
                LiveRow::Header { label, since } => {
                    column = screen.put_in(column, y, "▾ ", &st::FAINT, clip);
                    column = spans(screen, column, y, &shimmer(label, now - since.unwrap_or(0.)), Some(clip));
                    if let Some(since) = since {
                        trailing = Some(sp(helpers::elapsed(now - since), st::FAINT));
                    }
                }
                LiveRow::Step { activity, since, label, doing } => {
                    let ms = now - since;
                    column = screen.put_in(column, y, "│ ", &Style::fg(palette::RULE), clip);
                    let glyph = activity_glyph(*activity, ms, self.0.icons == IconStyle::Badges);
                    column = screen.put_in(column, y, &glyph.text, &glyph.style, clip);
                    column = screen.put_in(column, y, " ", &st::DIM, clip);
                    column = spans(screen, column, y, &shimmer(label, ms), Some(clip));
                    if let Some(doing) = doing.as_ref().filter(|s| !s.is_empty()) {
                        if end - column > 4 {
                            column = screen.put_in(column, y, &truncate(&format!(" · {doing}"), end - column), &st::FAINT, clip);
                        }
                    }
                    trailing = Some(sp(helpers::elapsed(ms), st::FAINT));
                }
            }
        } else {
            column = spans(screen, column, y, &row.spans, Some(clip));
        }
        if let Some(trailing) = trailing {
            let at = x + width.min(46) - text_width(&trailing.text);
            if at > column {
                screen.put_in(at, y, &trailing.text, &trailing.style, clip);
            }
        }
        column
    }
    fn draw_welcome(&self, screen: &mut Screen, x: i32, y: i32, width: i32, height: i32) {
        let state = self.0.state.borrow();
        let ready = self.welcome_ready();
        let available = height - i32::from(ready);
        let clickable = ready && self.0.options.mouse && width >= 19;
        let mut examples = vec![];
        let heading;
        let mut rows: Vec<(String, Style, bool)> = vec![];
        let mut add = |text: String, style: Style| {
            rows.push((text, style, false));
            rows.len() - 1
        };
        if state.connection == ConnectionState::Connected && state.set_name.as_ref().is_some_and(|s| !s.is_empty()) {
            let name = state.set_name.as_ref().unwrap();
            add(format!("Kumi can see {name}."), st::DIM);
            if let Some(catch) = state.catch_up.as_ref().filter(|c| &c.set == name) {
                add(String::new(), st::TEXT);
                let when = since(catch.last_seen_at as f64, now_ms_f64());
                if catch.lines.is_empty() {
                    add(format!("Nothing changed since you were last here, {when}."), st::DIM);
                } else {
                    add(format!("Since you were last here · {when}"), st::FAINT);
                    for change in &catch.lines {
                        add(format!("  • {change}"), st::TEXT);
                    }
                    if catch.more > 0 {
                        add(format!("  and {} more {}", catch.more, if catch.more == 1 { "change" } else { "changes" }), st::FAINT);
                    }
                }
            }
            add(String::new(), st::TEXT);
            let try_it = if clickable { "Try · click to edit" } else { "Try" };
            heading = Some(add(try_it.into(), st::FAINT));
            // (a DAW Kumi only reads: a question, not a change it can't make)
            let ask = if self.can().reads_only { "Which tracks are muted?" } else { "Set the tempo to 124" };
            for prompt in ["What's on this track?", ask, "Why might my low end sound muddy?"] {
                examples.push((add(format!("“{prompt}”"), st::TEXT), prompt));
            }
        } else {
            add("Ask anything about production.".into(), st::DIM);
            add(String::new(), st::TEXT);
            heading = clickable.then(|| add("Try · click to edit".into(), st::FAINT));
            let prompt = "How do I make my kick punchier?";
            examples.push((add(format!("“{prompt}”"), st::TEXT), prompt));
        }
        add(String::new(), st::TEXT);
        let history = format!("Kumi keeps each {}'s conversations: /conversations goes back to one.", crate::daw::words().place);
        let history = if text_width(&history) <= width {
            history
        } else if width >= 34 {
            "/conversations opens past chats".into()
        } else {
            "/conversations".into()
        };
        let history_index = add(history, st::FAINT);
        if let Some(line) = library_line(state.library.as_ref()) {
            add(line, st::FAINT);
        }
        if state.willington_off {
            if let Some(words) = crate::daw::current().toggle_words() {
                add(words.off_at_start.into(), st::FAINT);
            }
        }
        if let Some(newer) = &state.newer {
            add(String::new(), st::TEXT);
            add(format!("Kumi {newer} is out · /update gets it"), st::ACCENT);
        }
        drop(state);
        let body = rows.len();
        // Along with the logo's own gap, leave at least a row above the content and one
        // below it for the shortcuts or for the edge of a panel over the welcome screen.
        if width >= LOGO_WIDTH && height >= rows.len() as i32 + LOGO_HEIGHT + 3 {
            let mut logo = LOGO_LETTERS.iter().map(|s| (s.to_string(), st::BRIGHT, true)).collect::<Vec<_>>();
            logo.extend([(String::new(), st::TEXT, false), (LOGO_RULE.into(), st::FAINT, true), (String::new(), st::TEXT, false)]);
            logo.extend(rows);
            rows = logo;
        }
        let logo_rows = rows.len() - body;
        let space = (available - rows.len() as i32).max(0);
        let mut row = y + ((height - rows.len() as i32 + 2) / 2).clamp(0, space);
        let bottom = y + available;
        let compact = rows.len() as i32 > available;
        let notes = rows[history_index + 1 + logo_rows..].iter().filter(|(text, _, _)| !text.is_empty()).count() as i32;
        for (index, (text, style, center)) in rows.iter().enumerate() {
            if row >= bottom {
                break;
            }
            let prompt = examples.iter().find(|(i, _)| i + logo_rows == index).map(|(_, prompt)| *prompt);
            if compact {
                let left = bottom - row - notes;
                // Discard blank space first, then examples, preserving library and update notices.
                if text.is_empty() || (heading == Some(index) && left < 2) || ((prompt.is_some() || index == history_index) && left <= 0) {
                    continue;
                }
            }
            let text = truncate(if !string::trim(text).is_empty() && !*center { string::trim(text) } else { text }, width);
            if !text.is_empty() {
                let at = x + ((width - text_width(&text)) / 2).max(0);
                let end = screen.put(at, row, &text, style);
                if let Some(prompt) = prompt.filter(|_| ready) {
                    self.0.state.borrow_mut().welcome.push((Rect::new(at, row, end - at, 1), super::welcome::Action::Fill(prompt)));
                }
            }
            row += 1;
        }
        if ready {
            self.welcome_shortcuts(screen, x, bottom, width);
        }
    }
    pub(super) fn flashing(&self) -> Option<ChangeRecord> {
        let state = self.0.state.borrow();
        let (id, at) = state.last_change.as_ref()?;
        if perf_now() - at >= CHANGE_FLASH_MS {
            return None;
        }
        state.records.changes().iter().find(|c| &c.id == id).cloned()
    }
    /// The frames' corners: rounded, or square where Kumi's icons are badges (the consoles whose fonts may lack arcs).
    pub(super) fn corners(&self) -> frame::Corners {
        if self.0.icons == IconStyle::Badges {
            frame::Corners::Square
        } else {
            frame::Corners::Rounded
        }
    }
    /// Which frame has the keyboard: what's open over the conversation (a list, the help), the pane (its tabs or FOCUS's
    /// tree, at its side or in the drawer), or the box. Its frame is the one lit.
    pub(super) fn keyboard(&self) -> Keyboard {
        let state = self.0.state.borrow();
        if state.overlays.top().is_some() {
            Keyboard::Overlay
        } else if self.0.tabs.inside() || state.tree_cursor.is_some() {
            Keyboard::Pane
        } else {
            Keyboard::Box
        }
    }
    /// A frame's line, lit while the keyboard is in it, in this terminal's colours.
    pub(super) fn frame_line(&self, lit: bool) -> Style {
        frame::line(lit, self.0.depth)
    }
    pub(super) fn now_line(&self) -> NowLine {
        self.now_said(true)
    }
    /// NOW's line; without `flash`, the change that just landed isn't said (the drawer shows it on a row of its own).
    pub(super) fn now_said(&self, flash: bool) -> NowLine {
        let turn = self.session().status().state;
        let state = self.0.state.borrow();
        let simple = |detail: &str, style: Style| NowLine { dot: None, label: String::new(), detail: detail.into(), style, activity: None };
        if state.closing {
            return simple("Closing…", st::DIM);
        }
        if turn == TurnState::Cancelling || state.cancelling || state.stop_requested {
            return NowLine { dot: Some(st::FAINT), label: "stopping".into(), ..simple("Stopping…", st::DIM) };
        }
        if turn == TurnState::Idle && state.turns_asked > 0 {
            return NowLine { dot: Some(st::ACCENT), label: "starting".into(), ..simple("Starting…", st::DIM) };
        }
        let now = perf_now();
        let flash = state
            .last_change
            .as_ref()
            .filter(|(_, at)| flash && now - at < CHANGE_FLASH_MS)
            .and_then(|(id, _)| state.records.changes().iter().find(|c| &c.id == id));
        let action = state.last_action.as_ref().filter(|a| now - a.at < CHANGE_FLASH_MS);
        if turn == TurnState::Running {
            // A steady dot: NOW's glyph already shows Kumi is at work.
            let dot = Some(st::ACCENT);
            let entry = state.current.as_ref().map(|e| e.borrow());
            let (steps, started, thinking) = if let Some(Entry::Assistant { steps, started_at, thinking, .. }) = entry.as_deref() {
                (steps.as_slice(), *started_at, thinking.as_ref())
            } else {
                (&[][..], None, None)
            };
            let running = steps.iter().rev().find(|s| s.state == StepState::Running);
            // Thinking between steps, with a headline: "thinking · 31s", the headline beneath.
            let thinking = thinking.filter(|_| running.is_none());
            let label =
                if let Some(goal) = state.goal.as_ref().filter(|g| matches!(g.status.state, GoalPhase::Running | GoalPhase::Starting)) {
                    format!(
                        "goal · {}gen {} · {}",
                        goal.status.best.as_ref().map(|b| format!("{}% · ", number::to_string(b.score))).unwrap_or_default(),
                        goal.status.generation,
                        helpers::clock_of(now - goal.since)
                    )
                } else if let Some(goal) =
                    state.objective.as_ref().filter(|g| g.status.state == ObjectiveState::Running && state.looping.is_none())
                {
                    format!("goal · turn {}/{} · {}", goal.status.turns + 1, goal.status.turn_budget, helpers::clock_of(now - goal.since))
                } else if let Some(looping) = &state.looping {
                    format!(
                        "loop · round {} · {} kept · {} back{} · {}",
                        looping.status.rounds,
                        looping.status.kept,
                        looping.status.reverted,
                        looping.status.next.as_ref().map(|next| format!(" · next: {}", next.to_lowercase())).unwrap_or_default(),
                        helpers::clock_of(now - looping.since)
                    )
                } else if let Some(matching) = &state.matching {
                    format!(
                        "matching · {}{}",
                        matching
                            .status
                            .best
                            .as_ref()
                            .map(|best| format!(
                                "{}{}% · ",
                                matching
                                    .status
                                    .first
                                    .filter(|first| *first != best.score)
                                    .map(|n| format!("{}→", number::to_string(n)))
                                    .unwrap_or_default(),
                                number::to_string(best.score)
                            ))
                            .unwrap_or_default(),
                        helpers::clock_of(now - matching.since)
                    )
                } else if let Some(thinking) = thinking {
                    super::usage::thinking_label(thinking, now, state.turn_changes)
                } else {
                    super::usage::working_label(state.turn_changes)
                };
            // A provider asked Kumi to wait: say why and for how long (esc still stops).
            if let Some((reason, until)) = state.retry.as_ref().filter(|(_, until)| *until > now) {
                let seconds = ((until - now) / 1000.).ceil().max(1.);
                let detail = match state.waiting_for {
                    _ if until.is_infinite() => format!("carrying on · {reason}"),
                    // A plan's limit: the answer carries on when it resets.
                    Some((WaitFor::Limit, at)) => {
                        let wall = now_ms_f64();
                        format!("carrying on at {} (in {}) · {reason}", reset_words(at, wall), helpers::span_words(at - wall))
                    }
                    Some((WaitFor::Offline, _)) => {
                        let word = match state.waiting_cause {
                            Some(NetCause::Tls) => "TLS failed",
                            // As the words say: a proxy that isn't answering, or one that answered no.
                            Some(NetCause::Proxy) if state.waiting_proxy_down => "proxy not answering",
                            Some(NetCause::Proxy) => "proxy refused",
                            _ => "offline",
                        };
                        format!("{word} · trying again in {seconds}s")
                    }
                    None => format!("retrying in {seconds}s · {reason}"),
                };
                return NowLine { dot, label, detail, style: st::DIM, activity: None };
            }
            if let Some(action) = action.filter(|a| flash.is_none() || a.at > state.last_change.as_ref().unwrap().1) {
                if action.memory
                    || running.is_none()
                    || running.is_some_and(|s| (crate::daw::presentation().acts)(s.tool.as_deref().unwrap_or("")))
                {
                    return NowLine { dot, label, detail: format!("{} {}", action.glyph, action.title), style: st::BRIGHT, activity: None };
                }
            }
            if let Some(flash) = flash.filter(|_| {
                running.is_none() || running.is_some_and(|s| (crate::daw::presentation().plan)(s.tool.as_deref().unwrap_or("")))
            }) {
                return NowLine {
                    dot,
                    label,
                    detail: format!("{} {}", if flash.state == ChangeState::Heard { "♪" } else { "✓" }, flash.title),
                    style: st::BRIGHT,
                    activity: None,
                };
            }
            if let Some(running) = running {
                let mut detail = running.doing.clone().unwrap_or_else(|| doing_label(running.tool.as_deref(), &running.label));
                // A long step away from Live can go on in the background while the producer carries on.
                if running.started_at.is_some_and(|at| now - at >= BACKGROUND_HINT_MS) {
                    if let Some(keys) = self.background_key() {
                        detail = format!("{detail} · {keys} keeps you working while this runs");
                    }
                }
                return NowLine {
                    dot,
                    label,
                    detail,
                    style: st::DIM,
                    activity: Some((activity_of(running.tool.as_deref()), running.started_at.unwrap_or(now))),
                };
            }
            if state.planning.is_some() {
                return NowLine {
                    dot,
                    label,
                    detail: "writing the plan".into(),
                    style: st::DIM,
                    activity: Some((Activity::Code, state.planning_since)),
                };
            }
            let detail = match thinking {
                Some(thinking) => thinking.headline.clone(),
                None if state.current.is_some() => "thinking".into(),
                None => state.activity.clone(),
            };
            let since = thinking.map(|t| t.since).or_else(|| steps.last().and_then(|s| s.ended_at)).or(started).unwrap_or(state.busy_since);
            return NowLine { dot, label, detail, style: st::DIM, activity: Some((Activity::Think, since)) };
        }
        if let Some(flash) = flash.filter(|_| !action.is_some_and(|a| a.at > state.last_change.as_ref().unwrap().1)) {
            // A fixed phrase's change, made with no model call.
            let instant = if state.instant_changes.contains(&flash.id) { " · instant" } else { "" };
            return simple(&format!("{} {}{instant}", if flash.state == ChangeState::Heard { "♪" } else { "✓" }, flash.title), st::BRIGHT);
        }
        if let Some(action) = action {
            return simple(&format!("{} {}", action.glyph, action.title), st::BRIGHT);
        }
        if state.watching {
            return NowLine {
                dot: Some(st::ACCENT),
                label: "watching".into(),
                ..simple(&format!("Watching your changes in {}; tell Kumi when you're done", crate::daw::words().app), st::TEXT)
            };
        }
        let jobs = state.jobs.values().filter(|status| status.state == kumi_agent::core::jobs::JobState::Running).count();
        if jobs > 0 {
            return simple(&format!("Ready · {jobs} {} running in the background", if jobs == 1 { "job" } else { "jobs" }), st::FAINT);
        }
        simple("Ready", st::FAINT)
    }
    pub(super) fn focus_lines(&self) -> Vec<(String, Style)> {
        let state = self.0.state.borrow();
        if state.connection == ConnectionState::Connected && state.set_name.as_ref().is_some_and(|s| !s.is_empty()) {
            vec![(state.set_name.clone().unwrap(), st::BRIGHT), ("Your selection will show here".into(), st::FAINT)]
        } else if state.connection == ConnectionState::Connecting || state.connection == ConnectionState::Connected && !state.observed {
            // (connected, and the first look's name not here yet: the DAW answered, and the session is still reading it)
            vec![(format!("Connecting to {}…", crate::daw::words().app), st::DIM)]
        } else {
            vec![(format!("{} isn't connected", crate::daw::words().app), st::DIM)]
        }
    }
    /// The input box, in a rounded frame as omp draws its own: what the voice is doing and the box's hint set into its
    /// top edge, its rows inside, the last of them on its bottom edge (`╰─ text ─╯`), so a line takes two rows.
    fn draw_composer(
        &self,
        screen: &mut Screen,
        box_: Rect,
        layout: &EditorLayout,
        visible: i32,
        menu: &super::complete::Menu,
        progress: bool,
    ) -> Cursor {
        let x = box_.x + frame::INSET;
        let width = Self::box_text(box_.width);
        let (top, bottom) = (box_.y, box_.y + box_.height - 1);
        // Its rows, with the cell after them the cursor takes at a full row's end.
        let inside = Rect::new(x, top + 1, width + 1, visible);
        let first = (layout.cursor_row as i32 - visible + 1).min(layout.rows.len() as i32 - visible).max(0);
        let voice = self.0.voice.as_ref().and_then(|v| v.view(perf_now()));
        let busy = self.working();
        // What the producer just did took, said for a moment in the hint's place.
        let toast = self.toasted(perf_now());
        // The top overlay's own words, while one is open: asked before the state is borrowed, which an overlay may read.
        // A list's own words stay over a toast: a countdown to Kumi's pick can't wait for it to go.
        let opened = self.0.state.borrow().overlays.top();
        let overlay_hint = opened.as_ref().map(|opened| opened.borrow().hint(self));
        let toast = toast.filter(|_| !opened.is_some_and(|opened| opened.borrow().hint_stays(self)));
        // The box has the keyboard unless what's open over the conversation, or the pane, has it.
        let lit = self.keyboard() == Keyboard::Box;
        frame::border(screen, box_, &self.frame_line(lit), self.corners());
        screen.fill(Rect::new(box_.x + 2, bottom, box_.width - 4, 1), &st::GROUND);
        let state = self.0.state.borrow();
        // A message past what the session takes at once says so in the box's edge, before enter would.
        let toast = toast.or_else(|| {
            let len = state.editor.expanded_len();
            (len > MAX_MESSAGE && state.search.is_none()).then(|| {
                (
                    format!("{}: one message takes up to {}, send part of it", size_words(len as u64), size_words(MAX_MESSAGE as u64)),
                    NoticeTone::Warn,
                )
            })
        });
        if state.search.is_some() {
            let shown: Vec<String> = layout.rows.iter().skip(first as usize).take(visible as usize).cloned().collect();
            self.draw_search(screen, x, top + 1, &shown, inside);
        } else if state.editor.is_empty() {
            let placeholder = voice.as_ref().map(|v| v.placeholder.clone()).unwrap_or_else(|| {
                if busy && (state.current.is_some() || state.pending_turn) {
                    "Tell Kumi more while it works".into()
                } else if state.connection == ConnectionState::Connected {
                    format!("Ask Kumi about your {}", crate::daw::words().place)
                } else {
                    "Ask Kumi anything".into()
                }
            });
            screen.put(x, top + 1, &truncate(&placeholder, width), &st::FAINT);
        } else {
            for (index, row) in layout.rows.iter().skip(first as usize).take(visible as usize).enumerate() {
                screen.put_in(x, top + 1 + index as i32, row, &st::BRIGHT, inside);
            }
        }
        // The box's own hints say its keys as the keymap has them.
        let hint = if let Some((text, _)) = &toast {
            text.clone()
        } else if let Some(hint) = overlay_hint {
            hint
        } else if state.search.is_some() {
            self.search_hint(width)
        } else if let Some(hint) = menu.hint(self, width) {
            hint
        } else if let Some(voice) = &voice {
            voice.hint.clone()
        } else if state.stop_requested || state.cancelling {
            "Stopping…".into()
        } else if busy && !state.editor.is_empty() && !is_command(string::trim(&state.editor.text())) {
            let turn = state.current.is_some() || state.pending_turn;
            let own = turn && state.needs_own_turn();
            let hint = if own {
                self.keys_hint(&[(&["composer.send"], "sends after the answer"), (&["app.stop"], "stops")])
            } else if turn {
                self.keys_hint(&[(&["composer.send"], "sends now"), (&["composer.send-after"], "after"), (&["app.stop"], "stops")])
            } else {
                self.keys_hint(&[(&["composer.send"], "sends when ready")])
            };
            if text_width(&hint) <= width {
                hint
            } else if own || !turn {
                self.keys_hint(&[(&["composer.send"], "to queue")])
            } else {
                let hint = self.keys_hint(&[(&["composer.send"], "now"), (&["composer.send-after"], "after")]);
                if text_width(&hint) <= width {
                    hint
                } else {
                    self.keys_hint(&[(&["composer.send-after"], "to queue")])
                }
            }
        } else if busy && progress {
            self.progress_keys(width)
        } else if busy {
            self.keys_hint(&[(&["app.stop"], "to stop")])
        } else if !state.attachments.is_empty() {
            let hint = if state.editor.is_empty() {
                self.keys_hint(&[(&["composer.files"], "files"), (&[], "type a message")])
            } else {
                self.keys_hint(&[(&["composer.files"], "files"), (&["composer.send"], "to send")])
            };
            if text_width(&hint) <= width {
                hint
            } else {
                self.keys_hint(&[(&["composer.files"], "files")])
            }
        } else if state.stash.is_some() && state.editor.is_empty() {
            self.keys_hint(super::composer::STASH_HINT)
        } else if self.0.voice.is_some() && state.editor.is_empty() {
            self.keys_hint(&[(&["voice.talk"], "to talk")])
        } else {
            self.keys_hint(&[(&["composer.send"], "to send")])
        };
        // What the voice is doing at the edge's left, the hint at its right: a toast that doesn't fit is cut short, a
        // hint that doesn't is left out.
        let after = frame::left_words(screen, box_, top, voice.as_ref().map_or(&[][..], |voice| &voice.status));
        let said = match &toast {
            Some((_, tone)) => {
                sp(truncate(&hint, frame::right_room(box_, after)), if *tone == NoticeTone::Warn { st::WARN } else { st::ACCENT })
            }
            None => sp(hint, st::FAINT),
        };
        frame::right_words(screen, box_, top, &[said], after);
        Cursor { x: x + layout.cursor_column, y: top + 1 + layout.cursor_row as i32 - first }
    }
    /// The `/` and `@` menu, in a frame over the box: each row's name (a command's after its icon), and what it says.
    fn draw_menu(&self, screen: &mut Screen, box_top: i32, left: i32, menu: super::complete::Menu) {
        use super::complete::Menu;
        if menu.is_empty() {
            return;
        }
        // As many as fit in the frame above the box (from the screen's second row), the one chosen among them: a full
        // session has more commands than a short screen has rows. What's out of sight is said in the frame's edges.
        let fits = (box_top - 4).max(0) as usize;
        if fits == 0 {
            return;
        }
        let selected = self.0.state.borrow().menu_index.min(menu.len() - 1);
        let shown = menu.len().min(fits);
        let first = if selected < shown { 0 } else { selected + 1 - shown };
        // Each row's icon, name, and what it says beside it: a command's what it does, where it's the one chosen; a
        // word's what it is, on every row (a conversation's when and where, a palette's sounds).
        let rows: Vec<(Option<Span>, &str, Option<String>)> = match &menu {
            Menu::Commands(found) => found
                .iter()
                .map(|item| (command_icon(item.command, self.0.icons), item.command.name, Some(super::input::about(item.command))))
                .collect(),
            Menu::Words { offered, .. } => offered
                .iter()
                .map(|item| (None, item.candidate.label.as_str(), Some(item.candidate.about.clone()).filter(|about| !about.is_empty())))
                .collect(),
            // What `@` names: its name, then what it is in the DAW's words and where it is.
            Menu::References { rows, .. } => rows
                .iter()
                .map(|row| {
                    let detail = row.detail.as_deref().map(|detail| format!(" · {detail}")).unwrap_or_default();
                    (None, row.label.as_str(), Some(format!("{}{detail}", kind_word(row.kind))))
                })
                .collect(),
        };
        let words = matches!(menu, Menu::Words { .. } | Menu::References { .. });
        let marks = if rows.iter().any(|(icon, ..)| icon.is_some()) { 2 } else { 0 };
        // Wider by the icons, where there's room: what a command does keeps its room beside them.
        let width = super::draw_panel::panel_width(70 + marks, left);
        let longest = match &menu {
            Menu::Commands(_) => kumi_agent::core::commands::COMMANDS.iter().map(|c| c.name.len()).max().unwrap_or(0) as i32,
            Menu::Words { .. } | Menu::References { .. } => rows.iter().map(|(_, label, _)| text_width(label)).max().unwrap_or(0).min(28),
        };
        let about = frame::INSET + marks + longest + 2;
        let area = Rect::new(0, box_top - 3 - shown as i32, width + 2, shown as i32 + 2);
        frame::border(screen, area, &self.frame_line(true), self.corners());
        self.cover(area);
        self.shut_out(area);
        let (top, bottom) = (area.y, area.y + area.height - 1);
        // A drag over it copies what's inside its frame, from where its rows start.
        self.0.state.borrow_mut().select_areas.insert(0, Rect::new(frame::INSET, top + 1, width - frame::INSET, shown as i32));
        if first > 0 {
            frame::right_words(screen, area, top, &[sp(format!("↑ {first} more"), st::FAINT)], area.x + 2);
        }
        let below = menu.len() - first - shown;
        if below > 0 {
            frame::right_words(screen, area, bottom, &[sp(format!("↓ {below} more"), st::FAINT)], area.x + 2);
        }
        for (row, (index, (icon, label, said))) in rows.iter().enumerate().skip(first).take(shown).enumerate() {
            let y = top + 1 + row as i32;
            let chosen = index == selected;
            if chosen {
                screen.fill(Rect::new(1, y, width, 1), &st::SELECTED);
            }
            let mut x = frame::INSET;
            if let Some(icon) = icon {
                x = screen.put(x, y, &icon.text, &icon.style);
            }
            // In a narrow window the label and what it says stop two cells inside the frame, as the rows start.
            screen.put(x, y, &truncate(label, (about - x - 2).min(width - 1 - x).max(1)), &if chosen { st::ACCENT } else { st::TEXT });
            if let Some(said) = said.as_ref().filter(|_| (chosen || words) && about < width - 1) {
                screen.put(about, y, &truncate(said, width - 1 - about), &if chosen { st::BRIGHT } else { st::FAINT });
            }
        }
        let area = Rect::new(1, top + 1, width, shown as i32);
        let mut state = self.0.state.borrow_mut();
        let (line, cursor) = (state.editor.text(), state.editor.cursor());
        state.menu_window = Some(super::complete::MenuWindow { area, first, menu, line, cursor });
    }
}

/// What a thing `@` names is, in the DAW's words: its devices are "FX" in REAPER and "DSP" in Renoise.
fn kind_word(kind: kumi_agent::core::references::CandidateKind) -> String {
    use kumi_agent::core::references::CandidateKind;
    match kind {
        CandidateKind::Track => "track".into(),
        CandidateKind::Device => {
            let word = (crate::daw::view().heading)(kumi_agent::core::view::BodyKind::Tree);
            if word.chars().all(|letter| letter.is_uppercase()) {
                word.into()
            } else {
                word.to_lowercase()
            }
        }
        CandidateKind::Instrument => "instrument".into(),
        CandidateKind::Clip => "clip".into(),
        CandidateKind::Sample => "sound".into(),
        CandidateKind::Palette => "palette".into(),
        CandidateKind::Technique => "technique".into(),
    }
}
