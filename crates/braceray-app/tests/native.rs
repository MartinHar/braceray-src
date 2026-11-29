//! UI tests of the Native layout (step 12b): accent setting, sidebar toggle, and panel
//! sizes that survive a restart.

use std::path::Path;
use std::time::{Duration, Instant};

use braceray_app::settings::Settings;
use braceray_app::tab::TabState;
use braceray_app::theme::{self, Accent};
use braceray_app::{AppConfig, BracerayApp};
use eframe::egui::{self, Key, Modifiers, PointerButton, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

fn app(dir: &Path) -> BracerayApp {
    BracerayApp::new(AppConfig {
        settings_path: Some(dir.join("settings.json")),
        cache_dir: None,
        hold_indexing: None,
    })
}

fn harness(app: BracerayApp) -> Harness<'static, BracerayApp> {
    Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut BracerayApp| app.show(ui), app)
}

fn saved(h: &Harness<'_, BracerayApp>, dir: &Path) -> Settings {
    h.state().settings_store().flush();
    Settings::from_json(&std::fs::read_to_string(dir.join("settings.json")).unwrap())
}

fn step_until(h: &mut Harness<'_, BracerayApp>, what: &str, done: impl Fn(&BracerayApp) -> bool) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    h.run_steps(3);
}

/// Presses at `from`, moves to `to` in a few steps, releases.
fn drag(h: &mut Harness<'_, BracerayApp>, from: egui::Pos2, to: egui::Pos2) {
    h.event(egui::Event::PointerMoved(from));
    h.step();
    h.event(egui::Event::PointerButton {
        pos: from,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    for k in 1..=6 {
        let t = k as f32 / 6.0;
        h.event(egui::Event::PointerMoved(from + (to - from) * t));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: to,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(3);
}

#[test]
fn accent_applies_live_and_persists() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(app(dir.path()));
    h.run_steps(2);
    assert_eq!(theme::accent_of(&h.ctx), Accent::Cyan);
    h.get_by_label("Settings").click();
    h.run();
    h.get_by_label("Violet").click();
    h.run_steps(2);
    assert_eq!(theme::accent_of(&h.ctx), Accent::Violet);
    assert_eq!(saved(&h, dir.path()).accent, Accent::Violet);
    drop(h);
    let mut h = harness(app(dir.path()));
    h.run_steps(2);
    assert_eq!(theme::accent_of(&h.ctx), Accent::Violet);
}

#[test]
fn sidebar_hides_with_the_shortcut_and_the_button() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(app(dir.path()));
    h.run_steps(2);
    h.get_by_label("Settings");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num0);
    h.run_steps(2);
    assert!(h.query_by_label("Settings").is_none(), "sidebar hidden");
    assert!(!saved(&h, dir.path()).sidebar_visible);
    h.get_by_label(braceray_app::ui::toolbar::SIDEBAR).click();
    h.run_steps(2);
    h.get_by_label("Settings");
    assert!(saved(&h, dir.path()).sidebar_visible);
}

#[test]
fn sidebar_width_and_results_height_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.json");
    std::fs::write(&file, br#"{"a": "needle", "b": ["needle", 2]}"#).unwrap();
    let mut a = app(dir.path());
    a.open_path(&file);
    let mut h = harness(a);
    step_until(&mut h, "index", |a| {
        a.tabs
            .first()
            .is_some_and(|t| matches!(t.state, TabState::Ready { .. }))
    });
    // Sidebar: drag its right edge from 220 to ~300.
    let w0 = h.state().settings.sidebar_width;
    drag(&mut h, pos2(w0 + 1.0, 400.0), pos2(w0 + 81.0, 400.0));
    let w1 = saved(&h, dir.path()).sidebar_width;
    // egui starts a drag after a few points of movement.
    assert!((w1 - (w0 + 80.0)).abs() < 10.0, "sidebar {w0} → {w1}");

    // Results: search, then drag the inspector's top edge up by 100.
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    h.run_steps(2);
    h.get_by_label(braceray_app::ui::search::FIELD)
        .type_text("needle");
    h.step(); // typed text arrives on the next frame
    step_until(&mut h, "search", |a| {
        let s = &a.tabs[0].search;
        a.search.settled == a.search.query() && s.query().text == a.search.text && s.is_done()
    });
    let h0 = h.state().settings.results_height;
    // The header label "Results" sits in the middle of the 34 px header row.
    let header = h
        .query_all_by_label("Results")
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Label)
        .expect("results header")
        .rect();
    let top = header.center().y - 17.0;
    drag(&mut h, pos2(700.0, top), pos2(700.0, top - 100.0));
    let h1 = saved(&h, dir.path()).results_height;
    assert!((h1 - (h0 + 100.0)).abs() < 10.0, "results {h0} → {h1}");
    drop(h);

    let s =
        Settings::from_json(&std::fs::read_to_string(dir.path().join("settings.json")).unwrap());
    assert_eq!((s.sidebar_width, s.results_height), (w1, h1));
}

#[test]
fn settings_is_a_page_that_esc_and_a_file_leave() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.json");
    std::fs::write(&file, br#"{"a": 1}"#).unwrap();
    let mut a = app(dir.path());
    a.open_path(&file);
    let mut h = harness(a);
    step_until(&mut h, "index", |a| {
        a.tabs
            .first()
            .is_some_and(|t| matches!(t.state, TabState::Ready { .. }))
    });
    h.get_by_label("root : {1}");

    // The page replaces the content (no tree under it, no floating window).
    h.get_by_label("Settings").click();
    h.run_steps(2);
    assert!(h.state().show_settings);
    h.get_by_label_contains("Appearance");
    assert!(h.query_by_label("root : {1}").is_none(), "content replaced");
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(!h.state().show_settings);
    h.get_by_label("root : {1}");

    // A file in the sidebar leaves the page too.
    h.get_by_label("Settings").click();
    h.run_steps(2);
    assert!(h.state().show_settings);
    h.get_by_label("a.json").click();
    h.run_steps(2);
    assert!(!h.state().show_settings);
    h.get_by_label("root : {1}");
}
