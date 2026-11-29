# Step 16b — Table / grid view

**Phase:** v1 · **Depends on:** 07, 09, 11, 16 · **Added:** 2026-11-29 (Martin; ADR 037)

## Goal
Show an **array of objects** (or the records of an NDJSON file) as a spreadsheet-like table: one row per element, one column per key. It must work on the 2 GB `orders` file (2.45 M rows) at 60 fps, touch only the rows on screen, and stay in sync with the tree, raw view and search.

## Entry points
- View switcher: **Tree · Split · Raw · Table** (`Mod+4`). Table is enabled when the selected node (or its nearest enclosing array) is an array whose sampled elements are mostly objects, or when the file is NDJSON. Otherwise the button is disabled, with a tooltip saying why.
- Tree context menu: **Open as table** on an array node (also on NDJSON's "Records" root).
- Clicking a nested array or object cell opens it as a table one level down. A breadcrumb above the table (`$ › orders › [314585] › items`) goes back up.

## Columns (core: `braceray-core::table`)
- **Column discovery:** sample the first 10,000 elements (and 1,000 spread evenly over the rest, using element checkpoints) and collect keys in first-seen order, counting how often each key appears. Columns that appear in < 1 % of the sample go to the end. A **"Scan all rows for columns"** action does an exact pass on a worker, with progress and Cancel.
- The discovery API (`discover_columns(index, array, Sample | Full, cancel) -> Columns`) is **shared with the CSV export of step 17**, so both always agree on columns.
- A leading **`#`** column shows the element index (NDJSON: the line number). Elements that aren't objects (a stray number or string in the array) show their value in a single **`(value)`** column.
- The user can resize, reorder (drag the header), hide and show columns (header context menu → checklist). The layout is stored per file in settings, next to bookmarks (step 15).

## Cells
- Rows are virtualized vertically **and** columns horizontally: per frame, work is proportional to visible rows × visible columns, never to the row or column count (wide fixtures can have 1,000+ keys).
- To build a visible row: jump to element *i* via the element checkpoints (step 04 / 07), walk its direct children **once**, and map each key to its column through a key → column hash map (keys are compared as raw bytes; no allocation per cell). Rows on screen are cached for the frame, like the tree.
- With an adaptive (shallow) index on minified files, elements below the indexed depth are tokenized on demand from their byte range, the same path the tree uses.
- Rendering: strings shown with their escapes decoded (lossy UTF-8, truncated to the column width, full text in the tooltip). Numbers right-aligned, as written. `true` / `false` / `null` in the type colour. A missing key shows an empty, dimmed cell (so "missing" and `null` look different). A nested object or array shows `{12}` / `[3]` plus a compact preview, and opens one level down on click.
- Huge values (e.g. a 200 MB string) show a size badge and are never decoded fully (same rule as the tree).

## Sorting and filtering
- **Sort by column** (click the header, then click again to reverse, then a third time for none): a background job extracts one sort key per row (numbers as `f64`, strings as a 16-byte prefix + offset for tie-breaks, missing / `null` last), then sorts a `Vec<u32>` row permutation in parallel. Progress and Cancel. Memory ≤ 24 bytes per row (≈ 60 MB for 2.45 M rows). The unsorted table stays usable while the sort runs.
- **"Only rows with matches"** toggle: when a search is active, it shows only the rows that contain a match (a row-number list built from the search results on a worker), with matching cells highlighted. A per-column quick filter is out of scope for v1 (backlog).

## Selection, sync and copy
- Clicking a cell selects that value node, and the selection is shared (step 07 model): Split view scrolls the raw view to it, the breadcrumb shows its path, and `Mod+Shift+C` copies the path (`$[314585].customer.email`).
- Selecting a node in the tree that lies inside the table's array scrolls the table to that row and column.
- Search results inside the table's array: F3 / Shift+F3 move through matches cell by cell.
- **Copy:** `Mod+C` copies the selected cell's value. Shift-click / drag selects a rectangle, and `Mod+C` then copies it as **TSV**, which pastes into Excel or Sheets (size guard as in step 11; big selections are built on a worker).
- Keyboard: arrow keys move the cell selection; `Home` / `End`, `PageUp` / `PageDown`; `Enter` opens a nested cell; `Backspace` goes up one level.

## Acceptance criteria
- [ ] `orders_2g.json`: **Open as table** on the root shows the first rows with correct columns in **< 200 ms** (warm, sampled discovery), also on `orders_min_2g.json` (adaptive index).
- [ ] Scrolling (wheel and scrollbar drag, top to bottom) through 2.45 M rows, and horizontally through a 1,000-column fixture: CPU frame p99 **< 16 ms** (debug overlay).
- [ ] Sorting 2.45 M rows by a numeric column finishes in **< 3 s** warm, and by a string column in **< 5 s**; Cancel stops it within 50 ms; memory as specified.
- [ ] Cell values, missing keys and `null` match a serde oracle on small fixtures (proptest: random arrays of objects with missing keys, nested values and non-object elements).
- [ ] Column discovery equals the oracle (first-seen key order) for the full scan; the sampled result is a prefix-consistent subset.
- [ ] Clicking a cell selects the same node in the tree and raw view, and the copied path resolves to that value; tree → table sync works.
- [ ] Nested drill-down and breadcrumb back work at depth ≥ 3; `deep_100k.json` doesn't crash (no recursion).
- [ ] NDJSON (`logs_1g.ndjson`): records as rows, invalid lines shown as a red ⚠ row with the error, and the `#` column shows line numbers.
- [ ] TSV copy of a rectangle pastes into LibreOffice with correct Unicode, tabs and newlines inside cells quoted.
- [ ] Column layout (order, widths, hidden) is restored when the file is opened again.

## Tests
- Core: `discover_columns` oracle tests and a proptest; `row_cells` against a serde walk; sort-key extraction and permutation against a `Vec<serde_json::Value>` sort on small fixtures; cancel behaviour.
- Bench (criterion): `table_100m/viewport_rows` (40 rows × 12 columns at a random row, µs-level), `table_100m/discover_sampled`, `table_2g/sort_numeric` (big-file test, not in `--quick`).
- Fixtures: add `wide_objects` (1,000 keys per element) and `sparse_objects` (keys missing at random) to `gen-fixtures`.
- kittest: switch to Table view, header-click sort indicator, drill down and back, cell selection syncs with the tree, `Mod+C` / TSV copy.
