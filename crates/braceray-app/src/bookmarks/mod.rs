//! Bookmarks of one tab (step 15): found again when the full index is ready, toggled on
//! the tree selection, jumped to from the panel or with F2 / Shift+F2.
//!
//! The tab's list is the source of truth while the file is open; every change marks it
//! dirty and the app copies it into the store (`app/bookmarks.rs`), which saves it.

pub mod file;

use std::sync::Arc;

use braceray_core::bookmarks::{
    Bookmark, Described, FileBookmarks, MAX_PER_FILE, Resolved, StoredIdentity, clip_label,
    describe, resolve,
};
use braceray_core::job::{JobEvent, JobHandle, Repaint};
use braceray_core::nav::Span;
use braceray_core::{Document, Index};

use crate::tab::OpenDocument;

/// Toast while the index is still being built.
pub const NEEDS_INDEX: &str = "Bookmarks are available when indexing is done";
/// Toast when the selection can't be bookmarked (a group row).
pub const NOT_A_VALUE: &str = "Select a value to bookmark it";
/// Toast at the per-file limit.
pub const LIMIT: &str = "This file has the most bookmarks allowed (10,000)";
/// Toast of F2 / Shift+F2 without bookmarks.
pub const NONE_YET: &str = "No bookmarks in this file (Ctrl/Cmd+B adds one)";
/// Toast when F2 wraps to the first bookmark.
pub const WRAPPED_FIRST: &str = "Wrapped to the first bookmark";
/// Toast when Shift+F2 wraps to the last bookmark.
pub const WRAPPED_LAST: &str = "Wrapped to the last bookmark";

/// One bookmark and where it is in the open file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// The saved bookmark.
    pub bookmark: Bookmark,
    /// Where it is now (`None`: not found).
    pub at: Option<Resolved>,
}

/// Where the tab's bookmarks are in their life.
#[derive(Debug, Default)]
enum Phase {
    /// Waiting for the full index and the loaded store.
    #[default]
    Waiting,
    /// Finding them in the file.
    Resolving(JobHandle<(), Vec<Option<Resolved>>>),
    /// Shown and editable.
    Ready,
}

/// The bookmarks of a tab.
#[derive(Debug, Default)]
pub struct TabBookmarks {
    items: Vec<Item>,
    phase: Phase,
    /// Value starts of the found bookmarks, sorted (gutters, F2).
    marks: Vec<u64>,
    identity: Option<StoredIdentity>,
    adding: Option<JobHandle<(), Option<Described>>>,
    /// Changed since the store last got a copy.
    dirty: bool,
    /// The panel's selected row.
    pub selected: Option<usize>,
    /// Value start of the last jump (the tree selection follows a few frames later).
    last_jump: Option<u64>,
}

impl TabBookmarks {
    /// The bookmarks in the panel's order.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Sorted value starts of the bookmarks found in the file.
    pub fn marks(&self) -> &[u64] {
        &self.marks
    }

    /// `true` if a bookmark is on the value starting at `offset`.
    pub fn is_marked(&self, offset: u64) -> bool {
        self.marks.binary_search(&offset).is_ok()
    }

    /// `true` once the bookmarks are found and can be edited.
    pub fn is_ready(&self) -> bool {
        matches!(self.phase, Phase::Ready)
    }

    /// `true` while waiting for the index or the store.
    pub fn is_waiting(&self) -> bool {
        matches!(self.phase, Phase::Waiting)
    }

    /// `true` while a job runs.
    pub fn is_busy(&self) -> bool {
        matches!(self.phase, Phase::Resolving(_)) || self.adding.is_some()
    }

    /// Finds `saved` (this file's entry in the store, if any) in `doc` on a worker.
    pub fn start(
        &mut self,
        doc: &Arc<Document>,
        index: &Arc<Index>,
        saved: Option<&FileBookmarks>,
        repaint: &Repaint,
    ) {
        let identity = StoredIdentity::of(doc.identity());
        self.identity = Some(identity);
        let Some(saved) = saved else {
            self.phase = Phase::Ready;
            return;
        };
        let same_file = saved.identity == identity;
        let bookmarks = saved.bookmarks.clone();
        self.items = bookmarks
            .iter()
            .map(|b| Item {
                bookmark: b.clone(),
                at: None,
            })
            .collect();
        let (doc, index) = (Arc::clone(doc), Arc::clone(index));
        self.phase = Phase::Resolving(JobHandle::spawn(
            "bookmarks-resolve",
            0,
            repaint.clone(),
            move |ctx| resolve(doc.bytes(), &index, &bookmarks, same_file, ctx.cancel()),
        ));
        // A changed file gets its new identity and offsets saved once they're found.
        self.dirty = !same_file;
    }

    /// Applies finished jobs (call every frame).
    pub fn poll(&mut self) {
        if let Phase::Resolving(job) = &mut self.phase
            && let Some(event) = job.try_recv()
        {
            match event {
                JobEvent::Done(found) => {
                    for (item, at) in self.items.iter_mut().zip(found) {
                        item.at = at;
                        let b = &mut item.bookmark;
                        match at {
                            Some(r) => {
                                self.dirty |= b.byte_offset != r.value.start || b.not_found;
                                b.byte_offset = r.value.start;
                                b.not_found = false;
                            }
                            None => {
                                self.dirty |= !b.not_found;
                                b.not_found = true;
                            }
                        }
                    }
                }
                JobEvent::Failed(e) => {
                    tracing::warn!("bookmarks: can't find them in the file: {e}");
                    self.dirty = false;
                }
                JobEvent::Partial(()) | JobEvent::Cancelled => {}
            }
            self.phase = Phase::Ready;
            self.refresh_marks();
        }
        if let Some(job) = &mut self.adding
            && let Some(event) = job.try_recv()
        {
            self.adding = None;
            if let JobEvent::Done(Some(d)) = event {
                self.push(d);
            }
        }
    }

    fn push(&mut self, d: Described) {
        if self.is_marked(d.at.value.start) || self.items.len() >= MAX_PER_FILE {
            return;
        }
        self.items.push(Item {
            bookmark: Bookmark::new(d.label, d.jsonpath, d.at.value.start),
            at: Some(d.at),
        });
        self.selected = Some(self.items.len() - 1);
        self.changed();
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.refresh_marks();
    }

    fn refresh_marks(&mut self) {
        self.marks = self
            .items
            .iter()
            .filter_map(|i| i.at.map(|r| r.value.start))
            .collect();
        self.marks.sort_unstable();
        self.marks.dedup();
    }

    /// This file's entry for the store, if it changed since the last call.
    pub fn take_changes(&mut self, path: &std::path::Path) -> Option<FileBookmarks> {
        if !self.dirty || !self.is_ready() {
            return None;
        }
        self.dirty = false;
        Some(FileBookmarks {
            path: path.to_path_buf(),
            identity: self.identity?,
            bookmarks: self.items.iter().map(|i| i.bookmark.clone()).collect(),
        })
    }

    /// Renames bookmark `i` (an empty name keeps the old one).
    pub fn rename(&mut self, i: usize, label: &str) {
        let label = label.trim();
        if let Some(item) = self.items.get_mut(i)
            && !label.is_empty()
            && item.bookmark.label != label
        {
            item.bookmark.label = clip_label(label.to_owned());
            self.dirty = true;
        }
    }

    /// Moves bookmark `from` so it ends up at position `to` (panel order).
    pub fn move_item(&mut self, from: usize, to: usize) {
        if from >= self.items.len() || from == to {
            return;
        }
        let to = to.min(self.items.len() - 1);
        let item = self.items.remove(from);
        self.items.insert(to, item);
        self.selected = Some(to);
        self.dirty = true;
    }

    /// Deletes bookmark `i`.
    pub fn delete(&mut self, i: usize) {
        if i >= self.items.len() {
            return;
        }
        self.items.remove(i);
        self.selected = match self.selected {
            _ if self.items.is_empty() => None,
            Some(s) if s > i => Some(s - 1),
            Some(s) => Some(s.min(self.items.len() - 1)),
            None => None,
        };
        self.changed();
    }

    /// "Copy all as JSONPath list": one path per line, in panel order.
    pub fn jsonpath_list(&self) -> String {
        let mut out = String::new();
        for i in &self.items {
            out.push_str(&i.bookmark.jsonpath);
            out.push('\n');
        }
        out
    }

    /// The index of the bookmark on the value starting at `offset`.
    fn item_at(&self, offset: u64) -> Option<usize> {
        self.items
            .iter()
            .position(|i| i.at.is_some_and(|r| r.value.start == offset))
    }
}

impl OpenDocument {
    /// Ctrl/Cmd+B: removes the bookmark on the selected value, or adds one (its path is
    /// read on a worker).
    pub fn toggle_bookmark(&mut self, repaint: &Repaint) {
        let Some(tree) = &self.tree else {
            return;
        };
        let Some(index) = tree.full_index().cloned() else {
            self.search.toast(NEEDS_INDEX);
            return;
        };
        if !self.bookmarks.is_ready() {
            self.search.toast(NEEDS_INDEX);
            return;
        }
        let Some(selected) = tree.selected_value() else {
            return;
        };
        if selected.group {
            self.search.toast(NOT_A_VALUE);
            return;
        }
        let offset = selected.child.value.start;
        let b = &mut self.bookmarks;
        if let Some(i) = b.item_at(offset) {
            b.delete(i);
            return;
        }
        if b.items.len() >= MAX_PER_FILE {
            self.search.toast(LIMIT);
            return;
        }
        if b.adding.is_some() {
            return;
        }
        let doc = Arc::clone(tree.document());
        b.adding = Some(JobHandle::spawn(
            "bookmark-add",
            0,
            repaint.clone(),
            move |_| Ok(describe(doc.bytes(), &index, offset)),
        ));
    }

    /// Selects bookmark `i` in the panel and shows its value (tree + raw view).
    pub fn bookmark_jump(&mut self, i: usize, repaint: &Repaint) {
        let Some(item) = self.bookmarks.items.get(i) else {
            return;
        };
        self.bookmarks.selected = Some(i);
        let Some(at) = item.at else {
            return;
        };
        self.show_value(at.value, repaint);
    }

    fn show_value(&mut self, value: Span, repaint: &Repaint) {
        let Some(tree) = self.tree.as_mut() else {
            return;
        };
        self.bookmarks.last_jump = Some(value.start);
        if let Some(raw) = self.panes.raw.as_mut() {
            raw.reveal(tree, value, repaint);
        }
        self.panes.locate(tree, value.start, repaint);
    }

    /// F2 (`forward`) / Shift+F2: the next / previous bookmark in document order from the
    /// selection, wrapping around.
    pub fn bookmark_step(&mut self, forward: bool, repaint: &Repaint) {
        if !self.bookmarks.is_ready() {
            self.search.toast(NEEDS_INDEX);
            return;
        }
        let marks = &self.bookmarks.marks;
        if marks.is_empty() {
            self.search.toast(NONE_YET);
            return;
        }
        let moving =
            self.panes.is_locating() || self.tree.as_ref().is_some_and(|t| t.is_revealing());
        let cursor = if moving {
            self.bookmarks.last_jump.or(self.selection)
        } else {
            self.selection
        };
        let (target, wrapped) = match (cursor, forward) {
            (None, true) => (marks[0], false),
            (None, false) => (marks[marks.len() - 1], false),
            (Some(c), true) => match marks.iter().find(|&&m| m > c) {
                Some(&m) => (m, false),
                None => (marks[0], true),
            },
            (Some(c), false) => match marks.iter().rev().find(|&&m| m < c) {
                Some(&m) => (m, false),
                None => (marks[marks.len() - 1], true),
            },
        };
        if wrapped {
            self.search
                .toast(if forward { WRAPPED_FIRST } else { WRAPPED_LAST });
        }
        if let Some(i) = self.bookmarks.item_at(target) {
            self.bookmark_jump(i, repaint);
        }
    }
}
