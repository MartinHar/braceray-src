//! UI components. Each draws from app state and returns [`Action`]s; the app applies
//! them after drawing, so components never need `&mut` access to the whole app.

pub mod about;
pub mod banner;
pub mod body;
pub mod bookmarks;
pub mod breadcrumb;
pub mod buttons;
pub mod compare;
pub mod copy_guard;
pub mod debug_overlay;
pub mod empty;
pub mod export_dialog;
pub mod goto;
pub mod icons;
pub mod pane;
pub mod raw;
mod raw_gutter;
mod raw_input;
pub mod record_errors;
pub mod results;
pub mod results_header;
pub mod search;
mod search_widgets;
pub mod settings_page;
pub mod shortcuts;
pub mod sidebar;
pub mod status;
pub mod table;
mod table_cells;
pub mod table_header;
pub mod table_keys;
pub mod table_strip;
pub mod toolbar;
pub mod tree;
pub mod tree_row;
pub mod vlist;

use std::path::PathBuf;

use braceray_core::copy::CopyStyle;
use braceray_core::path::PathFormat;
use eframe::egui::{self, Role};

/// Something the user asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Show the file dialog.
    OpenDialog,
    /// Open (or focus) a file.
    Open(PathBuf),
    /// Make tab `n` active.
    Focus(usize),
    /// Close tab `n`.
    Close(usize),
    /// Cancel indexing of tab `n`.
    Cancel(usize),
    /// Re-open tab `n` from disk.
    Reload(usize),
    /// Hide the banner of tab `n`.
    DismissBanner(usize),
    /// Browse the valid prefix of invalid tab `n`.
    OpenAnyway(usize),
    /// Read tab `n` as JSON Lines (`true`) or as one JSON document, and remember it for
    /// the file (step 16).
    SetJsonLines(usize, bool),
    /// Show record `n` of the active JSON Lines tab in the tree and the raw view.
    GoToRecord(u64),
    /// Copy text to the clipboard.
    Copy(String),
    /// Remove a file from the recent list.
    RemoveRecent(PathBuf),
    /// Empty the recent list.
    ClearRecent,
    /// Settings were edited (save and apply them).
    SettingsChanged,
    /// Delete every index cache entry.
    ClearCache,
    /// Open or close the settings window.
    ToggleSettings,
    /// Open or close the keyboard shortcuts dialog.
    ToggleShortcuts,
    /// Open or close the About dialog.
    ToggleAbout,
    /// Open the Go to dialog.
    GoTo,
    /// Scroll the raw view to the tree selection.
    ShowInRaw,
    /// Focus the search field and select its text.
    FocusSearch,
    /// Next match from the selection.
    SearchNext,
    /// Previous match from the selection.
    SearchPrev,
    /// Jump to stored match `n` of the active tab.
    SearchJump(usize),
    /// Show or hide the results panel.
    ToggleResults,
    /// Show or hide the sidebar.
    ToggleSidebar,
    /// Show the tree, the raw view or both.
    SetPaneMode(PaneMode),
    /// Esc in an empty search field: hide the results and leave the field.
    CloseSearch,
    /// Search for a text from the history.
    SearchHistory(String),
    /// Open a file with the system's default app (the "Copy all paths" file).
    OpenExternal(PathBuf),
    /// Copy the path of the tree selection: in this format (which becomes the default),
    /// or in the last one.
    CopyPath(Option<PathFormat>),
    /// Copy the selected value in a style.
    CopyValue(CopyStyle),
    /// Copy the selected member's key (decoded).
    CopyKey,
    /// The size guard's "Copy anyway".
    CopyAnyway,
    /// The size guard's "Export…".
    ExportValue,
    /// The size guard's "Cancel".
    CancelGuard,
    /// Stop a running copy or export.
    CancelCopy,
    /// A bookmark command (step 15).
    Bookmark(bookmarks::BookmarkAction),
    /// Show the active tab as a table: this array (tree context menu) or the selection's
    /// nearest enclosing array (step 16b).
    OpenTable(Option<braceray_core::nav::Child>),
    /// Copy the table's selected cell, or the selected rectangle as TSV.
    CopyCells,
    /// The table's "Only rows with matches" toggle.
    TableOnlyMatches(bool),
    /// Start a comparison of two files (either may be chosen on the setup page).
    NewCompare(Option<PathBuf>, Option<PathBuf>),
    /// Show comparison `n`.
    FocusCompare(usize),
    /// Close comparison `n`.
    CloseCompare(usize),
    /// Open (or focus) a file and show this value in it.
    ShowInFile(PathBuf, braceray_core::nav::Span),
    /// Open an export dialog for the active tab (step 17).
    Export(crate::export_dialog::ExportWhat),
    /// "Convert to UTF-8…" on tab `n`'s encoding error.
    ConvertUtf8(usize),
    /// Stop tab `n`'s conversion.
    CancelConvert(usize),
}

pub use crate::settings::PaneMode;

/// Key used with Ctrl/Cmd to pick a pane mode (1 Tree, 2 Split, 3 Raw).
pub fn pane_key(mode: PaneMode) -> egui::Key {
    match mode {
        PaneMode::Tree => egui::Key::Num1,
        PaneMode::Split => egui::Key::Num2,
        PaneMode::Raw => egui::Key::Num3,
    }
}

/// Sets the accessible name of an icon-only widget (screen readers, kittest, egui_mcp).
pub fn label_icon(response: &egui::Response, role: Role, label: &str) {
    response.widget_info(|| egui::WidgetInfo::labeled(role, response.enabled(), label));
}
