//! State of one tab's table view (step 16b): a stack of tables (drill-down levels), the
//! columns and their layout, sorting, the "only rows with matches" filter, the cell
//! selection, and the background jobs behind them. Work per frame is proportional to the
//! rows and columns on screen.

mod jobs;
mod layout;

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use braceray_core::Document;
use braceray_core::job::Repaint;
use braceray_core::nav::{Child, Container, NavCache, Navigator, Span};
use braceray_core::table::{Columns, SortOrder, TableRows, element_count_if_ready, rows_if_ready};

pub use jobs::Busy;
pub use layout::{ColumnLayout, DEFAULT_WIDTH, MIN_WIDTH};

use crate::tree_view::{Source, navigator};

/// One table of the drill-down stack.
#[derive(Debug)]
pub struct Level {
    /// The array (or object, shown as one row) of this table.
    pub array: Container,
    /// Breadcrumb pieces for this level (`$`, or `[314585]` and `items` after a drill).
    pub crumbs: Vec<String>,
    /// The array's path, the key of its saved layout.
    pub path: String,
    /// The columns, once discovered.
    pub columns: Option<Arc<Columns>>,
    /// Order, widths and hidden columns.
    pub layout: ColumnLayout,
    /// Sort column (id) and direction.
    pub sort: Option<(usize, SortOrder)>,
    /// Show only the rows that hold search matches.
    pub only_matches: bool,
    /// Display row → element index (`None`: the identity).
    pub view: Option<Arc<Vec<u32>>>,
    perm: Option<Arc<Vec<u32>>>,
    matches: Option<Arc<Vec<u64>>>,
    /// Scroll position in rows (the top row is `scroll.floor()`).
    pub scroll: f64,
    /// Horizontal scroll in points.
    pub scroll_x: f32,
    /// Bring this display row into view on the next frame.
    pub scroll_to: Option<u64>,
    /// Bring this visible column position into view on the next frame.
    pub scroll_to_col: Option<usize>,
    /// The cell under the keyboard cursor: (display row, visible column position).
    pub cursor: Option<(u64, usize)>,
    /// The other corner of a rectangle selection.
    pub anchor: Option<(u64, usize)>,
}

impl Level {
    fn new(array: Container, crumbs: Vec<String>, path: String) -> Self {
        Level {
            array,
            crumbs,
            path,
            columns: None,
            layout: ColumnLayout::default(),
            sort: None,
            only_matches: false,
            view: None,
            perm: None,
            matches: None,
            scroll: 0.0,
            scroll_x: 0.0,
            scroll_to: None,
            scroll_to_col: None,
            cursor: None,
            anchor: None,
        }
    }

    /// Element index of display row `row`.
    pub fn element(&self, row: u64) -> Option<u64> {
        match &self.view {
            Some(v) => v.get(usize::try_from(row).ok()?).map(|&e| u64::from(e)),
            None => Some(row),
        }
    }

    /// The selected rectangle: display rows and visible column positions (inclusive).
    pub fn selection(&self) -> Option<(Range<u64>, Range<usize>)> {
        let (r, c) = self.cursor?;
        let (ar, ac) = self.anchor.unwrap_or((r, c));
        Some((r.min(ar)..r.max(ar) + 1, c.min(ac)..c.max(ac) + 1))
    }
}

/// Table selections the tree may still be catching up with.
const OWN_SELECT_KEPT: usize = 32;

/// Table state of one tab.
pub struct TableView {
    doc: Arc<Document>,
    source: Source,
    cache: Arc<NavCache>,
    /// The drill-down stack (never empty).
    pub levels: Vec<Level>,
    /// The table is shown (instead of the tree / raw panes).
    pub on: bool,
    /// The layout changed: the app saves it (then clears this).
    pub layout_dirty: bool,
    /// A short message (e.g. a failed job).
    pub notice: Option<String>,
    jobs: jobs::Jobs,
    /// Bumped whenever rows may read differently.
    generation: u64,
    rows_cache: Option<(Vec<u64>, u64, Rc<TableRows>)>,
    /// The tree selection the table last followed.
    synced: Option<Span>,
    /// Cells selected in the table, oldest first: the tree follows them, the table
    /// needn't follow back.
    own_select: std::collections::VecDeque<u64>,
}

impl std::fmt::Debug for TableView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TableView")
            .field("levels", &self.levels.len())
            .field("on", &self.on)
            .finish_non_exhaustive()
    }
}

impl TableView {
    /// A table of `array` (breadcrumb pieces `crumbs`, layout key `path`); starts the
    /// column discovery on a worker.
    pub fn open(
        shared: (Arc<Document>, Source, Arc<NavCache>),
        array: Container,
        crumbs: Vec<String>,
        path: String,
        repaint: &Repaint,
    ) -> Self {
        let (doc, source, cache) = shared;
        let mut view = TableView {
            doc,
            source,
            cache,
            levels: vec![Level::new(array, crumbs, path)],
            on: true,
            layout_dirty: false,
            notice: None,
            jobs: jobs::Jobs::default(),
            generation: 0,
            rows_cache: None,
            synced: None,
            own_select: std::collections::VecDeque::new(),
        };
        view.discover(false, repaint);
        view
    }

    /// A navigator over the document.
    pub fn nav(&self) -> Navigator<'_> {
        navigator(&self.doc, &self.source, &self.cache)
    }

    /// The document.
    pub fn document(&self) -> &Arc<Document> {
        &self.doc
    }

    /// The current (innermost) table.
    pub fn level(&self) -> &Level {
        // The stack is never empty: `open` pushes one level and `pop` keeps the last.
        &self.levels[self.levels.len() - 1]
    }

    /// The current table, mutably.
    pub fn level_mut(&mut self) -> &mut Level {
        let last = self.levels.len() - 1;
        &mut self.levels[last]
    }

    /// The root array of the table (the first level).
    pub fn root_array(&self) -> Container {
        self.levels[0].array
    }

    /// Number of display rows of the current table, when known without slow work.
    pub fn row_count(&self) -> Option<u64> {
        let level = self.level();
        if let Some(v) = &level.view {
            return Some(v.len() as u64);
        }
        if let Some(c) = &level.columns {
            return Some(c.total_rows());
        }
        element_count_if_ready(&self.nav(), &level.array)
    }

    /// Opens a nested value of the current table one level down.
    pub fn drill(&mut self, cell: Container, crumbs: Vec<String>, path: String, repaint: &Repaint) {
        self.jobs.cancel_level();
        self.levels.push(Level::new(cell, crumbs, path));
        self.changed();
        self.discover(false, repaint);
    }

    /// Goes back to level `depth` (0 = the first table).
    pub fn pop_to(&mut self, depth: usize, repaint: &Repaint) {
        if depth + 1 >= self.levels.len() {
            return;
        }
        self.jobs.cancel_level();
        self.levels.truncate(depth + 1);
        self.changed();
        if self.level().columns.is_none() {
            self.discover(false, repaint);
        }
    }

    /// Rows `range` of the display order (cached for the frame); asks workers to prepare
    /// what isn't readable yet.
    pub fn rows(&mut self, range: Range<u64>, repaint: &Repaint) -> Rc<TableRows> {
        let level = self.level();
        let Some(columns) = level.columns.clone() else {
            return Rc::new(TableRows::default());
        };
        let indices: Vec<u64> = range.filter_map(|r| level.element(r)).collect();
        if let Some((cached, generation, rows)) = &self.rows_cache
            && *cached == indices
            && *generation == self.generation
        {
            return Rc::clone(rows);
        }
        let array = level.array;
        let rows = Rc::new(rows_if_ready(&self.nav(), &array, &columns, &indices));
        for c in &rows.pending {
            self.jobs.prepare(&self.shared(), *c, repaint);
        }
        self.rows_cache = Some((indices, self.generation, Rc::clone(&rows)));
        rows
    }

    /// What a worker needs to build its own navigator.
    pub fn shared(&self) -> (Arc<Document>, Source, Arc<NavCache>) {
        (
            Arc::clone(&self.doc),
            self.source.clone(),
            Arc::clone(&self.cache),
        )
    }

    /// Rows may read differently (a prepared container, new columns or view).
    fn changed(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.rows_cache = None;
    }

    /// The tree selected the value `span` (key-or-value): scroll to its cell. `None` when
    /// the selection is unchanged or came from the table itself.
    pub fn follow_tree(&mut self, span: Option<Span>, repaint: &Repaint) {
        if span == self.synced {
            return;
        }
        self.synced = span;
        let Some(span) = span else {
            return;
        };
        // The tree catches up with the table's own selections in order; quick arrow
        // presses can queue several, and an older one must not pull the cursor back.
        let end = span.end.max(span.start + 1);
        if let Some(i) = self
            .own_select
            .iter()
            .position(|&o| o >= span.start && o < end)
        {
            self.own_select.drain(..=i);
            return;
        }
        self.locate(span.end.saturating_sub(1).max(span.start), repaint);
    }

    /// A cell was selected in the table (the tree follows; the table doesn't follow back).
    pub fn selected_in_table(&mut self, offset: u64) {
        if self.own_select.len() >= OWN_SELECT_KEPT {
            self.own_select.pop_front();
        }
        self.own_select.push_back(offset);
    }

    /// The cell of the current table at (display row, visible column position), if that
    /// row is in `rows`.
    pub fn cell(&self, rows: &TableRows, row: u64, col: usize) -> Option<Child> {
        let level = self.level();
        let id = *level.layout.visible().get(col)?;
        let element = level.element(row)?;
        let r = rows.rows.iter().find(|r| r.index == element)?;
        r.cells.get(id).copied().flatten()
    }
}
