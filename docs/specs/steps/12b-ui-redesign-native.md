# Step 12b — UI redesign: the "Native" look

**Phase:** v1 (before step 13) · **Depends on:** 06–12 · **Decided:** 2026-11-29, Martin (ADR 032)

## Goal
Replace today's stock-egui look (three stacked toolbars, grey pill buttons, a type badge on every row, cyan everywhere, egui's default Ubuntu font) with a modern, calm, native-feeling UI: clear hierarchy, nothing overlapping at any window size, one accent colour used only where it means something. Behaviour, shortcuts and performance stay as they are.

**Reference design:** `docs/design/ui-directions.html` → section *Chosen: Native* (macOS and Windows, light and dark). Open it in a browser; the accent picker on top shows all six accents. Versions 1–5 below it are kept for comparison only.

## Layout
```
┌─ sidebar (220) ─┬─ toolbar (52): title + subtitle · Tree|Split|Raw · search field ──────┐
│ Open            ├──────────────────────────────┬───────────────────────────────────────┤
│  ▣ orders_2g    │ Tree (pane header)            │ Source (header: Pretty | Original)    │
│    logs_1g      │                               │                                       │
│ Recent          │                               │                                       │
│  ◷ deep_100k    ├──────────────────────────────┴───────────────────────────────────────┤
│ Bookmarks (v1)  │ Results (inspector, resizable): # · path · context · line               │
│                 ├────────────────────────────────────────────────────────────────────────┤
│ ⚙ Settings      │ path bar: {} $ › [199] › notes                    Ln 7,785, Col 14 · mem │
└─────────────────┴────────────────────────────────────────────────────────────────────────┘
```
- **Sidebar** (replaces the tab strip): *Open* files (click = switch, × on hover = close, middle-click = close), *Recent* (click = open; missing files greyed out with Remove on hover), *Bookmarks* (placeholder "Coming in v1" until step 15), *Settings* at the bottom. Collapsible (View menu / Ctrl/Cmd+0); width resizable 180–360 and remembered. Drag & drop onto the whole window still opens files.
- **Toolbar:** file name (13 px semibold) with a subtitle (`2.15 GB · indexed from cache`, or indexing progress `Indexing… 37 %` with Cancel); a segmented control **Tree · Split · Raw** (replaces the Tree / Raw toggles; Ctrl/Cmd+1/2/3); the search field on the right: magnifier, query, `Aa` / `ab` / `.*` (disabled until step 13) inside the field, count `33 / 490,665`, ↑ ↓, history on ↓ in an empty field.
- **Pane headers** (30 px): "Tree"; "Source" with **Pretty | Original** and Go to (Ctrl/Cmd+L).
- **Results inspector** at the bottom (Ctrl/Cmd+Shift+F, resizable, remembered): header "Results · 490,665 · Copy paths"; columns `#`, path, context, line; zebra rows; current row in accent.
- **Path bar** at the very bottom (replaces breadcrumbs bar + status bar): file icon, clickable breadcrumb (sibling list on hover as today), copy-path button; right side: Ln/Col, index info (tooltip with timings), memory.
- **Error / empty states** (invalid JSON banner, UTF-16 screen, "Drop a JSON file here") restyled to the same system: centred, one primary button, secondary actions as text buttons.

## Platforms
- **macOS:** full-size content view (`with_fullsize_content_view(true)`, transparent title bar, title hidden); the traffic lights sit in the sidebar's top 52 px, which is a window drag area. The selected sidebar item is filled with the accent (Finder style).
- **Windows 10/11:** keep the **system title bar** (caption buttons, Snap Layouts, double-click to maximize, dark title bar via the theme). Toolbar below it. The selected sidebar item gets a light fill plus a 3 px accent bar on the left (File Explorer / Settings style). No custom-drawn caption buttons.
- **Linux (unofficial):** like Windows (system decorations).

## Visual system (tokens in `theme.rs`)
- **Colours:** the light / dark token sets of the reference page (`bg`, `panel`, `panel2`, `line`, `line2`, `text`, `muted`, `faint`, `hover`, `field`, syntax `k s n b p`), per platform where the page differs (Windows greys). Text contrast ≥ 4.5:1 for every text token on its background, including `faint` (11–12 px labels).
- **Accent setting:** Cyan (default), Blue, Violet, Green, Orange, Pink — exact light / dark / on-accent values in the reference page's `ACCENTS` table. Derived tokens: `accent_soft` (10 / 12 %), `hl` (16 / 22 %), `sel` (10 / 12 %), `sel_line`. Green moves strings to teal, Orange moves numbers to teal. The accent is used only for: focus ring, selection, current match, the selected sidebar item, active segmented item, links. Settings → Appearance → Accent (swatches), applied live.
- **Type:** UI font = the system UI font loaded **at runtime** from the OS (macOS SF Pro, Windows Segoe UI Variable / Segoe UI; never bundled — their licenses don't allow redistribution), falling back to bundled **Inter** (OFL-1.1) when it can't be loaded. Code font = bundled **JetBrains Mono** (OFL-1.1). Sizes: 13 px UI, 11–11.5 px secondary, 12.5 px code. Add both fonts to THIRD_PARTY_LICENSES.md.
- **Shape:** radius 7–8 px for controls, 12 px for floating panels; 1 px lines, no heavy borders; shadows only on popups and the focused search field (focus ring 3 px `accent_soft`).
- **Icons:** one stroke icon set (1.5 px, 16 px grid) drawn with the painter or a small embedded SVG set (licence MIT/ISC, e.g. Lucide ISC), no emoji, no missing glyphs.
- **Tree rows:** no type badge on every row (type in the tooltip and in the path bar); container counts in `faint`; match marker = a small accent dot at the row's right edge (current: solid with a ring); selection = `sel` fill + 2 px accent bar.
- **Density:** row height 24 px (tree, raw), 26 px (results).

## Out of scope here (possible follow-up, needs Martin's OK — see PROGRESS blockers)
- Layout settings + presets (results position bottom / right / sidebar, single pane, sidebar on / off, compact / comfortable) with a "Layout" preset menu (Editor, Quiet, Native, Focus, Classic).
- "System" accent that follows the OS accent colour (macOS needs an `unsafe` objc call → Martin's OK; Windows a registry read).

## Acceptance criteria
- [ ] The app matches the reference design's *Chosen: Native* section in light and dark on macOS and Windows (side-by-side screenshots in the PR / PROGRESS).
- [ ] No widget overlaps another at any window size down to the minimum (900 × 560): kittest walks the accesskit tree at 900 × 560, 1280 × 800 and 1920 × 1080 and asserts that the rects of sibling interactive widgets don't intersect and every label is fully inside its parent.
- [ ] All six accents × light / dark: text on the accent and every text token on its background ≥ 4.5:1 (unit test computes WCAG contrast from the token table).
- [ ] Accent and pane mode (Tree / Split / Raw), sidebar width and visibility, results height are saved in the settings and restored.
- [ ] Every existing feature is reachable as before: open (button, dialog, drag & drop, recent, Open With), close, switch file, search + toggles + history, results, breadcrumbs + siblings, copy path / value, Go to, settings, About, shortcuts dialog; all existing kittests pass (labels updated where the UI text changed).
- [ ] Performance unchanged: tree / raw / results frame p99 < 16 ms on `orders_2g.json` in the release build (debug overlay); no new work on the UI thread proportional to file size.
- [ ] No missing glyphs in either theme on macOS and Windows (missing-glyph policy panics in tests, as today).
- [ ] README screenshot, shortcuts table (Ctrl/Cmd+1/2/3, Ctrl/Cmd+0) and THIRD_PARTY_LICENSES.md (fonts, icon set) updated.

## Tests
`egui_kittest`: overlap walker at three sizes and both themes; sidebar (switch, close, recent, remove missing); toolbar segmented control and shortcuts; search field toggles inside the field; results inspector resize persists; path bar breadcrumb; accent setting applies and persists. Unit: contrast table. Manual: macOS and Windows (UTM) screenshots vs the reference page.
