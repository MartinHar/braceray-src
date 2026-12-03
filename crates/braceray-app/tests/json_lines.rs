//! UI tests of JSON Lines (step 16b): the mode from the extension, the detection banner
//! (both answers, remembered per file), the status bar switch, the records root with
//! `#line` labels and invalid lines, the *Invalid lines* list, and `#line` paths.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use braceray_app::tab::{BannerKind, TabState};
use braceray_app::ui::record_errors;
use braceray_app::ui::status::MODE_CHIP;
use braceray_app::{AppConfig, BracerayApp};
use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

/// Three valid records, an invalid one (line 2), a blank line, CRLF on the last line.
const LOGS: &str =
    "{\"level\":\"info\",\"n\":1}\n{\"level\":\"warn\"\n\n[1,2]\n{\"level\":\"error\"}\r\n";

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        Env {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn config(&self) -> AppConfig {
        AppConfig {
            settings_path: Some(self.dir.path().join("settings.json")),
            cache_dir: None,
            hold_indexing: None,
        }
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    /// A fresh app (settings read from disk), with `path` open and indexed.
    fn open(&self, path: PathBuf) -> Harness<'static, BracerayApp> {
        let mut h = harness(BracerayApp::new(self.config()));
        h.state_mut().record_copies();
        h.state_mut().open_path(path);
        wait_ready(&mut h);
        h
    }
}

fn harness(app: BracerayApp) -> Harness<'static, BracerayApp> {
    Harness::builder()
        .with_size(egui::vec2(1200.0, 700.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut BracerayApp| app.show(ui), app)
}

fn step_until(h: &mut Harness<'_, BracerayApp>, what: &str, done: impl Fn(&BracerayApp) -> bool) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "timed out waiting for {what}"
        );
        h.step();
        std::thread::sleep(Duration::from_millis(2));
    }
    h.run_steps(2);
}

fn wait_ready(h: &mut Harness<'_, BracerayApp>) {
    step_until(h, "tree", |a| {
        a.tabs.first().is_some_and(|t| {
            matches!(t.state, TabState::Ready { .. })
                && t.tree
                    .as_ref()
                    .is_some_and(|v| !v.is_preview() && v.jobs_running() == 0)
                && !t.panes.is_locating()
        })
    });
}

/// The tree's row labels (as drawn and read by screen readers), first 20 rows.
fn rows(h: &Harness<'_, BracerayApp>) -> Vec<String> {
    use braceray_app::ui::tree_row::{Palette, record_label, row_text_with};
    let tree = h.state().tabs[0].tree.as_ref().unwrap();
    let nav = tree.nav();
    let palette = Palette::new(&braceray_app::theme::Tokens::new(
        true,
        braceray_app::theme::Platform::Mac,
        braceray_app::theme::Accent::Cyan,
    ));
    (0..20)
        .map_while(|i| tree.row(i))
        .map(|row| {
            let record = record_label(&nav, &row);
            let font = egui::FontId::monospace(12.0);
            row_text_with(nav.bytes(), &row, &palette, font, None, record.as_ref()).1
        })
        .collect()
}

fn banner_kind(h: &Harness<'_, BracerayApp>) -> Option<BannerKind> {
    h.state().tabs[0].banner.as_ref().map(|b| b.kind)
}

/// The selection's path as the breadcrumb's copy shows it (Ctrl/Cmd+Shift+C).
fn copy_path(h: &mut Harness<'_, BracerayApp>) -> String {
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::C);
    h.run_steps(2);
    let copies = h.state_mut().take_copies();
    copies.last().cloned().expect("a copy")
}

#[test]
fn ndjson_file_shows_records_with_line_labels_and_invalid_lines() {
    let env = Env::new();
    let mut h = env.open(env.file("app.ndjson", LOGS));
    assert!(h.state().tabs[0].json_lines);
    assert_eq!(
        banner_kind(&h),
        None,
        "JSON Lines files have no invalid-JSON banner"
    );
    let labels = rows(&h);
    assert_eq!(labels[0], "Records (4)");
    assert_eq!(labels[1], "#1 : {2}");
    assert!(
        labels[2].starts_with("#2 : ⚠ {\"level\":\"warn\"  Line 2, column 16: expected"),
        "{}",
        labels[2]
    );
    assert!(labels[2].ends_with("found end of line"), "{}", labels[2]);
    assert_eq!(labels[3], "#4 : [2]");
    assert_eq!(labels[4], "#5 : {1}");
    h.get_by_label(MODE_CHIP);

    // The Invalid lines list: one row; a click shows that record.
    h.get_by_label(&record_errors::title(1));
    h.get_by_label(&record_errors::row_label(2)).click();
    h.run_steps(2);
    wait_ready(&mut h);
    assert_eq!(copy_path(&mut h), "#2");

    // `#line $.a` paths: expand record #5 and select its member.
    h.get_by_label("#5 : {1}").click();
    h.run_steps(2);
    h.key_press(Key::ArrowRight);
    h.run_steps(2);
    wait_ready(&mut h);
    h.get_by_label("level : \"error\"").click();
    h.run_steps(2);
    assert_eq!(copy_path(&mut h), "#5 $.level");
    let crumbs = &h.state().tabs[0];
    let tree = crumbs.tree.as_ref().unwrap();
    let chain: Vec<String> = tree
        .crumb_rows()
        .iter()
        .filter_map(|&r| tree.value_row(r))
        .map(|v| tree.crumb_label(&v))
        .collect();
    assert_eq!(chain, ["Records", "#5", "level"]);
}

#[test]
fn looks_like_json_lines_banner_view_as_records_is_remembered() {
    let env = Env::new();
    let path = env.file("export.log", LOGS);
    let mut h = env.open(path.clone());
    assert!(!h.state().tabs[0].json_lines);
    assert_eq!(banner_kind(&h), Some(BannerKind::LooksLikeJsonLines));
    h.get_by_label_contains("This looks like JSON Lines");
    h.get_by_label("View as records").click();
    h.run_steps(2);
    wait_ready(&mut h);
    assert!(h.state().tabs[0].json_lines);
    assert_eq!(banner_kind(&h), None);
    assert_eq!(rows(&h)[0], "Records (4)");
    h.state().settings_store().flush();

    // Remembered: the next start opens it as records right away, without the banner.
    drop(h);
    let h = env.open(path);
    assert!(h.state().tabs[0].json_lines);
    assert_eq!(banner_kind(&h), None);
}

#[test]
fn no_treat_as_json_keeps_json_and_is_remembered() {
    let env = Env::new();
    let path = env.file("export.json", LOGS);
    let mut h = env.open(path.clone());
    assert_eq!(banner_kind(&h), Some(BannerKind::LooksLikeJsonLines));
    h.get_by_label("No, treat as JSON").click();
    h.run_steps(2);
    assert!(!h.state().tabs[0].json_lines);
    // The usual invalid-JSON banner takes its place.
    assert_eq!(banner_kind(&h), Some(BannerKind::InvalidJson));
    h.get_by_label("Open anyway");
    h.state().settings_store().flush();

    drop(h);
    let h = env.open(path);
    assert!(!h.state().tabs[0].json_lines);
    assert_eq!(banner_kind(&h), Some(BannerKind::InvalidJson));
}

#[test]
fn pretty_json_is_not_offered_as_json_lines() {
    let env = Env::new();
    let h = env.open(env.file("pretty.json", "{\n  \"a\": [1,\n 2],\n  \"b\": {}\n}\n"));
    assert!(!h.state().tabs[0].json_lines);
    assert_eq!(banner_kind(&h), None);
    assert_eq!(rows(&h)[0], "root : {2}");
}

#[test]
fn status_chip_switches_the_mode_and_remembers_it() {
    let env = Env::new();
    let path = env.file("app.jsonl", LOGS);
    let mut h = env.open(path.clone());
    assert!(h.state().tabs[0].json_lines);
    h.get_by_label(MODE_CHIP).click();
    h.run_steps(2);
    wait_ready(&mut h);
    assert!(!h.state().tabs[0].json_lines);
    assert_eq!(banner_kind(&h), Some(BannerKind::InvalidJson));
    h.state().settings_store().flush();
    drop(h);

    // Even with the JSON Lines extension, the remembered choice wins; the chip goes back.
    let mut h = env.open(path);
    assert!(!h.state().tabs[0].json_lines);
    h.get_by_label(MODE_CHIP).click();
    h.run_steps(2);
    wait_ready(&mut h);
    assert!(h.state().tabs[0].json_lines);
    assert_eq!(rows(&h)[0], "Records (4)");
}

#[test]
fn jsonpath_dollar_is_each_record() {
    use braceray_app::ui::search::FIELD;
    let env = Env::new();
    let mut h = env.open(env.file("app.ndjson", LOGS));
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    h.run_steps(2);
    // A lone `$` shows the examples with the JSON Lines note.
    h.get_by_label(FIELD).type_text("$");
    h.run_steps(3);
    h.get_by_label_contains("JSON Lines: $ is each record");
    h.get_by_label(FIELD).type_text(".level");
    step_until(&mut h, "query", |a| {
        let s = &a.tabs[0].search;
        a.search.settled == a.search.query() && s.query().text == "$.level" && s.is_done()
    });
    // info and error; the invalid line 2 is skipped.
    assert_eq!(h.state().tabs[0].search.count(), 2);
}
