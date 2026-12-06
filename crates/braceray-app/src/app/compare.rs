//! Comparisons (step 18): creating, polling, focusing and closing them, and "Show in A".

use std::path::{Path, PathBuf};

use eframe::egui;

use super::BracerayApp;
use crate::compare::CompareView;
use crate::tab::{OpenEnv, canonical_key};
use crate::ui::Action;

/// Compare ids start here, so the ids of their files never meet tab ids.
const FIRST_COMPARE_ID: u64 = 1 << 20;

impl BracerayApp {
    /// The comparison shown instead of the active file.
    pub fn active_compare(&self) -> Option<&CompareView> {
        self.compare_active.and_then(|i| self.compares.get(i))
    }

    /// Starts a comparison of `a` and `b` (either chosen later) and shows it.
    pub fn new_compare(&mut self, a: Option<PathBuf>, b: Option<PathBuf>) {
        let id = FIRST_COMPARE_ID + self.next_compare_id;
        self.next_compare_id += 1;
        let (cache, repaint, hold) = (
            self.index_cache(),
            self.repaint(),
            self.hold_indexing.clone(),
        );
        let group_size = self.settings.tree_group_size;
        let settings = &self.settings;
        let env = |p: &Path| OpenEnv {
            cache: cache.clone(),
            repaint: repaint.clone(),
            hold: hold.clone(),
            group_size,
            mode: settings.mode_choice(&canonical_key(p)),
        };
        self.compares.push(CompareView::new(id, a, b, &env));
        self.compare_active = Some(self.compares.len() - 1);
        self.show_settings = false;
    }

    /// Every frame: polls every comparison.
    pub(super) fn poll_compares(&mut self, ctx: &egui::Context) {
        if self.compares.is_empty() {
            return;
        }
        let (cache, repaint, hold) = (
            self.index_cache(),
            self.repaint(),
            self.hold_indexing.clone(),
        );
        let group_size = self.settings.tree_group_size;
        let settings = &self.settings;
        let env = |p: &Path| OpenEnv {
            cache: cache.clone(),
            repaint: repaint.clone(),
            hold: hold.clone(),
            group_size,
            mode: settings.mode_choice(&canonical_key(p)),
        };
        for view in &mut self.compares {
            view.poll(&repaint, &env);
        }
        if self.compares.iter().any(CompareView::is_busy) {
            ctx.request_repaint_after(super::PROGRESS_REPAINT);
        }
    }

    /// `true` while a comparison's setup page is shown.
    pub(super) fn compare_setup_shown(&self) -> bool {
        !self.show_settings
            && self
                .active_compare()
                .is_some_and(|v| !v.show_results || v.outcome.is_none())
    }

    /// Files dropped on a comparison's setup page fill its sides (two files: A and B;
    /// one: the first empty side, else B). Returns the files to open as tabs.
    pub(super) fn drop_on_compare(&mut self, dropped: Vec<PathBuf>) -> Vec<PathBuf> {
        if dropped.is_empty() || !self.compare_setup_shown() {
            return dropped;
        }
        let Some(c) = self.compare_active else {
            return dropped;
        };
        let mut sides: Vec<(usize, PathBuf)> = Vec::new();
        let mut rest = dropped.into_iter();
        let empty = self.compares[c].sides.iter().position(Option::is_none);
        match (rest.next(), rest.next()) {
            (Some(a), Some(b)) => sides.extend([(0, a), (1, b)]),
            (Some(a), None) => sides.push((empty.unwrap_or(1), a)),
            _ => {}
        }
        for (side, path) in sides {
            let env = self.open_env(&canonical_key(&path));
            self.compares[c].set_side(side, &path, env);
        }
        rest.collect()
    }

    /// Applies a compare action; `false` when `action` isn't one.
    pub(super) fn apply_compare(&mut self, action: &Action) -> bool {
        match action {
            Action::NewCompare(a, b) => {
                // From the sidebar or the menu: the visible file becomes A.
                let a = a.clone().or_else(|| {
                    (b.is_none() && self.compare_active.is_none() && !self.show_settings)
                        .then(|| self.active_tab().map(|t| t.path.clone()))
                        .flatten()
                });
                self.new_compare(a, b.clone());
            }
            Action::FocusCompare(i) if *i < self.compares.len() => {
                self.compare_active = Some(*i);
                self.show_settings = false;
            }
            Action::CloseCompare(i) if *i < self.compares.len() => {
                // Dropping the view drops its jobs, which cancels them.
                self.compares.remove(*i);
                self.compare_active = match self.compare_active {
                    Some(a) if a == *i => None,
                    Some(a) if a > *i => Some(a - 1),
                    other => other,
                };
            }
            Action::ShowInFile(path, span) => {
                self.open_now(path);
                let key = canonical_key(path);
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.key == key) {
                    tab.pending_reveal = Some(*span);
                    tab.panes.focus = crate::panes::Pane::Tree;
                }
            }
            Action::FocusCompare(_) | Action::CloseCompare(_) => {}
            _ => return false,
        }
        true
    }
}
