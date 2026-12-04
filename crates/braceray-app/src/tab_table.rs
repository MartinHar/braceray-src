//! The table view of a tab (step 16b): which array a table would show, opening it, and
//! the tree ↔ table link.

use braceray_core::job::Repaint;
use braceray_core::nav::{Child, Container, Navigator, PathSegment};
use braceray_core::path::{DEFAULT_JS_ROOT, PathFormat, decode_key, format_path};
use braceray_core::table::{NotTable, table_source};
use braceray_core::tree::RowItem;

use crate::tab::OpenDocument;
use crate::table_view::TableView;

/// Tooltip of the Table button while the full index builds.
pub const NOT_READY: &str = "Table view is available once indexing is done";

/// What a table would show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableTarget {
    /// The value (array, or the JSON Lines records root).
    pub child: Child,
    /// Its container.
    pub array: Container,
}

impl OpenDocument {
    /// The array the Table button would open: the tree selection, or its nearest
    /// enclosing array. `Err` with a reason for the tooltip.
    pub fn table_target(&self) -> Result<TableTarget, &'static str> {
        let tree = self.tree.as_ref().ok_or(NOT_READY)?;
        if tree.full_index().is_none() {
            return Err(NOT_READY);
        }
        let nav = tree.nav();
        let mut row = tree.selected;
        let mut reason = NotTable::NotArray;
        while let Some(r) = row {
            if let Some(found) = tree.row(r)
                && let RowItem::Value(v) = found.item
            {
                match table_source(&nav, &v.child) {
                    Ok(array) => {
                        return Ok(TableTarget {
                            child: v.child,
                            array,
                        });
                    }
                    Err(NotTable::NotArray) => {}
                    // An array that isn't a table: say why instead of looking further up.
                    Err(e) => {
                        reason = e;
                        break;
                    }
                }
            }
            row = tree.model.parent(r);
        }
        if tree.selected.is_none()
            && let Some(root) = nav.root()
        {
            return table_source(&nav, &root)
                .map(|array| TableTarget { child: root, array })
                .map_err(NotTable::reason);
        }
        Err(reason.reason())
    }

    /// `true` while the table is shown.
    pub fn table_shown(&self) -> bool {
        self.table.as_ref().is_some_and(|t| t.on)
    }

    /// Shows the table of `target` (or of the selection), reusing the open table when it
    /// shows the same array.
    pub fn open_table(
        &mut self,
        target: Option<Child>,
        repaint: &Repaint,
    ) -> Result<(), &'static str> {
        let target = match target {
            Some(child) => {
                let tree = self.tree.as_ref().ok_or(NOT_READY)?;
                let array = table_source(&tree.nav(), &child).map_err(NotTable::reason)?;
                TableTarget { child, array }
            }
            None => self.table_target()?,
        };
        if let Some(table) = self.table.as_mut()
            && table.root_array() == target.array
        {
            table.on = true;
            return Ok(());
        }
        let tree = self.tree.as_ref().ok_or(NOT_READY)?;
        let nav = tree.nav();
        let (crumbs, path) = root_crumbs(&nav, &target);
        self.table = Some(TableView::open(
            tree.shared(),
            target.array,
            crumbs,
            path,
            repaint,
        ));
        Ok(())
    }

    /// Every frame: the table's jobs, and following the tree selection.
    pub fn update_table(
        &mut self,
        repaint: &Repaint,
        saved: impl Fn(&str) -> Option<crate::settings::TableLayout>,
    ) {
        let (Some(table), Some(tree)) = (self.table.as_mut(), self.tree.as_ref()) else {
            return;
        };
        table.poll(repaint, saved);
        if table.on {
            let span = tree.selected_spans().map(|(_, v)| v);
            table.follow_tree(span, repaint);
        }
    }
}

/// Breadcrumb pieces and layout key of a first-level table.
fn root_crumbs(nav: &Navigator<'_>, target: &TableTarget) -> (Vec<String>, String) {
    if target.array.records {
        return (vec!["Records".to_owned()], "#records".to_owned());
    }
    let path = nav.path_of(&nav.node_at_offset(target.child.value.start));
    // `node_at_offset` of a container's first byte is the container itself.
    let mut crumbs = vec!["$".to_owned()];
    for seg in &path {
        crumbs.push(match seg {
            PathSegment::Key(span) => decode_key(span.slice(nav.bytes())),
            PathSegment::Index(i) => format!("[{i}]"),
        });
    }
    let key = format_path(nav.bytes(), &path, PathFormat::JsonPath, DEFAULT_JS_ROOT);
    (crumbs, key)
}
