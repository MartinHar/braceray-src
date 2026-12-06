# Step 20 — Type generation

**Phase:** v2.1 · **Depends on:** 04, 07, 11, 16b, 19 · **Added:** 2026-11-29 (Martin; ADR 039; renumbered from 21 on 2026-12-06, ADR 047)

## Goal
Turn the shape of a node (usually an array of objects, or NDJSON records) into ready-to-paste types: **TypeScript**, **Rust (serde)**, **Python** (dataclasses or `TypedDict`), **Go** structs, and a **JSON Schema** (draft 2020-12). The shape is inferred from a sample in well under a second, and from the whole node with a full scan (background, progress, Cancel).

## Inference (core: `braceray-core::shape`)
- Walks the selected node with an **explicit stack** (no recursion; depth 100,000+ must not crash) and merges what it sees into a shape tree:
  - **Object:** keys in first-seen order, and for each key its merged shape plus how often it appeared → optional when it's missing in some elements.
  - **Array:** the merged shape of its elements.
  - **Scalars:** `string`, `integer` (no `.` / `e` in the number text), `number`, `boolean`, `null`. `null` + another type → nullable.
  - Different kinds under one key → a union (`string | number`).
  - String formats detected when *all* samples match: RFC 3339 date-time, date, UUID, email, URI. They're only hints (TS comment, Rust `String` with a doc comment, JSON Schema `format`).
- **Sample mode** (default): the first 10,000 elements plus 1,000 spread evenly over the rest (element checkpoints), the same sampling as the Table view's column discovery (step 16b). **Full mode:** every element, in parallel chunks merged at the end. Shape merge is associative, so chunks can be merged in any order.
- Limits: at most 2,000 distinct keys per object (more → treated as a map: `Record<string, T>` / `HashMap<String, T>` / `dict[str, T]` / `map[string]T`), and nesting in the *output* is capped at depth 64 (deeper → `unknown` / `serde_json::Value` / `Any` / `interface{}` with a comment).
- Large values are never decoded: strings are classified from their bytes (format checks look at ≤ 256 bytes).

## Output
- Names: the root type is named from the key path (`orders` → `Order` for an array element, singularised with a few simple rules) or "Root". Nested types get `Parent` + `Key` names, and identical shapes are de-duplicated into one named type.
- Keys that aren't valid identifiers are renamed in the language's style (`camelCase` for TS / Go fields, `snake_case` for Rust / Python), with the original key kept: `#[serde(rename = "first-name")]`, `json:"first-name"`, quoted keys in TS; for Python, `TypedDict` switches to the functional syntax (`TypedDict("Order", {"first-name": str})`) and dataclasses get a comment with the original key.
- Rust output derives `Debug, Clone, Serialize, Deserialize`, with `Option<T>` for optional / nullable fields and `#[serde(skip_serializing_if = "Option::is_none")]`. Integers that overflow `i64` → `u64` or `f64`, by the observed range.
- JSON Schema output: `type`, `properties`, `required` (keys present in every sampled element), `items`, `format` hints, `enum` when a string key has ≤ 10 distinct values in a sample of ≥ 1,000 (off by default).

## UI and CLI
- Tree / Table context menu: **Generate types…** → a dialog with the language picker, Sample / Full toggle (Full shows progress), options (optional vs nullable style, enums, root name), and a read-only preview with syntax colours. **Copy** and **Save as…** buttons (`.ts`, `.rs`, `.py`, `.go`, `.schema.json`).
- The note "Inferred from 11,000 of 2,450,341 elements" is shown in the dialog and as a comment at the top of the output.
- CLI: `braceray-cli types <file> [--path '$.orders'] --lang ts|rust|python|go|schema [--full]` (added with the command-line tool, step 21).

## Acceptance criteria
- [ ] Sample-mode types for `orders_2g.json` appear in **< 300 ms** warm, and full mode finishes in **< 10 s** with progress and Cancel.
- [ ] Generated code **compiles and round-trips** for the golden fixtures: `tsc --noEmit` against the data, `serde_json::from_str::<Root>` on every element (Rust output built in a test crate), `mypy` / `go vet` in a CI job that has those tools (skipped locally if missing, with a note).
- [ ] The generated JSON Schema validates its own source data with step 19's validator (0 violations in full mode).
- [ ] Optional / nullable / union detection matches a serde-based oracle on proptest-generated arrays of objects.
- [ ] `deep_100k.json` and `wide_1m.json` don't crash and give the capped output with the documented comments.

## Tests
- Core: shape-merge unit tests (associativity proptest: merging chunks in any order = one pass), naming and identifier escaping per language (insta snapshots of the generated text).
- Round-trip tests as above. Bench: `shape_100m/sample` and `shape_100m/full`.
- kittest: the dialog, language switch, Copy.
