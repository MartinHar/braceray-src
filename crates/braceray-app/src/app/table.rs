//! Table view glue (step 16b): copying cells, saving column layouts, per-frame updates.

use braceray_core::Error;
use braceray_core::copy::CopyStyle;
use braceray_core::nav::ValueKind;
use braceray_core::table::{rows, write_tsv};
use eframe::egui;

use super::BracerayApp;
use crate::copy_job::{Request, What};
use crate::tree_view::navigator;

/// Rows read per step while building a TSV copy (between cancel checks).
const TSV_ROWS: u64 = 4_096;

impl BracerayApp {
    /// `Mod+C` in the table: the selected cell's value (a string's text), or the
    /// selected rectangle as TSV (on a worker, within the copy limit).
    pub(super) fn copy_cells(&mut self, ctx: &egui::Context) {
        let repaint = self.repaint();
        let limit = self.settings.copy_limit_bytes;
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let Some(table) = tab.table.as_mut() else {
            return;
        };
        let Some((rows_sel, cols_sel)) = table.level().selection() else {
            return;
        };
        let single = rows_sel.end - rows_sel.start == 1 && cols_sel.len() == 1;
        if single {
            let r = rows_sel.start;
            let got = table.rows(r..r + 1, &repaint);
            let Some(cell) = table.cell(&got, r, cols_sel.start) else {
                tab.copy.notify("The cell is empty.".to_owned(), false);
                return;
            };
            let style = if cell.kind == ValueKind::String {
                CopyStyle::StringContents
            } else {
                CopyStyle::Raw
            };
            let doc = table.document().clone();
            let req = Request {
                span: cell.value,
                style,
                what: What::Value,
            };
            if let Some(text) = tab.copy.request(&doc, req, limit, &repaint) {
                self.copy_text(ctx, text);
            }
            return;
        }
        let level = table.level();
        let Some(columns) = level.columns.clone() else {
            return;
        };
        let ids: Vec<usize> = cols_sel
            .clone()
            .filter_map(|c| level.layout.visible().get(c).copied())
            .collect();
        let elements: Vec<u64> = rows_sel.filter_map(|r| level.element(r)).collect();
        let array = level.array;
        let (doc, source, cache) = table.shared();
        tab.copy.spawn_text(What::Value, &repaint, move |cancel| {
            let nav = navigator(&doc, &source, &cache);
            let mut out = Vec::new();
            for chunk in elements.chunks(TSV_ROWS as usize) {
                let got = rows(&nav, &array, &columns, chunk, cancel)?;
                write_tsv(nav.bytes(), &got, &ids, &mut out, |n| {
                    if n as u64 > limit {
                        Err(Error::CopyTooLarge { limit })
                    } else {
                        Ok(())
                    }
                })?;
                if out.len() as u64 > limit {
                    return Err(Error::CopyTooLarge { limit });
                }
            }
            Ok(String::from_utf8_lossy(&out).into_owned())
        });
    }

    /// Every frame: table jobs and tree sync of every tab; saves changed layouts.
    pub(super) fn update_tables(&mut self) {
        let repaint = self.repaint();
        let mut save = false;
        for tab in &mut self.tabs {
            let key = tab.key.clone();
            let settings = &self.settings;
            tab.update_table(&repaint, |table| {
                settings.table_layout(&key, table).cloned()
            });
            if let Some(table) = tab.table.as_mut()
                && table.layout_dirty
            {
                table.layout_dirty = false;
                let level = table.level();
                if let Some(columns) = &level.columns {
                    let saved = level.layout.to_saved(columns, &key, &level.path);
                    self.settings.set_table_layout(saved);
                    save = true;
                }
            }
        }
        if save {
            self.store.save(&self.settings);
        }
    }
}
