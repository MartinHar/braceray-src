//! Saved table column layouts (step 16b): per file and per table (the array's path).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::Settings;

/// Tables whose layout is remembered (over all files).
pub const MAX_TABLE_LAYOUTS: usize = 200;
/// Columns kept per saved layout.
pub const MAX_LAYOUT_COLUMNS: usize = 2_000;
/// Allowed column widths.
pub const WIDTH_RANGE: (f32, f32) = (24.0, 2_000.0);

/// The column layout of one table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableLayout {
    /// Canonical path of the file.
    pub path: PathBuf,
    /// The table's array (its JSONPath; `#records` for JSON Lines records).
    pub table: String,
    /// Column names in display order, with their widths.
    pub columns: Vec<(String, f32)>,
    /// Hidden column names.
    pub hidden: Vec<String>,
}

impl Settings {
    /// The saved layout of `table` in the file at canonical path `path`.
    pub fn table_layout(&self, path: &Path, table: &str) -> Option<&TableLayout> {
        self.table_layouts
            .iter()
            .find(|l| l.path == path && l.table == table)
    }

    /// Saves a layout (newest first; the oldest beyond [`MAX_TABLE_LAYOUTS`] go).
    pub fn set_table_layout(&mut self, layout: TableLayout) {
        self.table_layouts
            .retain(|l| !(l.path == layout.path && l.table == layout.table));
        self.table_layouts.insert(0, layout);
        self.clean_table_layouts();
    }

    /// Drops empty, duplicate and excess entries; clamps widths.
    pub(super) fn clean_table_layouts(&mut self) {
        let mut seen: Vec<(PathBuf, String)> = Vec::new();
        self.table_layouts.retain(|l| {
            let key = (l.path.clone(), l.table.clone());
            let keep = !l.path.as_os_str().is_empty() && !seen.contains(&key);
            if keep {
                seen.push(key);
            }
            keep
        });
        self.table_layouts.truncate(MAX_TABLE_LAYOUTS);
        for l in &mut self.table_layouts {
            l.columns.truncate(MAX_LAYOUT_COLUMNS);
            l.hidden.truncate(MAX_LAYOUT_COLUMNS);
            for (_, w) in &mut l.columns {
                *w = if w.is_finite() {
                    w.clamp(WIDTH_RANGE.0, WIDTH_RANGE.1)
                } else {
                    WIDTH_RANGE.0
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(path: &str, table: &str, width: f32) -> TableLayout {
        TableLayout {
            path: PathBuf::from(path),
            table: table.to_owned(),
            columns: vec![("id".to_owned(), width), ("name".to_owned(), 90.0)],
            hidden: vec!["name".to_owned()],
        }
    }

    #[test]
    fn layouts_round_trip_and_stay_bounded() {
        let mut s = Settings::default();
        s.set_table_layout(layout("/a.json", "$", 80.0));
        s.set_table_layout(layout("/a.json", "$.items", 1e9));
        s.set_table_layout(layout("/a.json", "$", 120.0));
        assert_eq!(s.table_layouts.len(), 2);
        assert_eq!(
            s.table_layout(Path::new("/a.json"), "$").unwrap().columns[0].1,
            120.0
        );
        let big = s.table_layout(Path::new("/a.json"), "$.items").unwrap();
        assert_eq!(big.columns[0].1, WIDTH_RANGE.1);
        let back = Settings::from_json(&s.to_json());
        assert_eq!(back.table_layouts, s.table_layouts);
        for i in 0..MAX_TABLE_LAYOUTS + 10 {
            s.set_table_layout(layout(&format!("/f{i}.json"), "$", 50.0));
        }
        assert_eq!(s.table_layouts.len(), MAX_TABLE_LAYOUTS);
        assert!(s.table_layout(Path::new("/a.json"), "$").is_none());
    }
}
