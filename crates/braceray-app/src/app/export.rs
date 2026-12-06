//! Export glue (step 17b): opening the export dialogs from the active tab, drawing them,
//! starting the export job, and "Convert to UTF-8…".

use braceray_core::export::csv::CsvColumn;
use braceray_core::export::json::{Found, JsonOptions};
use braceray_core::table::table_source;
use eframe::egui;

use super::BracerayApp;
use crate::export_dialog::{ExportDialog, ExportWhat, Subject};
use crate::tab::OpenDocument;
use crate::ui::{self, Action};

/// Why an export can't open yet (shown as a notice in the breadcrumb bar).
pub const NOT_READY: &str = "Export is available when indexing finishes.";

impl BracerayApp {
    /// Applies an export action; returns `false` for other actions.
    pub(super) fn apply_export(&mut self, action: &Action) -> bool {
        let repaint = self.repaint();
        match action {
            Action::Export(what) => {
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    match dialog_for(tab, *what, &repaint) {
                        Ok(d) => tab.export = Some(d),
                        Err(why) => tab.copy.notify(why.to_owned(), true),
                    }
                }
            }
            Action::ConvertUtf8(i) => {
                if let Some(tab) = self.tabs.get_mut(*i) {
                    let path = tab.path.clone();
                    tab.convert.start(&path, self.save_to.as_deref(), &repaint);
                }
            }
            Action::CancelConvert(i) => {
                if let Some(tab) = self.tabs.get_mut(*i) {
                    tab.convert.cancel();
                }
            }
            _ => return false,
        }
        true
    }

    /// Every frame: the active tab's export dialog, and finished conversions (the
    /// converted file opens in the tab that showed the original).
    pub(super) fn export_frame(&mut self, ctx: &egui::Context) {
        let repaint = self.repaint();
        let save_to = self.save_to.clone();
        if let Some(tab) = self.tabs.get_mut(self.active)
            && let Some(d) = tab.export.as_mut()
        {
            let out = ui::export_dialog::show(ctx, tab.id, d, &repaint);
            if out.export
                && let Some(d) = tab.export.take()
            {
                d.start(&mut tab.copy, save_to.as_deref(), &repaint);
            } else if out.close {
                tab.export = None;
            }
        }
        let mut open = Vec::new();
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if let Some(path) = tab.convert.poll() {
                open.push((i, path));
            }
        }
        for (i, path) in open {
            self.replace_tab_file(i, &path);
        }
    }

    /// Shows `path` in tab `i` instead of its file (after a conversion).
    fn replace_tab_file(&mut self, i: usize, path: &std::path::Path) {
        let key = crate::tab::canonical_key(path);
        if let Some(j) = self.tabs.iter().position(|t| t.key == key) {
            // Already open elsewhere: reload it there (it was just rewritten).
            let env = self.open_env(&key);
            self.tabs[j].reload(env);
            self.active = j;
            return;
        }
        let env = self.open_env(&key);
        let Some(tab) = self.tabs.get_mut(i) else {
            return;
        };
        let message = tab.convert.message.take();
        tab.path = path.to_path_buf();
        tab.key = key;
        tab.name = crate::copy_job::file_name(path);
        tab.reload(env);
        if let Some((text, error)) = message {
            tab.copy
                .notify_for(text, error, crate::copy_job::EXPORT_NOTICE);
        }
        self.active = i;
    }
}

/// The dialog for `what` over `tab`, or why it can't open.
fn dialog_for(
    tab: &mut OpenDocument,
    what: ExportWhat,
    repaint: &braceray_core::job::Repaint,
) -> Result<ExportDialog, &'static str> {
    if tab.copy.is_busy() {
        return Err("Another copy or export is still running.");
    }
    if what == ExportWhat::TableCsv {
        let table = tab.table.as_ref().ok_or("Open the table first.")?;
        let level = table.level();
        let cols = level
            .columns
            .as_ref()
            .ok_or("The table is still loading.")?;
        let columns = CsvColumn::from_table(cols, level.layout.visible());
        let subject = Subject::Csv {
            array: level.array,
            rows: level.view.clone(),
            from_table: true,
        };
        let json = JsonOptions::for_document(&table.nav());
        return Ok(ExportDialog::new(
            subject,
            table.shared(),
            json,
            Some(columns),
            repaint,
        ));
    }
    let tree = tab.tree.as_ref().ok_or(NOT_READY)?;
    if tree.is_preview() {
        return Err(NOT_READY);
    }
    let json = JsonOptions::for_document(&tree.nav());
    let subject = match what {
        ExportWhat::Results => {
            let s = &tab.search;
            if !s.is_done() || s.count() == 0 {
                return Err("Export is available when the search finishes with results.");
            }
            Subject::Results {
                nav: s.nav().ok_or("No search results.")?,
                found: if s.is_jsonpath() {
                    Found::Values
                } else {
                    Found::Text
                },
                count: s.count(),
            }
        }
        ExportWhat::Value => Subject::Value(
            tree.selected_value()
                .ok_or("Select a value first.")?
                .child
                .value,
        ),
        ExportWhat::Csv => {
            let sel = tree.selected_value().ok_or("Select an array first.")?;
            let array = table_source(&tree.nav(), &sel.child).map_err(|e| e.reason())?;
            Subject::Csv {
                array,
                rows: None,
                from_table: false,
            }
        }
        ExportWhat::TableCsv => return Err("Open the table first."),
    };
    Ok(ExportDialog::new(
        subject,
        tree.shared(),
        json,
        None,
        repaint,
    ))
}
