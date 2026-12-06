//! Braceray desktop app (egui). The binary in `main.rs` is a thin launcher around [`BracerayApp`].

pub mod alloc_stats;
mod app;
pub mod bookmarks;
pub mod compare;
pub mod convert_job;
pub mod copy_job;
pub mod crash;
pub mod export_dialog;
pub mod format;
pub mod open_requests;
pub mod panes;
pub mod raw_view;
pub mod search_view;
pub mod settings;
pub mod tab;
mod tab_banner;
mod tab_search;
pub mod tab_table;
pub mod table_view;
pub mod theme;
pub mod titlebar;
pub mod tree_view;
pub mod ui;

pub use app::{AppConfig, BracerayApp, DROP_HINT};
