# Step 20 — JSON Schema validation

**Phase:** v2.1 · **Depends on:** 04, 09, 10, 14, 16, 19 · **Added:** 2026-11-29 (Martin; ADR 039)

## Goal
Check a huge file against a JSON Schema (draft 2020-12, also 07 and 2019-09) and list every violation with its path, line and the rule it breaks, click to jump. Works on a 2 GB file without a DOM: memory stays flat, and it runs in the background with progress and Cancel.

## How it works without a full DOM
- **Split the schema at the big containers.** In the usual case the root is an array (or NDJSON records, or an object with one big array such as `$.orders`) whose elements are small. The validator walks the schema and the structural index together, and splits where the data is big:
  - At a big array whose schema has `items` (or `prefixItems`): each element is parsed on its own (`sonic-rs` → `serde_json::Value`, which the rules allow for small subtrees) and validated against the `items` subschema, **in parallel** on the rayon pool, in chunks of elements taken from the element checkpoints.
  - At a big object (`properties`, `additionalProperties`, `patternProperties`): each child value is handled the same way, recursively, with an explicit stack (no recursion over depth).
  - Keywords about the container itself are checked from the index without parsing it: `type`, `minItems` / `maxItems`, `minProperties` / `maxProperties`, `required`, `propertyNames`, `dependentRequired`.
- **Limits:** a subtree is parsed whole only if it's ≤ 64 MiB (setting). A bigger subtree that the schema doesn't split (for example `uniqueItems` or `contains` on a 2 GB array, or `$ref` recursion over a huge value) is reported as **"not checked: too large for <keyword> (N MB)"**, never silently skipped, and never loaded.
- Exact semantics per element come from a schema library, so the results match the reference implementation:
  - Candidate: the `jsonschema` crate (MIT) with default features off (no network `$ref` loading). **Needs Martin's OK** as a new core dependency, plus a `cargo deny` check of its dependency tree. If it's refused or not license-clean, fall back to a built-in validator for a documented keyword subset.
  - `$ref` to local files is resolved next to the schema file. Remote `$ref` (http) is not fetched (no network, by design). It's reported as unresolved.

## UI
- Entry points: Tools menu → **Validate against schema…** (pick a `.json` schema file; recent schemas remembered per file), and the CLI `braceray-cli validate <file> --schema <schema.json>` (step 19), exit code 0 / 5 (violations) / 2 (invalid JSON).
- **Results** reuse the search results panel: one row per violation, with path, the rule (`required: "email"`, `type: expected integer, got string`, `pattern ^[A-Z]{3}-\d{5}$`), line and preview. Click to jump; F3 / Shift+F3 move through them. The header shows **"12,345 violations in 2,450,341 records · 3 not checked"**, with a filter by rule.
- The result list is capped like search (5 M stored, exact count beyond). The Table view (step 16b) can show "only rows with violations".
- Status bar while running: progress, elements per second, Cancel.

## Acceptance criteria
- [ ] Validating `orders_2g.json` against `fixtures/schemas/orders.schema.json` (generated with known violations, counts in the manifest) finds exactly the expected violations, in **< 20 s** warm on the M3 Pro, with app memory < 300 MB + index.
- [ ] On small fixtures, every violation equals the reference library's result on the fully parsed document (proptest over random documents and a set of schemas).
- [ ] Container keywords (`minItems`, `required`, …) on a 2 GB container are checked from the index without parsing it.
- [ ] A keyword that can't be split on a huge container is reported as "not checked: too large", and the rest of the file is still validated.
- [ ] Cancel stops within 100 ms. Invalid schema files give a clear error with the schema's line and column.
- [ ] `braceray-cli validate` prints the same violations (text and `--format json`) with the documented exit codes.
- [ ] `cargo deny check` passes with the new dependency, and `THIRD_PARTY_LICENSES.md` is updated.

## Tests
- Oracle: the reference library on the whole small document vs the split validator (proptest). JSON Schema test-suite cases for the supported drafts (vendored, MIT), run through the split path.
- `gen-fixtures`: a schema plus an `orders` variant with seeded violations (missing keys, wrong types, pattern failures) and a manifest of the expected counts.
- Bench: `schema_100m/validate_orders` (criterion, `--quick`).
- kittest: pick a schema, results panel rows, click to jump, Cancel.
