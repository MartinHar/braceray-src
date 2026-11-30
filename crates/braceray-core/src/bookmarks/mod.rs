//! Bookmarks: named nodes of a file, saved across app restarts (`bookmarks.json`).
//!
//! The store keeps one entry per file (by canonical path), newest first; the oldest
//! entries are dropped beyond [`MAX_FILES`]. Each entry remembers the file's identity at
//! the time it was saved ([`StoredIdentity`]). When the file is opened again,
//! [`resolve`] uses the stored byte offsets if the identity is the same, and otherwise
//! finds every bookmark again by its JSONPath (the file was regenerated or edited).
//!
//! Loading never fails: bad entries and bad bookmarks are skipped one by one.

mod resolve;

pub use resolve::{Described, Resolved, default_label, describe, resolve};

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::document::FileIdentity;

/// Bookmarks kept per file.
pub const MAX_PER_FILE: usize = 10_000;
/// Files kept in the store (least recently used ones are dropped).
pub const MAX_FILES: usize = 200;
/// Longest label, in characters (longer ones are cut).
pub const MAX_LABEL: usize = 200;
/// Format version written to the file.
pub const FORMAT_VERSION: u32 = 1;

/// One bookmark.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    /// Name shown in the panel (the last path segment unless renamed).
    pub label: String,
    /// JSONPath of the value (`$.orders[3].id`), used when the file changed.
    pub jsonpath: String,
    /// Offset of the value's first byte in the file it was saved for.
    pub byte_offset: u64,
    /// When it was added (seconds since 1970).
    pub created_at: u64,
    /// The path didn't resolve the last time the file changed ("⚠ not found"); the
    /// offset is stale. Kept until the user deletes it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_found: bool,
}

impl Bookmark {
    /// A new bookmark created now.
    pub fn new(label: impl Into<String>, jsonpath: impl Into<String>, byte_offset: u64) -> Self {
        Bookmark {
            label: clip_label(label.into()),
            jsonpath: jsonpath.into(),
            byte_offset,
            created_at: now_secs(),
            not_found: false,
        }
    }
}

/// Cuts `label` to [`MAX_LABEL`] characters.
pub fn clip_label(mut label: String) -> String {
    if let Some((i, _)) = label.char_indices().nth(MAX_LABEL) {
        label.truncate(i);
    }
    label
}

/// Seconds since 1970 (0 if the clock is before that).
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The parts of a [`FileIdentity`] that are saved: size, mtime and the head/tail hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredIdentity {
    /// File size in bytes.
    pub size: u64,
    /// Modification time in nanoseconds since 1970, if known.
    #[serde(default)]
    pub mtime_ns: Option<u64>,
    /// xxh3 of the first and last 1 MiB.
    pub content_hash: u64,
}

impl StoredIdentity {
    /// The saved form of `id`.
    pub fn of(id: &FileIdentity) -> Self {
        StoredIdentity {
            size: id.size,
            mtime_ns: id
                .mtime
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .and_then(|d| u64::try_from(d.as_nanos()).ok()),
            content_hash: id.content_hash,
        }
    }

    /// `true` if `id` is the same file content as when this was saved (same size, mtime
    /// and hash), so stored byte offsets are still right.
    pub fn matches(&self, id: &FileIdentity) -> bool {
        *self == StoredIdentity::of(id)
    }
}

/// The bookmarks of one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileBookmarks {
    /// Canonical path of the file.
    pub path: PathBuf,
    /// The file's identity when the offsets were saved.
    pub identity: StoredIdentity,
    /// In the user's order (the panel's order).
    pub bookmarks: Vec<Bookmark>,
}

/// Every file's bookmarks, most recently used first.
///
/// # Example
/// ```
/// use braceray_core::bookmarks::{Bookmark, BookmarkStore, FileBookmarks, StoredIdentity};
///
/// let mut store = BookmarkStore::default();
/// let identity = StoredIdentity { size: 10, mtime_ns: Some(1), content_hash: 7 };
/// store.put(FileBookmarks {
///     path: "/data/a.json".into(),
///     identity,
///     bookmarks: vec![Bookmark::new("id", "$.users[0].id", 12)],
/// });
/// let loaded = BookmarkStore::from_json(&store.to_json());
/// assert_eq!(loaded.get("/data/a.json".as_ref()).unwrap().bookmarks[0].jsonpath, "$.users[0].id");
/// // Garbage loads as an empty store.
/// assert!(BookmarkStore::from_json("not json").files().is_empty());
/// ```
#[derive(Debug, Clone, Default)]
pub struct BookmarkStore {
    files: Vec<Arc<FileBookmarks>>,
}

#[derive(Serialize)]
struct StoreOut<'a> {
    version: u32,
    files: Vec<&'a FileBookmarks>,
}

impl BookmarkStore {
    /// Parses the store file. Never fails: anything unreadable is skipped (a broken file
    /// gives an empty store).
    pub fn from_json(text: &str) -> BookmarkStore {
        let files = match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(mut obj)) => match obj.remove("files") {
                Some(Value::Array(files)) => files,
                _ => Vec::new(),
            },
            _ => {
                tracing::warn!("bookmarks: not a JSON object, starting empty");
                Vec::new()
            }
        };
        let mut store = BookmarkStore::default();
        for f in files {
            if let Some(entry) = entry_from(f)
                && store.get(&entry.path).is_none()
                && store.files.len() < MAX_FILES
            {
                store.files.push(Arc::new(entry));
            }
        }
        store
    }

    /// Serializes to JSON (compact: the file can hold up to 2 million bookmarks).
    pub fn to_json(&self) -> String {
        let out = StoreOut {
            version: FORMAT_VERSION,
            files: self.files.iter().map(|f| &**f).collect(),
        };
        // Plain strings and numbers can't fail to serialize; an empty object loads as an
        // empty store, just in case.
        serde_json::to_string(&out).unwrap_or_else(|_| "{}".to_owned())
    }

    /// The bookmarks of `path` (canonical), if any.
    pub fn get(&self, path: &Path) -> Option<&FileBookmarks> {
        self.files.iter().find(|f| f.path == path).map(|f| &**f)
    }

    /// Every file, most recently used first.
    pub fn files(&self) -> &[Arc<FileBookmarks>] {
        &self.files
    }

    /// Saves `entry` as the most recently used file (replacing its old entry). An entry
    /// without bookmarks removes the file. Keeps at most [`MAX_PER_FILE`] bookmarks and
    /// [`MAX_FILES`] files.
    pub fn put(&mut self, mut entry: FileBookmarks) {
        self.files.retain(|f| f.path != entry.path);
        if entry.bookmarks.is_empty() {
            return;
        }
        entry.bookmarks.truncate(MAX_PER_FILE);
        self.files.insert(0, Arc::new(entry));
        self.files.truncate(MAX_FILES);
    }

    /// Marks `path` as just used (keeps it from being dropped). Returns `true` if it moved.
    pub fn touch(&mut self, path: &Path) -> bool {
        match self.files.iter().position(|f| f.path == path) {
            Some(0) | None => false,
            Some(i) => {
                let f = self.files.remove(i);
                self.files.insert(0, f);
                true
            }
        }
    }
}

/// One file entry from JSON; bad bookmarks are skipped, a bad path or identity drops it.
fn entry_from(v: Value) -> Option<FileBookmarks> {
    let Value::Object(mut obj) = v else {
        return None;
    };
    let path: PathBuf = serde_json::from_value(obj.remove("path")?).ok()?;
    if path.as_os_str().is_empty() {
        return None;
    }
    let identity: StoredIdentity = serde_json::from_value(obj.remove("identity")?).ok()?;
    let Some(Value::Array(list)) = obj.remove("bookmarks") else {
        return None;
    };
    let bookmarks: Vec<Bookmark> = list
        .into_iter()
        .filter_map(|b| serde_json::from_value::<Bookmark>(b).ok())
        .filter(|b| b.jsonpath.starts_with('$'))
        .map(|mut b| {
            b.label = clip_label(b.label);
            b
        })
        .take(MAX_PER_FILE)
        .collect();
    (!bookmarks.is_empty()).then_some(FileBookmarks {
        path,
        identity,
        bookmarks,
    })
}
