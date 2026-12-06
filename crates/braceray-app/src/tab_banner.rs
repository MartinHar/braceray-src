//! Message bars above a tab's content, and the texts they show.

use std::path::Path;

use braceray_core::cache::LoadedIndex;
use braceray_core::{Error, Validation};

use crate::format;

/// What a banner is about (decides its colour and actions).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerKind {
    /// The JSON is invalid; "Open anyway" browses the valid prefix.
    InvalidJson,
    /// The file changed on disk; "Reload" re-opens it.
    FileChanged,
    /// Read as JSON, but it looks like JSON Lines: "View as records" / "No, treat as
    /// JSON" (step 16).
    LooksLikeJsonLines,
}

/// A message bar above the content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banner {
    /// Kind (colour, actions).
    pub kind: BannerKind,
    /// One-line message.
    pub message: String,
    /// Copyable details.
    pub details: String,
}

/// The invalid-JSON banner for an index, if the document is invalid.
pub fn invalid_banner(path: &Path, loaded: &LoadedIndex) -> Option<Banner> {
    let Validation::Invalid(e) = loaded.index.validation() else {
        return None;
    };
    Some(Banner {
        kind: BannerKind::InvalidJson,
        message: e.to_string(),
        details: format!(
            "{e}\n\nFile: {}\nThe {} containers before the error can still be browsed.",
            path.display(),
            format::group_digits(loaded.index.nodes().len() as u64),
        ),
    })
}

/// Copyable details for an open error: the message, its causes and the debug form.
pub(crate) fn error_details(path: &Path, e: &Error) -> String {
    let mut text = format!("{e}\n\nFile: {}", path.display());
    let mut source = std::error::Error::source(e);
    while let Some(s) = source {
        text.push_str(&format!("\nCaused by: {s}"));
        source = s.source();
    }
    text.push_str(&format!("\nDebug: {e:?}"));
    text
}
