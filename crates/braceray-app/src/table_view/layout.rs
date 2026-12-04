//! Column order, widths and hidden columns of a table, and their saved form.

use std::path::Path;

use braceray_core::table::Columns;

use crate::settings::{TableLayout, WIDTH_RANGE};

/// Narrowest column.
pub const MIN_WIDTH: f32 = 40.0;
/// Width of a new column before the user resizes it (also capped by its name).
pub const DEFAULT_WIDTH: f32 = 160.0;

/// Order, widths and visibility of the columns (by column id).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ColumnLayout {
    order: Vec<usize>,
    widths: Vec<f32>,
    hidden: Vec<bool>,
    visible: Vec<usize>,
    /// Widths come from a saved layout or were fitted to the first rows shown.
    fitted: bool,
}

impl ColumnLayout {
    /// The default layout of `columns` ([`Columns::display_order`]), with a saved layout
    /// applied: its columns first in its order and widths, its hidden columns hidden, new
    /// columns after them.
    pub fn new(columns: &Columns, saved: Option<&TableLayout>) -> Self {
        let n = columns.len();
        let widths = columns
            .as_slice()
            .iter()
            .map(|c| (c.name.chars().count() as f32 * 7.5 + 34.0).clamp(80.0, DEFAULT_WIDTH))
            .collect();
        let mut layout = ColumnLayout {
            order: columns.display_order(),
            widths,
            hidden: vec![false; n],
            visible: Vec::new(),
            fitted: saved.is_some(),
        };
        if let Some(saved) = saved {
            let id_of = |name: &str| columns.as_slice().iter().position(|c| c.name == name);
            let mut order = Vec::with_capacity(n);
            for (name, width) in &saved.columns {
                if let Some(id) = id_of(name)
                    && !order.contains(&id)
                {
                    order.push(id);
                    layout.widths[id] = width.clamp(MIN_WIDTH, WIDTH_RANGE.1);
                }
            }
            for &id in &layout.order {
                if !order.contains(&id) {
                    order.push(id);
                }
            }
            layout.order = order;
            for name in &saved.hidden {
                if let Some(id) = id_of(name) {
                    layout.hidden[id] = true;
                }
            }
        }
        layout.refresh();
        layout
    }

    fn refresh(&mut self) {
        self.visible = self
            .order
            .iter()
            .copied()
            .filter(|&id| !self.hidden.get(id).copied().unwrap_or(true))
            .collect();
    }

    /// Visible column ids, left to right.
    pub fn visible(&self) -> &[usize] {
        &self.visible
    }

    /// All column ids in display order (hidden ones too).
    pub fn order(&self) -> &[usize] {
        &self.order
    }

    /// Width of column `id`.
    pub fn width(&self, id: usize) -> f32 {
        self.widths.get(id).copied().unwrap_or(DEFAULT_WIDTH)
    }

    /// Sets the width of column `id`.
    pub fn set_width(&mut self, id: usize, width: f32) {
        if let Some(w) = self.widths.get_mut(id) {
            *w = width.clamp(MIN_WIDTH, WIDTH_RANGE.1);
        }
    }

    /// `false` until the widths were fitted to content (or came from a saved layout).
    pub fn is_fitted(&self) -> bool {
        self.fitted
    }

    /// Sets the widths measured from the first rows shown; columns not named keep theirs.
    pub fn fit(&mut self, widths: impl IntoIterator<Item = (usize, f32)>) {
        for (id, w) in widths {
            self.set_width(id, w);
        }
        self.fitted = true;
    }

    /// `true` if column `id` is hidden.
    pub fn is_hidden(&self, id: usize) -> bool {
        self.hidden.get(id).copied().unwrap_or(false)
    }

    /// Hides or shows column `id`; the last visible column can't be hidden.
    pub fn set_hidden(&mut self, id: usize, hidden: bool) {
        if hidden && self.visible.len() <= 1 {
            return;
        }
        if let Some(h) = self.hidden.get_mut(id) {
            *h = hidden;
        }
        self.refresh();
    }

    /// Moves the visible column at position `from` to position `to` (among visible ones).
    pub fn move_visible(&mut self, from: usize, to: usize) {
        let (Some(&id), Some(&target)) = (self.visible.get(from), self.visible.get(to)) else {
            return;
        };
        if id == target {
            return;
        }
        let Some(src) = self.order.iter().position(|&x| x == id) else {
            return;
        };
        self.order.remove(src);
        let dst = self.order.iter().position(|&x| x == target).unwrap_or(0);
        let dst = if to > from { dst + 1 } else { dst };
        self.order.insert(dst.min(self.order.len()), id);
        self.refresh();
    }

    /// The saved form of this layout.
    pub fn to_saved(&self, columns: &Columns, path: &Path, table: &str) -> TableLayout {
        let name = |id: usize| columns.get(id).map(|c| c.name.clone()).unwrap_or_default();
        TableLayout {
            path: path.to_path_buf(),
            table: table.to_owned(),
            columns: self
                .order
                .iter()
                .map(|&id| (name(id), self.width(id)))
                .collect(),
            hidden: self
                .order
                .iter()
                .filter(|&&id| self.is_hidden(id))
                .map(|&id| name(id))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use braceray_core::index::{IndexOptions, build_bytes};
    use braceray_core::nav::Navigator;
    use braceray_core::table::{Discovery, discover_columns};
    use braceray_core::{CancelToken, Progress};

    fn columns(bytes: &[u8]) -> Columns {
        let idx = build_bytes(
            bytes,
            &IndexOptions::default(),
            &CancelToken::new(),
            &Progress::default(),
        )
        .unwrap();
        let nav = Navigator::new(bytes, &idx);
        let array = nav.root_container().unwrap();
        discover_columns(
            &nav,
            &array,
            Discovery::Full,
            &CancelToken::new(),
            &Progress::default(),
        )
        .unwrap()
    }

    #[test]
    fn move_hide_and_restore() {
        let cols = columns(br#"[{"a": 1, "b": 2, "c": 3, "d": 4}]"#);
        let mut l = ColumnLayout::new(&cols, None);
        assert_eq!(l.visible(), [0, 1, 2, 3]);
        l.move_visible(3, 0);
        assert_eq!(l.visible(), [3, 0, 1, 2]);
        l.move_visible(0, 2);
        assert_eq!(l.visible(), [0, 1, 3, 2]);
        l.set_hidden(1, true);
        assert_eq!(l.visible(), [0, 3, 2]);
        l.set_width(2, 5.0);
        assert_eq!(l.width(2), MIN_WIDTH);
        let saved = l.to_saved(&cols, Path::new("/f.json"), "$");
        assert_eq!(saved.hidden, ["b"]);
        // A file with a new column "e" and without "c": the saved order, then the new one.
        let cols2 = columns(br#"[{"a": 1, "b": 2, "d": 4, "e": 5}]"#);
        let l2 = ColumnLayout::new(&cols2, Some(&saved));
        let names: Vec<_> = l2
            .visible()
            .iter()
            .map(|&i| cols2.get(i).unwrap().name.as_str())
            .collect();
        assert_eq!(names, ["a", "d", "e"]);
        // The last visible column stays.
        let one = columns(br#"[{"a": 1}]"#);
        let mut l3 = ColumnLayout::new(&one, None);
        l3.set_hidden(0, true);
        assert_eq!(l3.visible(), [0]);
    }
}
