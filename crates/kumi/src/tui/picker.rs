//! A list to choose from in a panel above the input box: models grouped by provider, effort
//! levels, providers to sign in to. Typing filters it; headings stay with what they head.

use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteTone {
    Accent,
    Faint,
    Warn,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickerItem {
    pub label: String,
    /// Beside the label, dimmer: a model's description, where a key comes from.
    pub detail: Option<String>,
    /// At the right edge: "current", "signed in", "sign in".
    pub note: Option<String>,
    pub note_tone: Option<NoteTone>,
    /// A heading groups the items under it and can't be chosen.
    pub heading: bool,
    /// Shown but not choosable (a list still loading).
    pub inert: bool,
    pub value: Option<String>,
    /// More words typing finds it by, not shown (a conversation's first request, under its name).
    pub words: Option<String>,
    /// One line below the choices for the full path of the highlighted item.
    pub preview: Option<String>,
    /// On the item Enter sends: the producer moved to it or typed its number, rather than taking the default.
    pub chosen: bool,
}

impl PickerItem {
    /// An item with a label and a value.
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> PickerItem {
        PickerItem { label: label.into(), value: Some(value.into()), ..Default::default() }
    }

    pub fn heading(label: impl Into<String>) -> PickerItem {
        PickerItem { label: label.into(), heading: true, ..Default::default() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickerOptions {
    pub filterable: bool,
    pub hint: Option<String>,
    /// Draft files accept full paths as filters. Enter detaches the selected file.
    pub files: bool,
    /// Answers to Kumi's question: a number picks one (Enter sends it), and other typing goes to the input box.
    pub answers: bool,
    /// Ctrl-F chooses the selected item another way (in /model: makes it the fallback).
    pub alternate: bool,
}

/// Lists side by side under one title (This Set, All Sets): Tab goes to the next, and typing filters whichever shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickerTabs {
    pub names: Vec<String>,
    pub lists: Vec<Vec<PickerItem>>,
    pub at: usize,
}

#[derive(Clone, Debug)]
pub struct Picker {
    pub title: String,
    pub options: PickerOptions,
    pub filter: String,
    /// In answers to Kumi's question: the number typed to pick one, carried into the input box when
    /// the producer types on ("2 dB quieter").
    pub typed: String,
    /// A recommended answer Kumi will take if left alone, and the seconds remaining.
    pub(crate) countdown: Option<(usize, u32)>,
    /// The producer moved the selection or typed a number: what Enter sends is their choice, not the default.
    pub chosen: bool,
    pub tabs: Option<PickerTabs>,
    items: Vec<PickerItem>,
    index: usize,
}

impl Picker {
    pub fn new(title: impl Into<String>, items: Vec<PickerItem>) -> Picker {
        Picker::with_options(title, items, PickerOptions::default())
    }

    pub fn with_options(title: impl Into<String>, items: Vec<PickerItem>, options: PickerOptions) -> Picker {
        let mut picker = Picker {
            title: title.into(),
            options,
            filter: String::new(),
            typed: String::new(),
            countdown: None,
            chosen: false,
            tabs: None,
            items,
            index: 0,
        };
        picker.index = picker.choosable().iter().position(|item| item.note.as_deref() == Some("current")).unwrap_or(0);
        picker
    }

    /// A picker of lists under tabs, showing the one at `tabs.at`.
    pub fn with_tabs(title: impl Into<String>, tabs: PickerTabs, options: PickerOptions) -> Picker {
        let items = tabs.lists.get(tabs.at).cloned().unwrap_or_default();
        let mut picker = Picker::with_options(title, items, options);
        picker.tabs = Some(tabs);
        picker
    }

    /// The next tab's list (the first after the last), keeping what's typed.
    pub fn next_tab(&mut self) {
        let Some(tabs) = self.tabs.as_mut().filter(|tabs| !tabs.lists.is_empty()) else { return };
        tabs.at = (tabs.at + 1) % tabs.lists.len();
        self.items = tabs.lists[tabs.at].clone();
        self.index = 0;
        self.chosen = false;
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &str> {
        self.items.iter().filter_map(|item| item.value.as_deref())
    }

    /// Swap the items (a list finished loading), keeping the chosen one when it's still there.
    pub fn set_items(&mut self, items: Vec<PickerItem>) {
        let chosen = self.selected().and_then(|item| item.value.clone());
        self.items = items;
        let at = chosen.and_then(|chosen| self.choosable().iter().position(|item| item.value.as_ref() == Some(&chosen)));
        self.index = at.unwrap_or_else(|| self.index.min(self.choosable().len().saturating_sub(1)));
    }

    /// Results from another provider may arrive while the producer is moving through the list.
    /// Only follow the configured model until they have made their own selection.
    pub fn refresh_models(&mut self, items: Vec<PickerItem>, current: Option<&str>) {
        self.set_items(items);
        if !self.chosen && self.filter.is_empty() {
            self.select(current);
        }
    }

    /// What's shown: every item matching the filter, under its heading.
    pub fn visible(&self) -> Vec<&PickerItem> {
        let lower = self.filter.to_lowercase();
        let words: Vec<&str> = lower.split_whitespace().collect();
        if words.is_empty() {
            return self.items.iter().collect();
        }
        let mut shown: Vec<&PickerItem> = Vec::new();
        let mut heading: Option<&PickerItem> = None;
        let mut heading_shown = false;
        for item in &self.items {
            if item.heading {
                heading = Some(item);
                heading_shown = false;
                continue;
            }
            let haystack = format!(
                "{} {} {} {} {}",
                heading.map(|heading| heading.label.as_str()).unwrap_or(""),
                item.label,
                item.detail.as_deref().unwrap_or(""),
                item.preview.as_deref().or(item.value.as_deref()).unwrap_or(""),
                item.words.as_deref().unwrap_or("")
            )
            .to_lowercase();
            if !words.iter().all(|word| haystack.contains(word)) {
                continue;
            }
            if let Some(heading) = heading.filter(|_| !heading_shown) {
                shown.push(heading);
                heading_shown = true;
            }
            shown.push(item);
        }
        shown
    }

    fn choosable(&self) -> Vec<&PickerItem> {
        self.visible().into_iter().filter(|item| !item.heading && !item.inert).collect()
    }

    /// The `n`th choosable item, counting from 1 (an answer's number).
    pub fn numbered(&self, n: usize) -> Option<&PickerItem> {
        n.checked_sub(1).and_then(|at| self.choosable().get(at).copied())
    }

    pub fn selected(&self) -> Option<&PickerItem> {
        self.choosable().get(self.index).copied()
    }

    /// Put the selection on the item with `value`, when it's there.
    pub fn select(&mut self, value: Option<&str>) -> bool {
        let at = value.and_then(|value| self.choosable().iter().position(|item| item.value.as_deref() == Some(value)));
        if let Some(at) = at {
            self.index = at;
        }
        at.is_some()
    }

    pub fn r#move(&mut self, delta: i32) {
        let count = self.choosable().len() as i64;
        if count > 0 {
            self.typed.clear();
            self.chosen = true;
            self.index = (self.index as i64 + delta as i64 + count).rem_euclid(count) as usize;
        }
    }

    /// A page, wheel or jump to an edge stops there. Skip headings and rows still loading.
    pub fn jump(&mut self, by: i32) {
        let count = self.choosable().len();
        if count > 0 {
            self.typed.clear();
            self.chosen = true;
            self.index = self.index.saturating_add_signed(by as isize).min(count - 1);
        }
    }

    /// Keep the highlighted item in view as the rest of the list comes back.
    pub fn clear_filter(&mut self) {
        if self.filter.is_empty() {
            return;
        }
        let value = self.selected().and_then(|item| item.value.clone());
        self.filter.clear();
        self.index = 0;
        if self.select(value.as_deref()) {
            self.chosen = true;
        }
    }

    pub fn r#type(&mut self, text: &str) {
        if !self.options.filterable {
            return;
        }
        self.filter.extend(text.chars().filter(|c| !c.is_control()));
        if !self.options.files {
            if let Some((end, _)) = self.filter.grapheme_indices(true).nth(40) {
                self.filter.truncate(end);
            }
        }
        self.index = 0;
    }

    pub fn erase(&mut self) {
        if !self.typed.is_empty() {
            self.typed.clear();
            return;
        }
        if let Some((start, _)) = self.filter.grapheme_indices(true).next_back() {
            self.filter.truncate(start);
            self.index = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_results_find_the_current_model_until_someone_navigates() {
        let first = PickerItem::new("One", "one");
        let second = PickerItem::new("Two", "two");
        let mut picker = Picker::with_options("Models", vec![], PickerOptions { filterable: true, ..Default::default() });
        let rows = || vec![PickerItem::heading("Cloud"), first.clone(), second.clone()];
        picker.r#move(1);
        picker.refresh_models(vec![first.clone()], Some("two"));
        picker.refresh_models(rows(), Some("two"));
        assert_eq!(picker.selected(), Some(&second));
        picker.jump(-1);
        let mut changed = rows();
        changed.insert(1, PickerItem::new("Another", "new"));
        picker.refresh_models(changed, Some("two"));
        assert_eq!(picker.selected(), Some(&first));
        let mut searching = Picker::with_options("Models", rows(), PickerOptions { filterable: true, ..Default::default() });
        searching.r#type("two");
        searching.refresh_models(rows(), Some("one"));
        assert_eq!(searching.selected(), Some(&second));
        searching.clear_filter();
        searching.refresh_models(rows(), Some("one"));
        assert_eq!(searching.selected(), Some(&second));
    }
}
