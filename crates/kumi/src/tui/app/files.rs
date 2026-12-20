//! Files for the next message. A file's path is its stable key, even if a queued message
//! comes back ahead of the draft. Only the cleaned preview and label are drawn or searched.
use super::super::{
    attach::{kind_of, size_of},
    picker::PickerOptions,
    width::{text_width, truncate, truncate_left},
};
use super::*;
use std::path::{Path, MAIN_SEPARATOR};

/// Even in a one-row picker leave room for a folder to tell two takes with the same name apart.
pub(super) fn path_preview(path: &str, width: i32) -> String {
    let file = Path::new(path);
    let folder = file.parent().and_then(Path::file_name).and_then(|s| s.to_str());
    if let (Some(folder), Some(name)) = (folder, file.file_name().and_then(|s| s.to_str())) {
        let folder_width = text_width(folder);
        let name_width = text_width(name);
        if folder_width + name_width + 1 > width {
            let room = (width - 1 - name_width).max((width / 2).min(folder_width));
            let folder = truncate(folder, room);
            let name = truncate_left(name, width - 1 - text_width(&folder));
            return format!("{folder}{MAIN_SEPARATOR}{name}");
        }
    }
    truncate_left(path, width)
}

impl TuiApp {
    pub(super) fn open_files(&self, first: Option<&str>) {
        if self.0.state.borrow().attachments.is_empty() {
            if !self.picture_pending() {
                let hint = self.keys_hint(&[(&[], "Drop a file into the box"), (&["app.paste-picture"], "paste a picture")]);
                self.toast(&hint, NoticeTone::Info);
            }
            return;
        }
        let options = PickerOptions {
            filterable: true,
            files: true,
            hint: Some(self.keys_hint(&[
                (&["list.up", "list.down"], "move"),
                (&["list.choose"], "remove from draft"),
                (&["list.close"], "close"),
            ])),
            ..Default::default()
        };
        let mut picker = Picker::with_options("Draft files", vec![], options);
        self.refresh_files(&mut picker);
        picker.select(first);
        self.pick(picker, |app, item| async move {
            app.close_panel();
            if let Some(path) = item.value {
                app.detach(&path);
            }
            Ok(())
        });
    }

    /// A picture can finish pasting or a refused request can return while this list is open.
    pub(super) fn refresh_files(&self, picker: &mut Picker) {
        let state = self.0.state.borrow();
        let files = &state.attachments;
        if picker.values().eq(files.iter().map(|f| f.path.as_str())) {
            return;
        }
        let clean = |s: &str| self.clean(s, usize::MAX).replace(['\n', '\r', '\t'], " ");
        let items = files
            .iter()
            .map(|file| {
                let size = size_of(file.bytes);
                PickerItem {
                    detail: Some(clean(&kind_of(file))),
                    words: Some(size.clone()),
                    preview: Some(clean(&file.path)),
                    note: Some(size),
                    ..PickerItem::new(clean(&file.name), &file.path)
                }
            })
            .collect();
        picker.title = format!("Draft files · {}", files.len());
        picker.set_items(items);
    }

    pub(super) fn detach(&self, path: &str) {
        let removed = {
            let mut state = self.0.state.borrow_mut();
            state.attachments.iter().position(|a| a.path == path).map(|i| state.attachments.remove(i))
        };
        if let Some(file) = removed {
            let name = self.clean(&file.name, 256).replace(['\n', '\r', '\t'], " ");
            self.toast(&format!("Detached {name}"), NoticeTone::Info);
        } else {
            self.toast("That file is no longer attached", NoticeTone::Info);
        }
        self.0.scheduler.request();
    }
}
