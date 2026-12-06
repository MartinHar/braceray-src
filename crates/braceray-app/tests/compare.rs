//! UI tests of step 18: comparing two files. The setup page (files, swap, array choice),
//! Compare, the headline and counts, filter chips, F7 / Shift+F7, the detail panel,
//! Show in A, identical files, closing from the sidebar, "Compare with…" from an open
//! file, and the export writer.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use braceray_app::compare::{ArrayChoice, Filter, export_to};
use braceray_app::tab::TabState;
use braceray_app::ui::compare::{COMPARE, NEXT, SHOW_IN_A, SWAP, filter_label};
use braceray_app::ui::sidebar::{COMPARE_FILES, COMPARE_WITH, compare_close_label};
use braceray_app::{AppConfig, BracerayApp};
use braceray_core::diff::{DiffKind, ExportFormat};
use braceray_core::{CancelToken, Progress};
use eframe::egui::accesskit::Role;
use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

const BEFORE: &str = r#"{
  "users": [
    {"id": 1, "name": "Ann", "tags": ["a"]},
    {"id": 2, "name": "Bob", "tags": ["b"]},
    {"id": 3, "name": "Cy", "tags": []}
  ],
  "version": 1
}
"#;

/// Bob renamed, Cy removed, Dee added, version changed, a key order change.
const AFTER: &str = r#"{"version": 2, "users": [
  {"name": "Ann", "id": 1, "tags": ["a"]},
  {"id": 2, "name": "Robert", "tags": ["b"]},
  {"id": 4, "name": "Dee", "tags": []}
]}"#;

fn config(dir: &Path) -> AppConfig {
    AppConfig {
        settings_path: Some(dir.join("settings.json")),
        cache_dir: None,
        hold_indexing: None,
    }
}

fn harness(app: BracerayApp) -> Harness<'static, BracerayApp> {
    Harness::builder()
        .with_size(egui::vec2(1300.0, 820.0))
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

fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    p
}

/// A harness showing the comparison of `a` and `b`, both files indexed.
fn compare(dir: &Path, a: &Path, b: &Path) -> Harness<'static, BracerayApp> {
    let mut h = harness(BracerayApp::new(config(dir)));
    h.run_steps(1);
    h.state_mut()
        .new_compare(Some(a.to_path_buf()), Some(b.to_path_buf()));
    step_until(&mut h, "both files indexed", |app| {
        app.active_compare().is_some_and(|v| v.blocker().is_none())
    });
    h
}

fn run(h: &mut Harness<'_, BracerayApp>) {
    h.get_by_label(COMPARE).click();
    step_until(h, "the diff", |app| {
        app.active_compare()
            .is_some_and(|v| v.outcome.is_some() && v.progress().is_none())
    });
}

#[test]
fn setup_shows_both_files_and_swaps_them() {
    let dir = tempfile::tempdir().unwrap();
    let a = write(dir.path(), "before.json", BEFORE);
    let b = write(dir.path(), "after.json", AFTER);
    let mut h = compare(dir.path(), &a, &b);
    h.get_by_label("File A (before)");
    assert_eq!(
        h.state().active_compare().unwrap().title(),
        "before.json vs after.json"
    );
    h.get_by_label(SWAP).click();
    h.run_steps(2);
    assert_eq!(
        h.state().active_compare().unwrap().title(),
        "after.json vs before.json"
    );
    // The sidebar lists the comparison as the selected item.
    h.get_by_role_and_label(Role::Tab, "after.json vs before.json");
}

#[test]
fn compare_counts_filters_and_steps() {
    let dir = tempfile::tempdir().unwrap();
    let a = write(dir.path(), "before.json", BEFORE);
    let b = write(dir.path(), "after.json", AFTER);
    let mut h = compare(dir.path(), &a, &b);
    // Users by key `id`: Cy removed, Dee added, Bob's name changed; version changed.
    {
        let view = &mut h.state_mut().compares[0];
        view.setup.arrays = ArrayChoice::Key;
        view.setup.key_field = "id".to_owned();
    }
    run(&mut h);
    let counts = h
        .state()
        .active_compare()
        .unwrap()
        .outcome
        .as_ref()
        .unwrap()
        .diff
        .counts;
    assert_eq!(counts.get(DiffKind::Changed), 2, "{counts:?}");
    assert_eq!(counts.get(DiffKind::Added), 1);
    assert_eq!(counts.get(DiffKind::Removed), 1);
    assert_eq!(counts.total(), 4);
    assert!(h.query_all_by_label("4 differences").count() >= 1);
    h.get_by_label("Changed $.users[1].name");

    // The first difference is selected; F7 / Next go forward, Shift+F7 back.
    assert_eq!(h.state().active_compare().unwrap().selected, Some(0));
    h.key_press(Key::F7);
    h.run_steps(1);
    assert_eq!(h.state().active_compare().unwrap().selected, Some(1));
    h.get_by_label(NEXT).click();
    h.run_steps(1);
    assert_eq!(h.state().active_compare().unwrap().selected, Some(2));
    h.key_press_modifiers(Modifiers::SHIFT, Key::F7);
    h.run_steps(1);
    assert_eq!(h.state().active_compare().unwrap().selected, Some(1));

    // The Added chip shows only the added user.
    h.get_by_label(&filter_label(Filter::Kind(DiffKind::Added)))
        .click();
    h.run_steps(2);
    let view = h.state().active_compare().unwrap();
    assert_eq!(view.filter, Filter::Kind(DiffKind::Added));
    assert_eq!(view.row_count(), 1);
    assert!(h.query_by_label("Changed $.users[1].name").is_none());
    h.get_by_label(&filter_label(Filter::All)).click();
    h.run_steps(2);
    assert_eq!(h.state().active_compare().unwrap().row_count(), 4);
}

#[test]
fn show_in_a_opens_the_file_at_the_value() {
    let dir = tempfile::tempdir().unwrap();
    let a = write(dir.path(), "before.json", BEFORE);
    let b = write(dir.path(), "after.json", AFTER);
    let mut h = compare(dir.path(), &a, &b);
    run(&mut h);
    // By position: the first difference is $.users[1].name ("Bob" → "Robert").
    let first = {
        let o = h.state().active_compare().unwrap().outcome.clone().unwrap();
        o.diff.entries[0].left.unwrap()
    };
    assert_eq!(
        &BEFORE.as_bytes()[first.start as usize..first.end as usize],
        b"\"Bob\""
    );
    h.get_by_label(SHOW_IN_A).click();
    step_until(&mut h, "the file open with the value selected", |app| {
        app.compare_active.is_none()
            && app.tabs.first().is_some_and(|t| {
                matches!(t.state, TabState::Ready { .. })
                    && t.pending_reveal.is_none()
                    && !t.panes.is_locating()
                    && t.selection == Some(first.start)
            })
    });
    assert_eq!(h.state().tabs[0].name, "before.json");
    // The comparison stays in the sidebar; clicking it comes back.
    h.get_by_role_and_label(Role::Tab, "before.json vs after.json")
        .click();
    h.run_steps(2);
    assert_eq!(h.state().compare_active, Some(0));
}

#[test]
fn identical_files_say_so() {
    let dir = tempfile::tempdir().unwrap();
    let a = write(dir.path(), "a.json", BEFORE);
    // Reformatted, keys reordered: still the same.
    let b = write(
        dir.path(),
        "b.json",
        r#"{"version":1,"users":[{"name":"Ann","id":1,"tags":["a"]},{"id":2,"name":"Bob","tags":["b"]},{"id":3,"name":"Cy","tags":[]}]}"#,
    );
    let mut h = compare(dir.path(), &a, &b);
    run(&mut h);
    h.get_by_label("The files are the same");
    assert!(h.query_all_by_label("No differences").count() >= 1);
}

#[test]
fn sidebar_starts_and_closes_comparisons() {
    let dir = tempfile::tempdir().unwrap();
    let a = write(dir.path(), "before.json", BEFORE);
    let mut h = harness(BracerayApp::new(config(dir.path())));
    h.state_mut().open_path(&a);
    step_until(&mut h, "index", |app| {
        matches!(
            app.tabs.first().map(|t| &t.state),
            Some(TabState::Ready { .. })
        )
    });
    // The visible file becomes A.
    h.get_by_label(COMPARE_FILES).click();
    h.run_steps(3);
    let title = h.state().active_compare().unwrap().title();
    assert_eq!(title, "before.json vs File B");
    h.get_by_label("Choose file B.");
    h.get_by_label(&compare_close_label(&title)).click();
    h.run_steps(2);
    assert!(h.state().compares.is_empty());
    assert_eq!(h.state().compare_active, None);
    // Ctrl/Cmd+W closes the visible comparison, not the file.
    h.get_by_label(COMPARE_FILES).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::W);
    h.run_steps(2);
    assert!(h.state().compares.is_empty());
    assert_eq!(h.state().tabs.len(), 1);
}

#[test]
fn compare_with_from_an_open_file() {
    let dir = tempfile::tempdir().unwrap();
    let a = write(dir.path(), "before.json", BEFORE);
    let b = write(dir.path(), "after.json", AFTER);
    let mut h = harness(BracerayApp::new(config(dir.path())));
    h.state_mut().open_path(&a);
    h.state_mut().open_path(&b);
    step_until(&mut h, "both files", |app| {
        app.tabs.len() == 2
            && app
                .tabs
                .iter()
                .all(|t| matches!(t.state, TabState::Ready { .. }))
    });
    // after.json is visible; the menu of before.json makes before.json file A.
    h.get_by_role_and_label(Role::Tab, "before.json")
        .click_secondary();
    h.run_steps(3);
    h.get_by_label(COMPARE_WITH).click();
    h.run_steps(3);
    assert_eq!(
        h.state().active_compare().unwrap().title(),
        "before.json vs File B"
    );
}

#[test]
fn export_writes_a_patch_and_refuses_to_replace_a_compared_file() {
    let dir = tempfile::tempdir().unwrap();
    let a = write(dir.path(), "before.json", BEFORE);
    let b = write(dir.path(), "after.json", AFTER);
    let mut h = compare(dir.path(), &a, &b);
    run(&mut h);
    let outcome = h.state().active_compare().unwrap().outcome.clone().unwrap();
    let out = dir.path().join("patch.json");
    let n = export_to(
        &outcome,
        ExportFormat::Patch,
        &out,
        &CancelToken::new(),
        &Progress::default(),
    )
    .unwrap();
    assert!(n > 0);
    let patch: serde_json::Value = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
    assert_eq!(patch.as_array().map(Vec::len), Some(n as usize));
    let left = std::fs::read_dir(dir.path())
        .unwrap()
        .filter(|e| braceray_core::export::is_part_file(&e.as_ref().unwrap().path()))
        .count();
    assert_eq!(left, 0);
    let err = export_to(
        &outcome,
        ExportFormat::Json,
        &a,
        &CancelToken::new(),
        &Progress::default(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("Can't write over"), "{err}");
    assert_eq!(std::fs::read_to_string(&a).unwrap(), BEFORE);
}
