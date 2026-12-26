//! The help: every key and command, in sections, opened by /help or by `?` on an empty box. Each row is a key with what
//! it does beside it, wrapped to the panel's width so all of it shows at any size; ↑↓, the pages, home and end scroll it.
use super::super::keymap::{action, label, Keymap};
use super::super::{
    icons::{command_icon, IconStyle},
    render::Cursor,
    width::{text_width, truncate_left},
    wrap::{wrap, Span},
};
use super::draw_panel::Line;
use super::drawing::{sp, st};
use super::input::about;
use super::*;
use crate::has::Has;
use kumi_agent::core::commands::{named, COMMANDS};
use unicode_segmentation::UnicodeSegmentation;

/// The widest the keys column gets: a key wider than this has what it does on the rows under it.
const KEYS_MOST: i32 = 18;
/// What a key does goes beside it while it has this much room; on a narrower panel, under it.
const BESIDE_LEAST: i32 = 24;

/// A section of the help: its heading, then its keys (or commands), each with what it does.
pub(super) struct HelpSection {
    pub title: &'static str,
    pub rows: Vec<(String, String)>,
}

/// The help's sections: the keys that work in this session (`has`) as `keymap` binds them, in the DAW's words (`app`),
/// the pane's `tabs`, and the commands the `/` menu offers, each with what it says of itself.
pub(super) fn help_sections(has: Has, keymap: &Keymap, app: &str, tabs: &[String], commands: Vec<(String, String)>) -> Vec<HelpSection> {
    let row = |keys: &str, does: &str| vec![(keys.to_string(), does.to_string())];
    // The actions a row has said, as written or with keys.json's keys, so each is said once.
    let said: RefCell<Vec<&str>> = RefCell::default();
    // A row about Kumi's actions `ids`: as written while they have their own keys. While keys.json gives any of them
    // others, a row for each action with keys, which says its keys and what it does; an action with none has no row.
    // Either way they're said, and a later row about one of them doesn't say it again.
    let keyed = |ids: &[&'static str], keys: &str, does: &str| -> Vec<(String, String)> {
        if !ids.iter().any(|id| keymap.rebound(id)) {
            said.borrow_mut().extend_from_slice(ids);
            return if keys.is_empty() { vec![] } else { vec![(keys.to_string(), does.to_string())] };
        }
        let mut rows = vec![];
        for &id in ids {
            if said.borrow().contains(&id) {
                continue;
            }
            said.borrow_mut().push(id);
            let keys: Vec<String> = keymap.keys(id).into_iter().map(label).collect();
            if let (false, Some(action)) = (keys.is_empty(), action(id)) {
                rows.push((keys.join("  "), action.does.to_string()));
            }
        }
        rows
    };
    // Another of an action's rows, saying what it does somewhere particular: it goes when the action's keys are
    // keys.json's, which the action's own row says.
    let also = |id: &str, keys: &str, does: &str| -> Vec<(String, String)> {
        if keymap.rebound(id) {
            vec![]
        } else {
            vec![(keys.to_string(), does.to_string())]
        }
    };
    let mut send = vec![
        keyed(&["composer.send"], "enter", "Send. While Kumi works, it reads your message after the step under way"),
        keyed(&["composer.send-after"], "tab", "While Kumi works: send it after the answer instead; it waits above the box"),
        keyed(&["composer.take-back-waiting"], "alt+↑", "Take the last waiting message back into the box"),
        keyed(&["composer.new-line"], "ctrl+j  alt+enter", "A new line (shift+enter too, where the terminal tells it apart)"),
        keyed(&["composer.up", "composer.down"], "↑ ↓", "The box's lines, then what you sent before"),
        // A row whose words name other actions' keys (here the search's) is keyed by those actions too: once keys.json
        // gives any of them others, each says its own.
        keyed(
            &["composer.history-search", "search.back", "search.older", "search.newer", "search.clear", "search.take", "search.cancel"],
            "ctrl+r",
            "Search past messages. ↑ or ctrl+r finds an older match, ↓ a newer one. ctrl+u clears the search, enter uses the \
             message, esc goes back to your draft",
        ),
    ];
    if has.fronts.voice {
        send.push(keyed(
            &["voice.talk", "voice.send", "voice.drop"],
            "ctrl+t",
            "Talk instead of typing: press it again to stop, or hold it while you talk. What you said lands in the box; \
             enter stops and sends at once, and esc drops it",
        ));
    }
    if has.can.attachments {
        send.push(keyed(
            &["app.paste-picture"],
            "ctrl+v",
            "Add the picture on the clipboard to your next message; files dragged in go with it too",
        ));
        send.push(keyed(&["composer.files"], "f3", "Review attached files and remove one from the draft"));
        send.push(keyed(&["composer.take-back-file"], "backspace", "In an empty box, take back the last file added"));
    }
    if has.can.jobs {
        send.push(keyed(
            &["app.background"],
            "ctrl+b",
            &format!("Move a slow step that doesn't use {app} (a video, pages) to the background, and carry on; in tmux, press it twice"),
        ));
    }
    let mut around = vec![
        keyed(
            &["conversation.page-up", "conversation.page-down"],
            "page up  page down",
            if has.mouse {
                "Scroll the conversation; the mouse wheel too (over the tabs, it scrolls them)"
            } else {
                "Scroll the conversation"
            },
        ),
        keyed(&["conversation.start"], "ctrl+home", "The start of the conversation"),
        keyed(&["conversation.latest"], "ctrl+end", "Back to the latest"),
        keyed(
            &[
                "conversation.details",
                "details.search",
                "details.previous-request",
                "details.next-request",
                "details.print",
                "details.edit",
            ],
            "ctrl+o",
            "Follow the conversation live or read earlier steps and answers. / searches, { } jump between requests, \
             [ prints to scrollback, v opens your editor",
        ),
    ];
    if has.mouse {
        if has.copy_on_select {
            around.push(row("drag", "Copy text as you let go; double-click for a word, triple-click for a line"));
        } else {
            // While keys.json gives the selection's keys others, drag keeps a row in words, and a row each says the keys.
            let selection = ["selection.copy", "selection.clear"];
            if selection.iter().any(|id| keymap.rebound(id)) {
                around.push(row("drag", "Select text (double-click for a word, triple-click for a line); a right-click copies it"));
            }
            around.push(keyed(
                &selection,
                "drag",
                "Select text (double-click for a word, triple-click for a line); ctrl+c or a right-click copies it, and esc \
                 clears it",
            ));
        }
        around.push(row("shift+drag", "Your terminal's own selection (option+drag in iTerm2)"));
    } else {
        around.push(row("drag", "The mouse is your terminal's (\"mouse\": \"off\"), so its own selection copies"));
    }
    around.push(keyed(&["app.redraw"], "ctrl+l", "Draw the screen again"));
    let mut pane = vec![
        keyed(
            &["pane.toggle"],
            "ctrl+\\",
            "Below 100 columns, open or close the drawer; at full width, put the side pane away or bring it back; below 24 \
             rows, the same for the two-line strip",
        ),
        // The words name the tabs' own keys too: while keys.json gives any of them others, a row each says its keys.
        keyed(
            &["pane.tabs", "tabs.next", "tabs.up", "tabs.down", "tabs.page-up", "tabs.page-down", "tabs.leave"],
            "shift+tab",
            &format!("Into the tabs ({}), then on to the next: ↑↓ and page up/down move, esc or tab comes back", tabs.join(", ")),
        ),
        keyed(
            &["tabs.open"],
            "enter",
            if has.can.jobs {
                "In the tabs: open a change's picture or a job; on what Kumi kept, forget it"
            } else {
                "In the tabs: open a change's picture; on what Kumi kept, forget it"
            },
        ),
        row("→  space", "On a change: open its picture; ← closes it"),
        row("u", "On a change with its picture open: undo it"),
    ];
    if has.can.jobs {
        pane.push(row("x", "On a running job: stop it"));
    }
    if has.can.palette {
        pane.push(row("space  x", "On a sound in PALETTE: play it, or take it out"));
        pane.push(row("space  r  k  x", "On a sound made in PALETTE (MAKE's rows make one): play it, make another, keep it, let it go"));
    }
    pane.extend([
        // So do the tree's.
        keyed(
            &["pane.tree", "tree.up", "tree.down", "tree.pin", "tree.leave"],
            "tab",
            &format!("Into the tree in FOCUS, at {app}'s selection: ↑↓ move, enter pins a row so what you ask is about it, esc or tab comes back"),
        ),
        also("app.stop", "esc", if has.mouse { "Unpin what's pinned (× beside it does too)" } else { "Unpin what's pinned" }),
    ]);
    if has.mouse {
        pane.push(vec![(
            "click".to_string(),
            format!(
                "undo or forget at a row's end; a change's words open its picture{}, a row in FOCUS's tree pins it, and a tab's \
                 name shows that tab",
                if has.can.jobs { ", a job's open the job" } else { "" }
            ),
        )]);
    }
    let edit = vec![
        keyed(
            &["composer.left", "composer.right", "composer.word-left", "composer.word-right"],
            "← →",
            "Along the line; with alt or ctrl, a word at a time (alt+b, alt+f too)",
        ),
        keyed(&["composer.line-start", "composer.line-end"], "home  end", "The start or end of the line (ctrl+a, ctrl+e too)"),
        keyed(&["composer.backspace"], "backspace", "Delete the character before the cursor"),
        keyed(&["composer.delete"], "delete", "Delete the character after it (ctrl+d too)"),
        keyed(&["composer.cut-word"], "ctrl+w", "Cut the word before the cursor (alt+backspace and ctrl+backspace too)"),
        keyed(&["composer.cut-to-end"], "ctrl+k", "Cut to the end of the line"),
        keyed(&["composer.cut-to-start"], "ctrl+u", "Cut to the start of the line"),
        keyed(
            &["composer.yank", "composer.yank-earlier"],
            "ctrl+y",
            "Put back what you cut last (cuts in a row come back together); alt+y right after swaps it for the cut before",
        ),
        keyed(
            &["composer.undo"],
            "ctrl+-  ctrl+_",
            "Undo in the box: a run of typing or deleting, a paste, a cut or what you dictated at a time; ctrl+_ where ctrl+- \
             zooms the terminal",
        ),
        keyed(
            &["composer.editor", "composer.undo"],
            "ctrl+g",
            "Open the draft in your own editor (VISUAL or EDITOR); what you save comes back into the box, and ctrl+- takes it \
             back",
        ),
        keyed(&["composer.stash"], "ctrl+s", "Put the draft aside, with its files; in an empty box, bring it back"),
    ];
    let mut stop =
        vec![keyed(&["app.stop"], "esc", "Stop Kumi's answer: the steps it finished stay, and waiting messages go back into the box")];
    if has.can.slots {
        stop.push(also("app.stop", "esc", "A /slots check under way stops first"));
    }
    stop.extend([
        keyed(
            &["app.interrupt", "composer.up", "composer.undo"],
            "ctrl+c",
            "Stop Kumi; when it isn't working, clear the box (↑ or ctrl+- brings the words back), then quit",
        ),
        keyed(&["app.quit"], "ctrl+d", "Quit, from an empty box while Kumi isn't working"),
        row(
            "/undo",
            if has.mouse {
                "Undo Kumi's last change; undo at the end of a HISTORY row takes back that one"
            } else {
                "Undo Kumi's last change"
            },
        ),
    ]);
    if has.can.take_back {
        stop.push(keyed(
            &["app.take-back"],
            "esc esc",
            "From an empty box while Kumi isn't working: your requests, newest first, with how many changes each made. Choose \
             one to take it back with each one after it (first Kumi lists the changes it can't undo), or to carry on from \
             before it in a copy",
        ));
        stop.push(row(
            "/takeback",
            "Take back your last request (/takeback 3, your last three): Kumi undoes its changes, newest first, and its words \
             come back to the box to change and send again",
        ));
    }
    // The / and @ menus' keys are the menu's actions'. While keys.json gives any of them others, / and @ keep rows of
    // their own, and a row each says the menu's keys.
    let menu = ["menu.up", "menu.down", "list.page-up", "list.page-down", "menu.complete", "menu.run", "menu.close"];
    let rebound = menu.iter().any(|id| keymap.rebound(id));
    let mut listed = vec![
        if rebound { row("/", "Commands and their words") } else { vec![] },
        keyed(
            &menu,
            "/",
            if has.mouse {
                "Commands. ↑↓ or page up/down to move, tab or click to fill, enter to run, esc to close"
            } else {
                "Commands. ↑↓ or page up/down to move, tab to fill, enter to run, esc to close"
            },
        ),
        row(
            "@",
            if rebound {
                "Name a track, a device, a sound, a palette or a technique exactly"
            } else {
                "Name a track, a device, a sound, a palette or a technique exactly: ↑↓ choose, tab or enter puts it in, esc \
                 closes"
            },
        ),
        row("?", "This help, from an empty box"),
        keyed(&["app.help"], "f1", "Open the help"),
        keyed(&["help.find"], "ctrl+f", "Search the help by key, command or description"),
        keyed(&["app.settings"], "f2", "Open settings without losing the draft"),
    ];
    listed.extend(commands.into_iter().map(|command| vec![command]));
    let section = |title, rows: Vec<Vec<(String, String)>>| HelpSection { title, rows: rows.into_iter().flatten().collect() };
    vec![
        section("Send and steer", send),
        section("Move around", around),
        section("The pane", pane),
        section("Edit", edit),
        section("Stop and take back", stop),
        section("Commands", listed),
    ]
}

/// The help's rows at `width` cells: each section's heading, then each key with what it does beside it, in one column
/// the whole help through and wrapped under itself, with a blank row between sections. A command's row starts with its
/// icon, as the `/` menu shows it (where `icons` draws glyphs). Where there's too little room beside the keys, what a
/// key does goes under it. No row runs past `width` (5 cells or more: a panel is never narrower), and nothing is cut.
fn help_rows(sections: &[HelpSection], width: i32, icons: IconStyle, headings: bool) -> Vec<Vec<Span>> {
    let width = width.max(1);
    let text = |line: &[Span]| line.iter().map(|span| span.text.as_str()).collect::<String>();
    let pad = |cells: i32| " ".repeat(cells.max(0) as usize);
    let icon = |key: &str| named(key).filter(|command| command.name == key).and_then(|command| command_icon(command, icons));
    let shown = |key: &str| text_width(key) + icon(key).map_or(0, |icon| text_width(&icon.text));
    let keys = sections.iter().flat_map(|section| &section.rows).map(|(keys, _)| shown(keys)).max().unwrap_or(0).min(KEYS_MOST);
    let beside = width - keys - 4 >= BESIDE_LEAST;
    // Where what a key does starts, and how much room it has.
    let column = if beside { keys + 4 } else { 4 };
    let mut rows: Vec<Vec<Span>> = vec![];
    for (at, section) in sections.iter().enumerate() {
        if headings {
            if at > 0 {
                rows.push(vec![]);
            }
            rows.extend(wrap(&[sp(section.title, st::LABEL)], width));
        }
        for (key, does) in &section.rows {
            let words: Vec<String> = wrap(&[sp(does, st::TEXT)], (width - column).max(1)).iter().map(|line| text(line)).collect();
            let mark = icon(key);
            if beside && shown(key) <= keys {
                for (index, line) in words.iter().enumerate() {
                    rows.push(if index == 0 {
                        let mut row = vec![sp("  ", st::BRIGHT)];
                        row.extend(mark.clone());
                        row.extend([sp(format!("{key}{}", pad(keys - shown(key))), st::BRIGHT), sp(format!("  {line}"), st::TEXT)]);
                        row
                    } else {
                        vec![sp(format!("{}{line}", pad(column)), st::TEXT)]
                    });
                }
            } else {
                let spans: Vec<Span> = mark.into_iter().chain([sp(key, st::BRIGHT)]).collect();
                for line in wrap(&spans, (width - 2).max(1)) {
                    rows.push(std::iter::once(sp("  ", st::BRIGHT)).chain(line).collect());
                }
                rows.extend(words.iter().map(|line| vec![sp(format!("{}{line}", pad(column)), st::TEXT)]));
            }
        }
    }
    rows
}

impl TuiApp {
    /// F1 works even with an unfinished request.
    pub(super) fn open_help(&self, filter: &str) {
        self.0.tabs.leave();
        self.0.state.borrow_mut().tree_cursor = None;
        let mut panel = HelpPanel::default();
        if !filter.is_empty() {
            panel.return_to = Some(0);
            panel.append(self, filter);
        }
        self.open_overlay(panel);
    }
}

/// Compare before wrapping so a key or a phrase split over several rows is still searchable.
fn filter_help(sections: &mut Vec<HelpSection>, query: &str) -> usize {
    if !query.trim().is_empty() {
        let matches = crate::has::help_filter(query);
        // An exact command or shortcut should come before incidental mentions in other rows.
        let exact = |key: &str| {
            key.eq_ignore_ascii_case(query.trim()) || key.strip_prefix('/').is_some_and(|name| name.eq_ignore_ascii_case(query.trim()))
        };
        for section in &mut *sections {
            section.rows.retain(|(key, does)| matches(&format!("{} {key} {does}", section.title)));
            section.rows.sort_by_key(|(key, _)| !exact(key));
        }
        sections.retain(|section| !section.rows.is_empty());
        sections.sort_by_key(|section| !exact(&section.rows[0].0));
    }
    sections.iter().map(|section| section.rows.len()).sum()
}

/// Reuse the wrapped rows while the conversation behind the help is updating.
struct HelpPage {
    width: i32,
    headings: bool,
    has: Has,
    tabs: Vec<String>,
    matches: usize,
    query: String,
    rows: Vec<Vec<Span>>,
}

#[derive(Default)]
pub(super) struct HelpPanel {
    scroll: i32,
    shown: i32,
    most: i32,
    page: Option<HelpPage>,
    /// Where to go back to when the filter closes. None outside search.
    return_to: Option<i32>,
    query: String,
}

impl HelpPanel {
    pub(super) fn scope(&self) -> Scope {
        if self.return_to.is_some() {
            Scope::HelpSearch
        } else {
            Scope::Help
        }
    }

    fn append(&mut self, app: &TuiApp, text: &str) {
        // Keep joined characters whole for backspace. Only the cleaned words reach the screen.
        self.query.push_str(text);
        clean_query(&mut self.query, &app.0.state.borrow().secrets);
        if let Some((end, _)) = self.query.grapheme_indices(true).nth(256) {
            self.query.truncate(end);
        }
        self.changed();
    }

    fn changed(&mut self) {
        self.scroll = 0;
        self.page = None;
    }

    fn prepare(&mut self, app: &TuiApp, width: i32, headings: bool) {
        let has = app.has();
        let tabs: Vec<String> = app.0.tabs.titles().into_iter().map(|(_, title, _)| title).collect();
        if self.page.as_ref().is_some_and(|page| page.width == width && page.headings == headings && page.has == has && page.tabs == tabs) {
            return;
        }
        let commands = COMMANDS.iter().filter(|command| has.offers(command)).map(|command| (command.name.into(), about(command)));
        let mut sections = help_sections(has, &app.0.keymap, crate::daw::words().app, &tabs, commands.collect());
        let query = app.clean(&self.query, usize::MAX).replace(['\n', '\r', '\t'], " ");
        let matches = filter_help(&mut sections, &query);
        let rows = if matches == 0 { vec![vec![sp("No matches", st::FAINT)]] } else { help_rows(&sections, width, app.0.icons, headings) };
        self.page = Some(HelpPage { width, headings, has, tabs, matches, query, rows });
    }
    /// Resolve one chord. A typed character with no action still belongs to the editor.
    fn act(&mut self, app: &TuiApp, event: &InputEvent) -> Option<Handled> {
        let page = (self.shown - 1).max(1);
        let mut actions = app.actions(self.scope(), event);
        // With search-drop unbound and only a printable close key, every exit would type into the
        // query. Keep an unused Esc as a way back to the normal help keys.
        if self.return_to.is_some()
            && actions.is_empty()
            && matches!(event, InputEvent::Key { name, .. } if name == "escape")
            && app.0.keymap.key("help.search-drop").is_none()
        {
            actions.push("help.search-drop");
        }
        for id in actions {
            let scroll = match id {
                "help.find" => {
                    self.return_to = Some(self.scroll);
                    return Some(Handled::Kept);
                }
                "help.search-drop" => {
                    self.query.clear();
                    self.page = None;
                    self.scroll = self.return_to.take().unwrap_or_default();
                    return Some(Handled::Kept);
                }
                "help.search-erase" | "help.search-clear" => {
                    if id == "help.search-clear" {
                        self.query.clear();
                    } else if let Some((at, _)) = self.query.grapheme_indices(true).next_back() {
                        self.query.truncate(at);
                    }
                    self.changed();
                    return Some(Handled::Kept);
                }
                "help.close" => return Some(Handled::Close),
                "help.up" => self.scroll - 1,
                "help.down" => self.scroll + 1,
                "help.page-up" => self.scroll - page,
                "help.page-down" => self.scroll + page,
                "help.top" => 0,
                "help.end" => self.most,
                _ => continue,
            };
            self.scroll = scroll.clamp(0, self.most);
            return Some(Handled::Kept);
        }
        None
    }
}

impl Overlay<TuiApp> for HelpPanel {
    /// The terminal can deliver a remapped key and the text following it in one read.
    /// Text after a find key belongs to the query, text after a close key to the draft.
    fn handle(&mut self, app: &TuiApp, event: InputEvent) -> Handled {
        match event {
            InputEvent::Text { text } => {
                for (at, ch) in text.char_indices() {
                    if self.return_to.is_some() {
                        self.append(app, &text[at..]);
                        break;
                    }
                    match self.act(app, &InputEvent::text(&ch.to_string())) {
                        Some(Handled::Kept) => continue,
                        Some(Handled::Close) if at + ch.len_utf8() < text.len() => {
                            return Handled::Pass(InputEvent::text(&text[at + ch.len_utf8()..]));
                        }
                        Some(result) => return result,
                        None => return Handled::Pass(InputEvent::text(&text[at..])),
                    }
                }
                Handled::Kept
            }
            InputEvent::Paste { ref text } if self.return_to.is_some() => {
                self.append(app, text);
                Handled::Kept
            }
            InputEvent::Paste { .. } => Handled::Pass(event),
            _ => self.act(app, &event).unwrap_or(Handled::Kept),
        }
    }

    /// Its title, then the rows that fit from under the header down to the box. How far it has scrolled is said beside
    /// the title, so no row loses its end to it. It's read rather than chosen from, so it takes more of a wide window
    /// than other panels, and less of it wraps.
    fn draw(&mut self, app: &TuiApp, screen: &mut Screen, area: Area) -> Option<Cursor> {
        let width = super::draw_panel::panel_width(100, area.boxed);
        let inner = width - 4;
        let room = (area.box_top - 7).max(3).min((area.box_top - 4).max(1));
        self.prepare(app, inner, room > 2 || self.return_to.is_none());
        let page = self.page.as_ref().expect("just prepared");
        let rows = &page.rows;
        (self.shown, self.most) = (room.min(rows.len() as i32), (rows.len() as i32 - room).max(0));
        self.scroll = self.scroll.clamp(0, self.most);
        let (above, below) = (self.scroll, self.most - self.scroll);
        let more = match (above > 0, below > 0) {
            (true, true) => Some(format!("↑ {above} · ↓ {below} more")),
            (true, false) => Some(format!("↑ {above} more")),
            (false, true) => Some(format!("↓ {below} more")),
            (false, false) => None,
        };
        let mut title = Line::new("Keys and commands", st::TITLE);
        if self.return_to.is_some() {
            let arrows = match (above > 0, below > 0) {
                (true, true) => " ↑↓",
                (true, false) => " ↑",
                (false, true) => " ↓",
                (false, false) => "",
            };
            let found = match (inner < 35, page.matches) {
                (true, n) => format!("{n}{arrows}"),
                (false, 1) => format!("1 match{arrows}"),
                (_, n) => format!("{n} matches{arrows}"),
            };
            let room = inner - text_width(&found) - 2;
            let label = if room >= 12 { "Find: " } else { "/" };
            let query = truncate_left(&page.query, room - text_width(label) - 1);
            title.text = format!("{label}{query}▏");
            title.right = Some(sp(found, st::FAINT));
        } else if inner < 40 {
            title.text = "Help".into();
            title.right = Some(sp(format!("{}/{}", above + self.shown, rows.len()), st::FAINT));
        } else {
            title.right = more.map(|more| sp(more, st::FAINT));
        }
        let mut lines = vec![title];
        for row in rows.iter().skip(self.scroll as usize).take(room as usize) {
            let mut line = Line::new("", st::TEXT);
            line.spans = Some(row.clone());
            lines.push(line);
        }
        app.draw_lines(screen, area.box_top, width, &lines, None)
    }
    fn hint(&self, app: &TuiApp) -> String {
        let search = self.return_to.is_some();
        let room = app.input_width();
        let long = if search {
            app.keys_hint(&[(&["help.search-clear"], "clear"), (&["help.search-drop"], "back")])
        } else {
            app.keys_hint(&[(&["help.find"], "find"), (&["help.up", "help.down"], "to scroll"), (&["help.close"], "to close")])
        };
        if text_width(&long) <= room {
            long
        } else if search {
            app.keys_hint(&[(&["help.search-drop"], "back")])
        } else {
            let short = app.keys_hint(&[(&["help.find"], "find"), (&["help.close"], "close")]);
            if text_width(&short) <= room {
                short
            } else {
                app.keys_hint(&[(&["help.find"], "find")])
            }
        }
    }
    fn scroll(&mut self, _: &TuiApp, rows: i32) -> bool {
        self.scroll = (self.scroll + rows).clamp(0, self.most);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kumi_agent::core::{commands::Fronts, protocol::Capabilities};

    /// The whole help, every key there, with text copying as the mouse lets go or not, and the mouse Kumi's or the
    /// terminal's.
    fn every_section_with(copy_on_select: bool, mouse: bool) -> Vec<HelpSection> {
        every_section_keyed(copy_on_select, mouse, &Keymap::default())
    }

    /// The whole help, with `keymap`'s keys.
    fn every_section_keyed(copy_on_select: bool, mouse: bool, keymap: &Keymap) -> Vec<HelpSection> {
        let can = Capabilities { attachments: true, jobs: true, palette: true, slots: true, take_back: true, ..Default::default() };
        let has = Has { can, fronts: Fronts { voice: true, ..Default::default() }, copy_on_select, mouse };
        let tabs = ["HISTORY", "GOAL", "JOBS", "PALETTE"].map(String::from);
        help_sections(
            has,
            keymap,
            "Live",
            &tabs,
            COMMANDS
                .iter()
                .map(|command| (command.name.to_string(), command.about(&kumi_types::daw::DawProfile::ABLETON.words, true)))
                .collect(),
        )
    }

    fn every_section() -> Vec<HelpSection> {
        every_section_with(true, true)
    }

    /// Every way the help can be: copying as the mouse lets go or not, and the mouse Kumi's or the terminal's.
    fn every_help() -> Vec<Vec<HelpSection>> {
        [(true, true), (false, true), (true, false), (false, false)].map(|(copying, mouse)| every_section_with(copying, mouse)).into()
    }

    /// The help's rows as text, a key and what it does on each line.
    fn said(sections: &[HelpSection]) -> String {
        sections.iter().flat_map(|section| &section.rows).map(|(keys, does)| format!("{keys}  {does}\n")).collect()
    }

    fn lines(rows: &[Vec<Span>]) -> Vec<String> {
        rows.iter().map(|row| row.iter().map(|span| span.text.as_str()).collect()).collect()
    }

    #[test]
    fn help_fits_at_the_column_break_and_in_narrow_and_wide_panels() {
        // Exercise the smallest panel, wrapping and the switch to side-by-side text.
        // The wrapper itself handles individual word boundaries.
        let split = KEYS_MOST + 4 + BESIDE_LEAST;
        let widths = move |sections| {
            [5, 6, 7, 10, 18, 22, 24, 32, split - 1, split, split + 1, 60, 80, 96, 120]
                .into_iter()
                .flat_map(move |width| [IconStyle::Glyphs, IconStyle::Badges].map(|icons| (sections, width, icons)))
        };
        for (sections, width, icons) in every_help().iter().flat_map(widths) {
            let lines = lines(&help_rows(sections, width, icons, true));
            for line in &lines {
                assert!(text_width(line) <= width, "{line:?} is wider than {width}");
            }
            // Every character of every heading, key and description, in order: words wider than a row are split.
            let shown: String = lines.concat().chars().filter(|c| !c.is_whitespace()).collect();
            let mut from = 0;
            for section in sections {
                let wanted = std::iter::once(section.title.to_string())
                    .chain(section.rows.iter().flat_map(|(keys, does)| [keys.clone(), does.clone()]));
                for wanted in wanted {
                    let wanted: String = wanted.chars().filter(|c| !c.is_whitespace()).collect();
                    let at = shown[from..].find(&wanted).unwrap_or_else(|| panic!("{wanted:?} is missing at width {width}"));
                    from += at + wanted.len();
                }
            }
        }
    }

    #[test]
    fn the_help_says_the_keys_keys_json_gives_and_drops_a_row_with_none() {
        let (keymap, _) = Keymap::new(Some(&serde_json::json!({
            "composer.undo": ["ctrl+z"],
            "pane.toggle": [],
            "composer.left": ["ctrl+h"],
            "app.help": ["f1"],
            "app.stop": ["f9"],
        })));
        let rows = said(&every_section_keyed(true, true, &keymap));
        // Undo's row says its new key, and what it does in the table's words.
        assert!(rows.contains("ctrl+z  Undo in the box\n") && !rows.contains("ctrl+-  ctrl+_"), "{rows}");
        // ctrl+\ has no key now, so its row goes.
        assert!(!rows.contains("ctrl+\\") && !rows.contains("open or close the drawer"), "{rows}");
        // A row about several actions becomes a row for each, with its keys beside what it does.
        let along = "ctrl+h  Left along the line\n→  Right along the line\nalt+←  ctrl+←  alt+b  A word left\n\
                     alt+→  ctrl+→  alt+f  A word right\n";
        assert!(rows.contains(along), "{rows}");
        // An action is said once: esc's other rows (unpinning, a /slots check) go, and its own says its key.
        assert_eq!(rows.matches("f9  ").count(), 1, "{rows}");
        assert!(rows.contains("f9  Stop a /slots check, then Kumi's answer; when it isn't working, unpin\n"), "{rows}");
        assert!(!rows.contains("Unpin what's pinned") && !rows.contains("A /slots check under way"), "{rows}");
        // ? stays the help's, and f1 opens it too.
        assert!(rows.contains("?  This help, from an empty box\n") && rows.contains("f1  Open the help\n"), "{rows}");
        // The rows whose words name the tabs', the tree's and the / and @ menus' keys become a row for each of those
        // actions.
        let (inner, _) = Keymap::new(Some(&serde_json::json!({ "tabs.leave": ["q"], "tree.pin": ["f3"], "menu.close": ["f2"] })));
        let inner = said(&every_section_keyed(true, true, &inner));
        for row in [
            "q  Back to the box\n",
            "↑  The row above\n",
            "f3  Pin the row, so what you ask is about it\n",
            "/  Commands and their words\n",
            "f2  Close the menu\n",
            "tab  Complete the command or its word; after @, put in the one chosen\n",
            "@  Name a track, a device, a sound, a palette or a technique exactly\n",
        ] {
            assert!(inner.contains(row), "{row:?} in {inner}");
        }
        assert!(
            !inner.contains("esc or tab comes back") && !inner.contains("tab completes") && !inner.contains("tab or enter puts it in"),
            "{inner}"
        );
        // So do the rows whose words name the search's keys and the selection's.
        let (other, _) = Keymap::new(Some(&serde_json::json!({ "search.take": ["ctrl+y"], "selection.copy": ["ctrl+shift+c"] })));
        let other = said(&every_section_keyed(false, true, &other));
        for row in [
            "ctrl+r  Look back through what you sent for the words you type\n",
            "ctrl+y  Put the message found in the box\n",
            "esc  ctrl+c  Stop looking, and keep the draft\n",
            "drag  Select text (double-click for a word, triple-click for a line); a right-click copies it\n",
            "ctrl+shift+c  Copy the selected text; just after a copy, copy it again\n",
        ] {
            assert!(other.contains(row), "{row:?} in {other}");
        }
        assert!(!other.contains("ctrl+r again") && !other.contains("ctrl+c or a right-click"), "{other}");
        // A row as written says its actions too: ctrl+c's, about ↑ and undo, doesn't say undo again.
        let (up, _) = Keymap::new(Some(&serde_json::json!({ "composer.up": ["ctrl+p"] })));
        let up = said(&every_section_keyed(true, true, &up));
        assert_eq!(up.matches("Undo in the box").count(), 1, "{up}");
        assert_eq!(up.matches("ctrl+p  ").count(), 1, "{up}");
        assert!(up.contains("ctrl+c  Stop Kumi; when it isn't working, clear the box, then quit\n"), "{up}");
        // With Kumi's own keys, every row is as the help writes it.
        let own = said(&every_section());
        assert!(own.contains("ctrl+-  ctrl+_  Undo in the box") && own.contains("← →  Along the line"), "{own}");
        assert!(own.contains("f1  Open the help") && own.contains("ctrl+f  Search the help"), "{own}");
    }

    #[test]
    fn the_wheel_and_kumis_clicks_are_left_out_while_the_mouse_is_the_terminals() {
        for copying in [true, false] {
            let off = said(&every_section_with(copying, false));
            assert!(off.contains("drag  The mouse is your terminal's (\"mouse\": \"off\"), so its own selection copies\n"), "{off}");
            assert!(off.contains("page up  page down  Scroll the conversation\n") && off.contains("esc  Unpin what's pinned\n"), "{off}");
            assert!(off.contains("/undo  Undo Kumi's last change\n"), "{off}");
            for gone in ["wheel", "click", "shift+drag", "×", "HISTORY row", "as you let go", "right-click"] {
                assert!(!off.contains(gone), "{gone}: {off}");
            }
        }
        let on = said(&every_section());
        for there in ["mouse wheel", "\nclick  undo or forget", "\nshift+drag  ", "(× beside it does too)", "HISTORY row", "as you let go"]
        {
            assert!(on.contains(there), "{there}: {on}");
        }
    }

    #[test]
    fn words_stay_whole_and_what_a_key_does_lines_up_beside_it() {
        let widths = |sections| {
            [74, 96].into_iter().flat_map(move |width| [IconStyle::Glyphs, IconStyle::Badges].map(|icons| (sections, width, icons)))
        };
        for (sections, width, icons) in every_help().iter().flat_map(widths) {
            let lines = lines(&help_rows(sections, width, icons, true));
            let joined = lines.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
            for (keys, does) in sections.iter().flat_map(|section| &section.rows) {
                let does = does.split_whitespace().collect::<Vec<_>>().join(" ");
                assert!(joined.contains(&format!("{} {does}", keys.split_whitespace().collect::<Vec<_>>().join(" "))), "{keys}: {does}");
            }
            // What the keys do starts in one column, the whole help through: a command's after its icon.
            let lead = |key: &str| {
                format!("  {}{key} ", named(key).and_then(|command| command_icon(command, icons)).map_or(String::new(), |icon| icon.text))
            };
            let starts = |key: &str, does: &str| {
                lines.iter().find(|line| line.starts_with(&lead(key))).and_then(|line| line.find(does).map(|at| text_width(&line[..at])))
            };
            assert!(starts("enter", "Send.").is_some());
            assert_eq!(starts("enter", "Send."), starts("ctrl+home", "The start"));
            assert_eq!(starts("enter", "Send."), starts("/quit", "Close Kumi"));
        }
    }

    #[test]
    fn a_narrow_panel_puts_what_a_key_does_under_it() {
        let lines = lines(&help_rows(&every_section(), 30, IconStyle::Glyphs, true));
        let at = lines.iter().position(|line| line == "  enter").expect("enter on a row of its own");
        assert!(lines[at + 1].starts_with("    Send."), "{:?}", &lines[at..at + 2]);
        let quit = lines.iter().position(|line| line == "  ⊗ /quit").expect("a command on a row of its own, after its icon");
        assert!(lines[quit + 1].starts_with("    Close Kumi"), "{:?}", &lines[quit..quit + 2]);
    }
}
