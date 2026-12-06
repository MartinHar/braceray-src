//! UI tests of step 17b: the export dialogs (results → JSON, value → JSON, array and
//! table → CSV) and "Convert to UTF-8…" on the encoding error screen. The save dialog is
//! mocked with `BracerayApp::save_files_to`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use braceray_app::tab::TabState;
use braceray_app::ui::body::CONVERT;
use braceray_app::ui::export_dialog::EXPORT;
use braceray_app::ui::search::FIELD;
use braceray_app::ui::tree::{EXPORT_CSV, EXPORT_VALUE};
use braceray_app::{AppConfig, BracerayApp};
use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

const PEOPLE: &str = r#"[
  {"name": "Ann", "tag": "x", "age": 31},
  {"name": "Bob", "age": 7},
  {"name": "Annie", "tag": "y; z", "age": 40}
]"#;

fn harness(app: BracerayApp) -> Harness<'static, BracerayApp> {
    Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut BracerayApp| {
                ui.ctx()
                    .set_missing_glyph_policy(egui::epaint::text::MissingGlyphPolicy::Tofu);
                app.show(ui)
            },
            app,
        )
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

fn ready(a: &BracerayApp) -> bool {
    a.tabs.first().is_some_and(|t| {
        matches!(t.state, TabState::Ready { .. })
            && t.tree
                .as_ref()
                .is_some_and(|v| !v.is_preview() && v.jobs_running() == 0)
    })
}

/// Opens `text` as `name` in a temp dir; exports go to `out`.
fn open(dir: &Path, name: &str, bytes: &[u8], out: &Path) -> Harness<'static, BracerayApp> {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    let mut app = BracerayApp::new(AppConfig {
        settings_path: Some(dir.join("settings.json")),
        cache_dir: None,
        hold_indexing: None,
    });
    app.save_files_to(out);
    let mut h = harness(app);
    h.state_mut().open_path(path);
    h
}

/// Clicks the dialog's "Export…" (the modal is drawn last) and waits for the file.
fn confirm(h: &mut Harness<'_, BracerayApp>, out: &Path) -> String {
    h.get_all_by_label(EXPORT).last().unwrap().click();
    step_until(h, "export", |a| {
        a.tabs[0].export.is_none() && !a.tabs[0].copy.is_busy()
    });
    std::fs::read_to_string(out).unwrap()
}

/// Clicks the last node labelled `label` (the dialog is drawn after the rest).
fn last(h: &mut Harness<'_, BracerayApp>, label: &str) {
    h.get_all_by_label(label).last().unwrap().click();
    h.run_steps(1);
}

fn context_item(h: &mut Harness<'_, BracerayApp>, row: &str, item: &str) {
    h.get_by_label(row).click_secondary();
    h.run_steps(2);
    h.get_by_label(item).click();
    h.run_steps(3);
}

#[test]
fn results_export_as_json_lines_with_paths() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.jsonl");
    let mut h = open(dir.path(), "p.json", PEOPLE.as_bytes(), &out);
    step_until(&mut h, "tree", ready);
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    h.run_steps(2);
    h.get_by_label(FIELD).type_text("Ann");
    step_until(&mut h, "search", |a| {
        let s = &a.tabs[0].search;
        s.query().text == "Ann" && s.is_done() && s.count() == 2
    });
    // Results header → dialog: 2 matches, defaults to the record holding each.
    h.get_by_label(braceray_app::ui::results_header::EXPORT)
        .click();
    h.run_steps(3);
    assert!(
        h.get_all_by_label("2 matches").count() >= 2,
        "toolbar, header and dialog"
    );
    last(&mut h, "JSON Lines (one per line)");
    last(&mut h, "Minified");
    last(&mut h, "Include each item's path");
    h.run_steps(2);
    let text = confirm(&mut h, &out);
    assert_eq!(
        text,
        "{\"path\":\"$[0]\",\"value\":{\"name\":\"Ann\",\"tag\":\"x\",\"age\":31}}\n\
         {\"path\":\"$[2]\",\"value\":{\"name\":\"Annie\",\"tag\":\"y; z\",\"age\":40}}\n"
    );
    let notice = h.state().tabs[0].copy.notice.clone().unwrap();
    assert!(
        notice.text.starts_with("Exported 2 items to out.jsonl"),
        "{}",
        notice.text
    );
}

#[test]
fn value_export_pretty() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("v.json");
    let mut h = open(dir.path(), "p.json", br#"{"a": {"b":[1,2]}}"#, &out);
    step_until(&mut h, "tree", ready);
    context_item(&mut h, "a : {1}", EXPORT_VALUE);
    last(&mut h, "Pretty");
    h.run_steps(2);
    let text = confirm(&mut h, &out);
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v, serde_json::json!({"b": [1, 2]}));
    assert!(text.contains("\n  \"b\""), "pretty: {text}");
}

#[test]
fn array_to_csv_with_chosen_columns_and_separator() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("p.csv");
    let mut h = open(dir.path(), "p.json", PEOPLE.as_bytes(), &out);
    step_until(&mut h, "tree", ready);
    context_item(&mut h, "root : [3]", EXPORT_CSV);
    step_until(&mut h, "columns", |a| {
        a.tabs[0]
            .export
            .as_ref()
            .is_some_and(|d| d.discovering().is_none() && d.columns.len() == 3)
    });
    // Untick "tag", move "age" first, semicolons, no BOM, LF.
    h.get_by_label("tag").click();
    h.run_steps(2);
    let up: Vec<_> = h.get_all_by_label("↑").collect();
    up.last().unwrap().click();
    h.run_steps(2);
    let up: Vec<_> = h.get_all_by_label("↑").collect();
    up[1].click();
    h.run_steps(2);
    h.get_by_label("Semicolon").click();
    h.get_by_label("LF").click();
    h.get_by_label("UTF-8 byte-order mark (Excel reads Unicode correctly)")
        .click();
    h.run_steps(2);
    let text = confirm(&mut h, &out);
    assert_eq!(text, "age;name\n31;Ann\n7;Bob\n40;Annie\n");
    let notice = h.state().tabs[0].copy.notice.clone().unwrap();
    assert!(
        notice
            .text
            .starts_with("Exported 3 rows × 2 columns to p.csv"),
        "{}",
        notice.text
    );
}

#[test]
fn table_csv_follows_the_table_sort() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("t.csv");
    let mut h = open(dir.path(), "p.json", PEOPLE.as_bytes(), &out);
    step_until(&mut h, "tree", ready);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num4);
    step_until(&mut h, "table", |a| {
        a.tabs[0]
            .table
            .as_ref()
            .is_some_and(|t| t.on && t.level().columns.is_some() && t.busy().is_none())
    });
    // Sort by age (descending after two clicks would need the header; set it directly).
    let repaint = braceray_core::job::no_repaint();
    let age = {
        let t = h.state().tabs[0].table.as_ref().unwrap();
        let cols = t.level().columns.as_ref().unwrap();
        (0..cols.len())
            .find(|&i| cols.get(i).unwrap().name == "age")
            .unwrap()
    };
    h.state_mut().tabs[0].table.as_mut().unwrap().set_sort(
        Some((age, braceray_core::table::SortOrder::Ascending)),
        &repaint,
    );
    step_until(&mut h, "sort", |a| {
        a.tabs[0]
            .table
            .as_ref()
            .is_some_and(|t| t.busy().is_none() && t.level().view.is_some())
    });
    h.get_by_label(braceray_app::ui::table::EXPORT_CSV).click();
    h.run_steps(3);
    h.get_by_label("3 rows in the table's order");
    let text = confirm(&mut h, &out);
    assert!(text.starts_with('\u{feff}'), "BOM by default");
    let lines: Vec<&str> = text.trim_start_matches('\u{feff}').split("\r\n").collect();
    assert_eq!(lines[0], "name,tag,age");
    assert_eq!(&lines[1..4], ["Bob,,7", "Ann,x,31", "Annie,y; z,40"]);
}

#[test]
fn utf16_file_converts_and_opens() {
    let dir = tempfile::tempdir().unwrap();
    let out: PathBuf = dir.path().join("u.utf8.json");
    let text = r#"{"city": "Երևան", "n": [1, 2]}"#;
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    let mut h = open(dir.path(), "u.json", &utf16, &out);
    step_until(&mut h, "error", |a| {
        a.tabs.first().is_some_and(|t| {
            matches!(
                t.state,
                TabState::Failed {
                    convertible: true,
                    ..
                }
            )
        })
    });
    h.get_by_label(CONVERT).click();
    step_until(&mut h, "converted file", ready);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), text);
    let tab = &h.state().tabs[0];
    assert_eq!(tab.path, out);
    assert_eq!(tab.name, "u.utf8.json");
    let notice = tab.copy.notice.clone().unwrap();
    assert!(
        notice
            .text
            .starts_with("Converted from UTF-16 LE to u.utf8.json"),
        "{}",
        notice.text
    );
    // The original is untouched.
    assert_eq!(std::fs::read(dir.path().join("u.json")).unwrap(), utf16);
}
