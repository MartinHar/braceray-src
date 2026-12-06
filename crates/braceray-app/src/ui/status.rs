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
    /// The mode chip: `Some(true)` read as JSON Lines, `Some(false)` read as JSON (click
    /// switches); see [`mode_chip`].
    pub json_lines: Option<bool>,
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
            json_lines: mode_chip(tab),
        }
    }
}

/// Whether the status bar offers the JSON / JSON Lines switch for `tab`: in JSON Lines
/// mode, and for a file that is invalid as JSON (a JSON Lines file read as JSON always
/// is, unless it has a single line). Valid JSON never needs it, so it stays out of the
/// way there.
pub fn mode_chip(tab: &OpenDocument) -> Option<bool> {
    if tab.json_lines {
        return tab.document().map(|_| true);
    }
    match &tab.state {
        TabState::Ready { loaded, .. } if !loaded.index.is_valid() => Some(false),
        _ => None,
    }
}

/// Label of the mode chip that switches a file to JSON Lines or back.
pub const MODE_CHIP: &str = "Switch between JSON and JSON Lines";

/// Draws the status part of the path bar, right to left (call it inside a right-to-left
/// layout): memory, index info (timings in the tooltip), Ln / Col, a search notice, and
/// the JSON / JSON Lines chip. `memory` is the process's resident memory, refreshed by
/// the app every 2 s. Returns `true` when the mode chip was clicked.
pub fn show(ui: &mut egui::Ui, line: Option<&StatusLine>, memory: Option<u64>) -> bool {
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
        return false;
    };
    let mut switch = false;
    if let Some(json_lines) = line.json_lines {
        let (name, other) = if json_lines {
            ("JSON Lines", "one JSON document")
        } else {
            ("JSON", "JSON Lines (one record per line)")
        };
        let chip = ui
            .scope(|ui| super::buttons::small(ui, name))
            .inner
            .on_hover_text(format!("Read as {name}. Click to read it as {other}."));
        chip.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, MODE_CHIP));
        switch = chip.clicked();
    }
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
    switch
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
