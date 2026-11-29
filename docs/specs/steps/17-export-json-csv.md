# Step 17 — Export: matching nodes → JSON, arrays → CSV · release v1.0.0

**Phase:** v1 · **Depends on:** 09, 13, 14, 16, 16b

## Goal
Get data **out**: save search or JSONPath results as a new JSON file, or turn an array of objects into a CSV that opens in Excel or Google Sheets. Streaming, at disk speed, with progress and cancel.

## Export results → JSON
- Entry points: results panel header "Export…", context menu on the selection "Export node…".
- Options dialog:
  - **What to export per match:** the matched value · the nearest enclosing object · the top-level record/element containing the match (default when the root is an array or NDJSON). Duplicates are removed (several matches in the same object → exported once).
  - **Format:** JSON array (`[ … ]`) · NDJSON (one per line) · keep the original formatting / pretty / minified.
  - Optionally include the path: wrap each item as `{"path": "...", "value": ...}`.
- Implementation: **copy raw byte ranges** from the mmap into a `BufWriter` (16 MiB) → no parsing needed for "original" format; streaming pretty/minify via `pretty.rs` otherwise. Write to `<target>.part` and rename on success. Cancel deletes the partial file.
- Must run in the background with progress in the status bar; the app stays usable.

## Export array of objects → CSV
- Available when the selected node (or JSONPath result set) is an array of objects, or the file is NDJSON. In the Table view, "Export as CSV…" uses the table's current column order, hidden columns and sort.
- **Column discovery** (reuse `table::discover_columns` from step 16b, so the CSV and the Table view agree): sample the first 10,000 elements (fast) and gather keys in first-seen order; checkbox "Scan all elements for columns" (exact, slower, with progress). The user can reorder and untick columns in the dialog.
- **Nested values:** option A (default) — nested objects/arrays as compact JSON text in the cell; option B — flatten one level of nested objects with dot keys (`customer.email`).
- Values: strings unescaped (JSON escapes decoded); numbers as written; `true`/`false`; `null` → empty cell (configurable `null` text).
- RFC 4180 quoting (`"` doubled, fields with `,` `"` `\n` `\r` quoted). Delimiter `,` / `;` / tab. Line ending CRLF (default for Excel) / LF. Optional UTF-8 BOM (default **on**, so Excel shows Unicode correctly).
- Missing keys → empty cells. Show a summary at the end: rows written, columns, elements skipped (not objects), time.
- Excel row limit note: if rows > 1,048,576, warn that Excel will truncate (the file is still written fully).

## Convert UTF-16 / UTF-32 → UTF-8 (added 2026-11-29, Martin; ADR 031)
- Entry point: the encoding error screen ("This file is UTF-16 LE …") gets a **"Convert to UTF-8…"** button next to Retry.
- Save dialog, default `<name>.utf8.json` next to the original. The original is never modified (Braceray stays read-only).
- Handles UTF-16 LE / BE (with or without BOM, as detected by `Document`) and UTF-32 LE / BE. Streaming: read the mmap in chunks (split on code-unit / surrogate-pair boundaries), transcode with `std` (`char::decode_utf16`), write through the same `BufWriter` + `.part` + rename path as the exporters. Unpaired surrogates / invalid code points → U+FFFD, counted and shown in the summary.
- Background job with progress and Cancel; checks free disk space first (output ≈ 0.5–1.5 × input). When done, the converted file opens in the same tab.

## Acceptance criteria
- [ ] Exporting 1,000,000 matched records from the 2 GB file runs at ≥ 500 MB/s of output in original format, and the output parses with serde as a valid array / NDJSON.
- [ ] Pretty/minified exports re-parse to the same values.
- [ ] CSV from `orders` (array of objects) opens in LibreOffice/Excel with correct Unicode, quotes and newlines; a CSV parser round-trip test (`csv` crate as oracle) passes.
- [ ] Cancel removes the partial file; disk-full errors are reported clearly.
- [ ] "Convert to UTF-8…" turns every UTF-16 / UTF-32 fixture (`tests/fixtures/encoding`) into UTF-8 that equals the oracle (`String::from_utf16` / manual UTF-32 decode) and opens it; a generated 1 GB UTF-16 file converts with flat memory, progress and Cancel (partial file removed).
- [ ] Version bumped to **1.0.0**, CHANGELOG updated, release via the tag workflow, PERF.md updated with v1 numbers (regex, JSONPath, export).

## Tests
Core oracle tests for both exporters and the UTF-8 converter (proptest: random strings incl. surrogate pairs and chunk boundaries) (small fixtures, proptest for CSV escaping), dedup logic, cancel behaviour, kittest for the dialogs.
