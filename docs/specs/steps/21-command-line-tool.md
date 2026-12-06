# Step 21 — Command-line tool (`braceray-cli`) · release v2.1.0

**Phase:** v2.1 · **Depends on:** 04, 05, 09, 13, 14, 16, 17, 18, 19, 20 · **Added:** 2026-11-29 (Martin; ADR 039; moved to the end on 2026-12-06, ADR 047)

## Goal
Use the Braceray engine from a terminal and from scripts, without opening a window: count and find matches, run JSONPath, get a value by path, and check a file, all at the same speed as the app. Output that pipes well into other tools, plus exit codes that scripts can rely on.

## Binary
- A new crate `crates/braceray-cli` with a binary **`braceray-cli`** (console subsystem on Windows). It depends only on `braceray-core`, not on egui.
- Why a separate binary: the app's `Braceray.exe` uses `windows_subsystem = "windows"`, so it has no console. Attaching to the parent console would need `unsafe` (`AttachConsole`) in the app crate. A second binary needs no `unsafe`.
- Shipped inside the Windows zip next to `Braceray.exe`, inside `Braceray.app/Contents/MacOS/` on macOS (the README shows the `ln -s` line to put it on `PATH`), and in the Linux tarball.
- Argument parsing with `std` only (a small hand-written parser), so no new dependency. If it grows unwieldy, ask Martin before adding `lexopt` or `clap` (both MIT / Apache-2.0).

## Commands
| Command | What it does |
|---|---|
| `braceray-cli count <file> <query> [-i] [-w] [-E] [--keys\|--values]` | Prints the exact match count (like the search bar) |
| `braceray-cli search <file> <query> [same flags] [--limit N] [--format text\|json]` | One line per match: `line:col  path  preview` (text) or one JSON object per line (`{"offset":…,"line":…,"col":…,"path":"$…","preview":"…"}`) |
| `braceray-cli query <file> '<jsonpath>' [--limit N] [--values] [--format …]` | JSONPath results (step 14): paths, or the raw values with `--values` (one per line, NDJSON) |
| `braceray-cli get <file> '<path>' [--pretty\|--minify]` | Writes the value at a JSONPath / jq-style / JSON Pointer path to stdout, streamed from the mmap (no size guard: stdout is a stream) |
| `braceray-cli check <file>` | Validates the file. Prints `OK (2,147,484,144 bytes, 19,603,166 nodes, 1.2 s)` or the error with line, column and offset, like the app |
| `braceray-cli info <file>` | Size, encoding, JSON or NDJSON, root type and child count, max depth, node count, whether the index cache has the file |
| `braceray-cli export …` | The step 17 exporters (`--json` / `--ndjson` / `--csv`) with the same options as the dialog |
| `braceray-cli diff <a> <b> [--arrays index\|key=<field>\|lcs] [--format json\|patch]` | The step 18 diff: summary, or the entries as JSON / a JSON Patch |
| `braceray-cli validate <file> --schema <schema.json>` | Step 19 validation (see that step) |
| `braceray-cli types <file> [--path …] --lang …` | Step 20 type generation (see that step) |

Global flags: `--no-cache` (don't read or write the index cache), `--threads N` (default: all cores), `--quiet`, `--progress` (progress on stderr when stderr is a terminal), `--help`, `--version`.

## Behaviour
- Uses the same index cache as the app, so `count` on a file the app has opened before is instant.
- **Exit codes:** `0` success (and `count` > 0 / `search` found something), `1` no matches, `2` invalid JSON (`check`, or any command when the file is invalid), `3` usage error, `4` I/O error. Documented in `--help` and the README.
- Ctrl+C cancels through the same `CancelToken` and exits with `130`. No partial `.part` files are left behind.
- Output goes through a 1 MiB `BufWriter` on locked stdout. A broken pipe (`| head`) exits quietly with `0`, without a panic message.
- Paths are printed as JSONPath by default. `--path-format jq|js|pointer` picks the format, as in the settings.

## Acceptance criteria
- [ ] `count` on `orders_2g.json` (index cached) gives the manifest's counts and finishes within 10 % of the in-app search time plus process start (< 100 ms overhead).
- [ ] `search … --format json | head -5` prints 5 valid JSON lines and exits 0 without an error message.
- [ ] `query`, `get` and `export` output equals the core API's output on the golden fixtures (byte for byte).
- [ ] `check` on every invalid fixture prints the same line / column / offset as the app and exits 2. Empty, binary and UTF-16 files give clear messages, never a panic.
- [ ] Ctrl+C during `search` on the 2 GB file stops within 100 ms, with exit code 130.
- [ ] The binary is in the Windows zip, the macOS `.app` and the Linux tarball. `braceray-cli --version` works from a fresh unzip on Windows (console output visible).
- [ ] `braceray-cli validate` (step 19) prints the same violations as the app (text and `--format json`) with exit codes 0 / 5 / 2; `types` (step 20) prints the same text as the dialog's Copy; `diff` (step 18) gives the same entries and JSON Patch as the app's export.
- [ ] `cargo deny check` passes (no new dependencies expected).

## Tests
- Integration tests that run the built binary (`assert_cmd`-style with `std::process::Command`, no new crate) on the golden fixtures: every command, exit codes, `--format json` parsed back with serde_json, broken pipe.
- Argument-parser unit tests (unknown flags, missing arguments → exit 3 with usage).
- Release workflow check: the packaging step lists the CLI binary in each artifact.
