//! Bookmarks across tabs (step 15): the store on disk, finding each tab's saved
//! bookmarks once its index is ready, saving changes, and applying bookmark actions.

use braceray_core::job::Repaint;
use eframe::egui;

use super::BracerayApp;
use crate::panes::Pane;
use crate::ui::bookmarks::BookmarkAction;

impl BracerayApp {
    /// Every frame (after the tabs polled): picks up the loaded store and starts finding
    /// the bookmarks of tabs whose full index just got ready.
    pub(super) fn bookmarks_frame(&mut self, repaint: &Repaint) {
        let Some(file) = self.bookmark_file.as_mut() else {
            return;
        };
        file.poll();
        let Some(store) = file.store() else {
            return;
        };
        let mut used = Vec::new();
        for tab in &mut self.tabs {
            if !tab.bookmarks.is_waiting() {
                continue;
            }
            let (Some(doc), Some(index)) = (tab.document().cloned(), tab.full_index().cloned())
            else {
                continue;
            };
            let saved = store.get(&tab.key);
            if saved.is_some() {
                used.push(tab.key.clone());
            }
            tab.bookmarks.start(&doc, &index, saved, repaint);
        }
        for key in used {
            file.update(|s| s.touch(&key));
        }
    }

    /// After the actions: copies changed bookmark lists into the store and saves it.
    pub(super) fn bookmarks_save(&mut self) {
        let Some(file) = self.bookmark_file.as_mut() else {
            return;
        };
        for tab in &mut self.tabs {
            if let Some(entry) = tab.bookmarks.take_changes(&tab.key) {
                file.update(|s| {
                    s.put(entry);
                    true
                });
            }
        }
    }

    /// Waits until the bookmarks are loaded and saved (tests, app exit).
    pub fn flush_bookmarks(&mut self) {
        self.bookmarks_save();
        if let Some(file) = self.bookmark_file.as_mut() {
            file.flush();
        }
    }

    pub(super) fn apply_bookmark(&mut self, ctx: &egui::Context, action: BookmarkAction) {
        if action == BookmarkAction::TogglePanel {
            if self.settings.sidebar_visible {
                self.settings.bookmarks_open = !self.settings.bookmarks_open;
            } else {
                self.settings.sidebar_visible = true;
                self.settings.bookmarks_open = true;
            }
            self.store.save(&self.settings);
            return;
        }
        let repaint = self.repaint();
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        match action {
            BookmarkAction::Toggle => tab.toggle_bookmark(&repaint),
            BookmarkAction::Step(forward) => tab.bookmark_step(forward, &repaint),
            BookmarkAction::Jump(i) => {
                tab.panes.focus = Pane::Bookmarks;
                tab.bookmark_jump(i, &repaint);
            }
            BookmarkAction::Select(i) => {
                tab.panes.focus = Pane::Bookmarks;
                if i < tab.bookmarks.items().len() {
                    tab.bookmarks.selected = Some(i);
                }
            }
            BookmarkAction::Rename(i, label) => tab.bookmarks.rename(i, &label),
            BookmarkAction::Move { from, to } => tab.bookmarks.move_item(from, to),
            BookmarkAction::Delete(i) => tab.bookmarks.delete(i),
            BookmarkAction::CopyAll => {
                let text = tab.bookmarks.jsonpath_list();
                if !text.is_empty() {
                    self.copy_text(ctx, text);
                }
            }
            BookmarkAction::TogglePanel => {}
        }
    }
}
