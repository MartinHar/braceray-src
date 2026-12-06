# Changelog

All notable changes to this project are documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.0.0] - 2026-12-06

### Added
- Compare two files: the compare button next to **+** in the sidebar (or "Compare two files…" on the start page, or `braceray --compare a.json b.json`). Choose files A and B (the visible file starts as A; drop files on the page to fill both), how array elements pair (by position, by a key field such as `id` with suggestions from the file, or best match for inserted and removed elements) and whether key order and number spelling (`1.50` vs `1.5`) count. Whitespace never counts and neither file is loaded into memory: two 1 GB files compare in about a second. The results show the number of differences, chips to filter by Changed / Added / Removed / Type changed / Reordered, a table of path and both values (rows tinted by kind) with a ruler beside the scrollbar showing where the differences are, and the selected difference side by side with the changed part marked. Previous / Next or F7 / Shift+F7 step through them; **Show in A / Show in B** opens the file at that value. **Export…** writes the differences as JSON or as a JSON Patch (RFC 6902) that turns A into B. Comparisons stay in the sidebar until closed (×, Ctrl/Cmd+W). Right-click an open file in the sidebar → **Compare with…** to compare it with another file.

- Export: **Export…** in the results header saves every search or JSONPath match as JSON — the record holding it (default for arrays and JSON Lines), the nearest object, or the matched value; a JSON array or JSON Lines; as in the file, pretty or minified; optionally with each item's path. A record with several matches is written once. Right-click a value → **Export value…**; right-click an array → **Export as CSV…**, or **Export as CSV…** above the table (its visible columns, order and sort). The CSV dialog lists the columns to tick and reorder, can scan every element for rare keys, writes nested objects as JSON text or as `customer.email` columns, and has comma / semicolon / tab, CRLF / LF, a UTF-8 BOM for Excel (on), the text for `null`, and formula protection (on). Exports run in the background with progress and Stop in the path bar; a stopped or failed export leaves no file, and the file you have open is never overwritten. When done, the path bar says what was written ("Exported 12,010 rows × 8 columns to orders.csv in 0.4 s"), and warns when Excel won't show every row.
- **Convert to UTF-8…** on the "This file is UTF-16 / UTF-32" screen writes a UTF-8 copy next to the file (`name.utf8.json`, you choose where), with progress and Stop, and opens it in the same tab. The original isn't changed.

### Changed
- Buttons look and move the same everywhere: one height per kind, text centred on whole pixels, and a short fade on hover and press. Dialog buttons sit at the right edge with the main action last.

### Fixed
- The compare page ran past the right edge of the window, wasn't centred on wide windows, and its "Options" column didn't line up with file B.
- macOS: after maximising the window (green button or a double-click on the toolbar), the content showed blurry at the old size for a few seconds before it redrew.
- macOS: in full screen the window buttons no longer stay hidden at the top edge, so the window can leave full screen again.

## [1.0.1] - 2026-12-04

### Added
- Regex search: the `.*` toggle in the search field (Rust regex syntax, Unicode). `^` and `$` match at line starts and ends; a match stops at a line break and at 64 KiB; patterns that can match empty text are refused. An invalid pattern shows its problem right under the field ("Unclosed group at position 1").
- Search in keys or values: the `All ▾` chip in the search field (Keys only / Values only). A match counts when it lies inside one key or one value (a string with its quotes, a number, `true`, `false` or `null`). Works with plain text and regex, also while the file is still being indexed.
- Settings → Search → Remember search options (on by default): match case, whole word, regex and keys / values come back at the next start.
- JSONPath queries (RFC 9535) in the search field: type a query starting with `$` (the `$` toggle turns on by itself; click it to search for the text instead), like `$..price`, `$.items[*].email` or `$.items[?@.price > 10]`. Filters with `&&`, `||`, `!`, comparisons and the functions `length`, `count`, `match`, `search` and `value`. Results come in the results list in file order, each value once, with exact counts, progress and cancel; on a 2 GB file `$..price` takes about a second. A lone `$` shows examples; an invalid query shows the problem with a caret under it. Queries start once indexing is done.

- Bookmarks: Ctrl/Cmd+B (or the tree's context menu) bookmarks the selected value; a ★ marks it in the tree and the raw view. The sidebar's Bookmarks section lists them as name, path and line: click to show the value, double-click to rename, drag to reorder, ✕ or Del to delete, and "Copy all as JSONPath list". F2 / Shift+F2 go to the next / previous bookmark in the file; Ctrl/Cmd+Shift+B shows or hides the section. Bookmarks are kept per file (up to 10,000 per file, the last 200 files) in `bookmarks.json` next to the settings. When the file changed, they are found again by their path; ones that aren't there any more are marked "⚠ not found" and kept until you delete them.

- JSON Lines engine (`.ndjson`, `.jsonl`, `.ldjson`): every non-blank line is indexed as its own record in parallel (a 1 GB log file in about 0.3 s); an invalid line is listed with its line and column and the other lines still work; `\r\n` and blank lines are fine. JSONPath `$` means each record, and keys / values search reads every line on its own. Detection by extension, or by content when the first line holds one complete value and another value follows.

- JSON Lines in the app: `.ndjson`, `.jsonl` and `.ldjson` files open as records. The tree's root is "Records (N)" with `#line` labels (`#3 : {10}`); an invalid line shows ⚠, its text and the problem in red, and the sidebar lists all invalid lines ("80 invalid lines", line:column and what was expected): click one to show it. Paths read `#3 $.user.id` in the path bar, copy path and the results list. The raw view starts in Original; Pretty formats each record on its own. Other files that look like JSON Lines get a banner "This looks like JSON Lines… View as records?"; the answer is remembered per file. The **JSON Lines** chip in the path bar (also shown for invalid JSON files) switches the mode by hand. In the search field, `$` is each record, so `$.level` lists the level of every line.

- Table view (Ctrl/Cmd+4, the **Table** segment, or "Open as table" in the tree's context menu): an array of objects or the records of a JSON Lines file as rows and columns. Columns come from a sample of the rows (the first 10,000 and 1,000 more spread over the rest; "Scan all rows for columns" finds the rare ones) and start sized to their content. Only the rows and columns on screen are read, so scrolling stays smooth on 2 GB files and with 1,000 columns. Click a header to sort (ascending, descending, off; about 0.1–0.6 s for 2–4 million rows, cancellable); drag its edge to resize, drag it to move it, right-click to hide or show columns. The layout is remembered per file. Strings, numbers, `true` / `false` / `null` show in their colours; a missing key is an empty grey cell. Double-click or Enter on a `{…}` / `[…]` cell opens it as a table one level down; the breadcrumb or Backspace goes back. A cell click selects the value in the tree and raw view, and the tree's selection (F3, results, bookmarks) moves the table cursor. "Only rows with matches" keeps the rows that hold a search match. Ctrl/Cmd+C copies a cell's value, or the selected block (Shift+click or Shift+arrows) as tab-separated text that pastes into spreadsheets; cells that look like formulas get a leading `'`. In JSON Lines files the `#` column is the file line and invalid lines show as red ⚠ rows with the problem.

### Changed
- On the narrowest windows the search field hides its × button (Esc still clears) and shrinks the scope chip to its arrow, so the typed text keeps room.
- License: Braceray is now freeware (free to use, personal and commercial; no modification, reverse engineering or resale), no longer MIT. Versions up to 0.2.0 stay under MIT. See `LICENSE`.
- The index cache format is now version 2 (JSON Lines); existing cache entries are rebuilt once.
- The source code is no longer public. Downloads, the README and issues stay at [github.com/MartinHar/braceray](https://github.com/MartinHar/braceray).

## [0.2.0] - 2026-11-29

A new native look for macOS and Windows: a sidebar with the open and recent files, one toolbar
with the search field, a path bar, the system UI font and six accent colours. Same speed as
0.1.0. The builds are still not code-signed (see *Install* in the README).

### Added
- Settings → Appearance → Accent: Cyan (default), Blue, Violet, Green, Orange or Pink.

### Changed
- New look, part 1: the system UI font (SF Pro on macOS, Segoe UI on Windows, Inter elsewhere), JetBrains Mono for JSON, calmer colours with readable contrast for all text.
- View: Tree · Split · Raw (Ctrl/Cmd+1 / 2 / 3) replaces the separate Tree and Raw toggles.
- New look, part 2: a sidebar with the open and recent files replaces the tab strip (Ctrl/Cmd+0 hides it); one toolbar with the file name, Tree · Split · Raw and the search field (match case, whole word, count and ↑ ↓ inside the field; ↓ in an empty field shows recent searches); pane headers; the results panel as an inspector with columns; a path bar at the bottom with the breadcrumb, copy path, line / column, index info and memory. Sidebar width and results height are remembered.
- New look, part 3: tree rows without a type badge on every row (the type is in the tooltip and the path bar), small accent dots mark rows with matches, 24 px rows; matches in the raw view and results keep readable text; calmer error, indexing and "file changed" screens with one main button.
- macOS: the window content runs under a transparent title bar (traffic lights centred in the toolbar strip; drag the toolbar to move the window). Minimum window size 900 × 560.
- Settings is a page instead of a floating window: grouped by topic, changes apply at once, Esc goes back.
- Shortcuts: Ctrl/Cmd+0 shows or hides the sidebar; ↓ in the empty search box lists recent searches.
- Searches with more than 5,000,000 matches (Settings → Max stored results): tree rows past the last stored match now get their match marker too. It is found in the background for the rows on screen and appears a moment later.

## [0.1.0] - 2026-11-29

First release: a read-only viewer that opens 2 GB+ JSON files in under a second and searches
them at disk speed. Builds for Windows 10/11 x64 and macOS 11+ (universal); Linux x64 builds are
unofficial. The builds are not code-signed: see *Install* in the README for the one-time
SmartScreen / Gatekeeper step.

### Added

**Opening files**
- Open with the toolbar button or Ctrl/Cmd+O, drag & drop, the recent files list (last 15),
  the command line (`braceray file.json`), and on macOS "Open With → Braceray" / double-click
  (a file sent to a running Braceray opens in a new tab). Several files open in tabs.
- Files are memory-mapped, never read into memory as a whole. The first rows appear within
  ~150 ms of opening a 2 GB file; the full index builds on all cores in the background
  (2 GB: 1.1–1.7 s warm, 2.8–3.5 s cold on an Apple M3 Pro) with progress, time left and Cancel.
- Validation with exact positions: "Invalid JSON at line 1, column 17 (offset 20): expected
  ',' or '}', found '"'", copyable details, and "Open anyway" to browse the valid part. Clear
  messages for empty, binary, non-JSON and UTF-16/32 files (with convert commands). A UTF-8 BOM
  is skipped. Any nesting depth works (tested with 100,000 levels).
- Index cache, on by default: the second open of a big file is instant (2 GB: 4–16 ms).
  Stale or damaged entries are rebuilt; size limit and minimum file size in Settings,
  "Clear cache".
- "File changed on disk. Reload?" banner. A file truncated by another program while open no
  longer crashes the app.

**Tree view**
- A virtualized tree of the whole document that scrolls at 60 fps at any size (10 M rows:
  frames under 1.2 ms): `key : value` rows with type colours, child counts (`{12}`, `[3,401]`),
  size badges for values over 1 MB, Unicode text through the system fonts.
- Huge arrays and objects are grouped (`[0 … 999]`, `[1,000 … 1,999]`, …; group size in
  Settings); expanding a 2.45 M-element array is instant.
- Keyboard navigation (arrows, Home/End, PageUp/PageDown, Enter, `*` to expand below) and a
  context menu (expand / collapse, expand all below, copy, show in raw view).

**Raw view**
- Syntax-highlighted raw text next to the tree (resizable; either pane can be hidden with
  Ctrl/Cmd+1 / Ctrl/Cmd+2). **Pretty** mode formats minified files on the fly; **Original**
  mode shows the file's own lines with line numbers. The scrollbar maps to the whole file.
- Tree and raw view stay in sync both ways: selecting a tree row scrolls the raw view to it;
  clicking in the raw view selects that value in the tree.
- Text selection and copy of the exact source bytes.
- Go to (Ctrl/Cmd+L): a line, `line:col`, a byte offset (`@88120551`, `@1.5g`) or a simple path
  (`$.items[3].id`).

**Search**
- Plain-text search over the whole file with an exact match count (2 GB: ~20 ms once the file is
  in memory, first results immediately), match case and whole word, Unicode case-insensitive
  matching. It starts as you type and works while the file is still indexing.
- Enter / Shift+Enter, F3 / Shift+F3 (⌘G / ⌘⇧G on macOS) go to the next / previous match,
  wrapping around; the last 20 searches are kept in a history list.
- Results panel (Ctrl/Cmd+Shift+F): every match with its JSON path, the text around it and its
  line; scrolls through millions of results; click a result to jump to it. A long path shows in
  full when you hover it. "Copy all paths" (to a text file above 10,000 results).
- Matches are highlighted in the raw view and marked in the tree.

**Breadcrumbs and copy**
- Breadcrumb bar (`$ › orders › [48213] › customer › email`): click a segment to select it,
  hover it to jump to a sibling.
- Copy path as JSONPath, jq, JavaScript or JSON Pointer (Ctrl/Cmd+Shift+C; format in Settings).
- Copy a value as in the file, formatted or minified, its key, or a string's contents. Big values
  copy in the background; values over 50 MB offer to export to a file instead.

**App**
- Dark, light and system themes; settings window; keyboard shortcuts dialog (`?`); About dialog
  with the third-party licenses; status bar with file size, index source, position and memory.
- Frame-time overlay (Ctrl+Shift+D).
- If the app crashes, it saves a local log and offers to open a prefilled GitHub issue; nothing
  is sent automatically. No telemetry, no network access.
- Release builds: Windows x64 zip, macOS universal dmg (ad-hoc signed), Linux x64 tar.gz, with
  SHA256 checksums.

**For developers**
- `braceray-core` crate (no UI dependencies): memory-mapped `Document`, SIMD structural index
  with runtime CPU detection, index cache, navigation, search, path formatting and streaming
  copy. Criterion benchmarks, fuzz targets (`index_any_bytes`, `search_any`, `pretty_range`) and
  the `gen-fixtures` test-data generator (incl. `bench-big`, which measures every MVP target).

### Known limitations
- Regex and keys/values search, JSONPath queries, bookmarks, NDJSON, export and diff are
  planned for v1 / v2.
- Keyboard shortcuts are tested on Windows in automated tests only, not yet by hand on a real
  Windows machine.
- Up to 5,000,000 search results are stored; Next / Previous work past that, but the results
  list and tree markers stop at the cap.

[Unreleased]: https://github.com/MartinHar/braceray/compare/v2.0.0...HEAD
[2.0.0]: https://github.com/MartinHar/braceray/releases/tag/v2.0.0
[1.0.1]: https://github.com/MartinHar/braceray/releases/tag/v1.0.1
[0.2.0]: https://github.com/MartinHar/braceray/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/MartinHar/braceray/releases/tag/v0.1.0
