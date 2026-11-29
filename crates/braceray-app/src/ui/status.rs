//! The status at the right end of the path bar: line:col · index state · memory.

use eframe::egui::{self, RichText};

use crate::format;
use crate::tab::{OpenDocument, TabState};
use crate::theme;

/// Bytes scanned at most to count the column in characters.
const COLUMN_SCAN: usize = 1 << 20;

/// The path bar's status for a tab, computed before the breadcrumb borrows the tab.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusLine {
    /// Index info, "Invalid JSON", Ln / Col.
    pub parts: Vec<String>,
    /// Timings of the index (tooltip of the index part).
    pub summary: Option<String>,
    /// A short search notice ("Wrapped to the top").
    pub toast: Option<String>,
}

impl StatusLine {
    /// The status of `tab`.
    pub fn of(tab: &OpenDocument) -> StatusLine {
        let mut parts = parts(tab);
        // The selected value's type (the tree rows don't show it).
        if let Some(kind) = tab
            .tree
            .as_ref()
            .and_then(|t| t.selected.and_then(|r| t.value_row(r)))
            .map(|v| super::tree_row::kind_name(v.child.kind))
        {
            parts.push(kind.to_owned());
        }
        StatusLine {
            parts,
            summary: tab.summary(),
            toast: tab.search.toast.as_ref().map(|(t, _)| t.clone()),
        }
    }
}

/// Draws the status part of the path bar, right to left (call it inside a right-to-left
/// layout): memory, index info (timings in the tooltip), Ln / Col, a search notice.
/// `memory` is the process's resident memory, refreshed by the app every 2 s.
pub fn show(ui: &mut egui::Ui, line: Option<&StatusLine>, memory: Option<u64>) {
    let t = theme::tokens(ui);
    let text = |s: &str| {
        RichText::new(s)
            .size(theme::fonts::SMALL_SIZE)
            .color(t.muted)
    };
    ui.spacing_mut().item_spacing.x = 14.0;
    if let Some(m) = memory {
        ui.label(text(&format!("Memory {}", format::bytes(m))))
            .on_hover_text(
                "Resident memory of the process. It includes the pages of the open \
                 files and index cache entries the OS has read into memory, which \
                 it can drop again when other apps need the space.",
            );
    }
    if let Some((live, peak)) = crate::alloc_stats::heap() {
        ui.label(text(&format!(
            "Heap {} (peak {})",
            format::bytes(live),
            format::bytes(peak)
        )))
        .on_hover_text("alloc-stats build: heap bytes, mapped file and cache excluded");
    }
    let Some(line) = line else {
        return;
    };
    // Right to left: Index…, Invalid JSON, Ln / Col (so it reads Ln · Index · Memory).
    for part in &line.parts {
        let response = ui.label(text(part));
        // "Indexed 2.15 GB in 3.2 s · 19,603,166 nodes"
        if part.starts_with("Index:")
            && let Some(s) = &line.summary
        {
            response.on_hover_text(s);
        }
    }
    if let Some(toast) = &line.toast {
        ui.label(
            RichText::new(toast)
                .size(theme::fonts::SMALL_SIZE)
                .color(t.accent_text),
        );
    }
}

/// The text parts for `tab`, e.g. `["Index: from cache (0.01 s)", "Ln 1, Col 1"]` (size and
/// search count are in the toolbar).
pub fn parts(tab: &OpenDocument) -> Vec<String> {
    let mut out = Vec::new();
    // Opening, indexing, failed: the toolbar's subtitle says it.
    if let TabState::Ready { doc, loaded } = &tab.state {
        out.push(loaded.status_text());
        if !loaded.index.is_valid() {
            out.push("Invalid JSON".to_owned());
        }
        if let Some(off) = tab.selection {
            // Counting characters back to the line start is bounded: on a 2 GB
            // single-line file the column is given in bytes instead.
            let p = loaded.index.lines().position(doc.bytes(), off, COLUMN_SCAN);
            let col = if p.column_in_bytes { "Byte" } else { "Col" };
            out.push(format!(
                "Ln {}, {col} {}",
                format::group_digits(p.line),
                format::group_digits(p.column)
            ));
        }
    }
    out
}
