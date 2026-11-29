//! UI tests of step 13: the `.*` toggle, the `All ▾` scope chip and its menu, the inline
//! error of an invalid regex, and remembered search options.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use braceray_app::settings::{ScopeChoice, Settings};
use braceray_app::ui::search::{FIELD, REGEX, SCOPE};
use braceray_app::ui::settings_page::REMEMBER_SWITCH;
use braceray_app::{AppConfig, BracerayApp};
use eframe::egui::{self, Key, Modifiers, accesskit::Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

const ORDERS: &str = r#"{
  "orders": [
    {"id": 1, "items": [{"sku": "A-1", "qty": 3}, {"sku": "B-2", "qty": 1}]},
    {"id": 2, "items": []},
    {"id": 3, "note": "Երևան 東京"}
  ],
  "count": 3
}
"#;

fn app(dir: &Path) -> BracerayApp {
    BracerayApp::new(AppConfig {
        settings_path: Some(dir.join("settings.json")),
        cache_dir: None,
        hold_indexing: None,
    })
}

fn file(dir: &Path) -> PathBuf {
    let path = dir.join("o.json");
    std::fs::write(&path, ORDERS).unwrap();
    path
}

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

fn open(dir: &Path) -> Harness<'static, BracerayApp> {
    let mut a = app(dir);
    a.open_path(file(dir));
    let mut h = harness(a);
    step_until(&mut h, "index", |a| {
        a.tabs
            .first()
            .and_then(|t| t.tree.as_ref())
            .is_some_and(|v| !v.is_preview() && v.jobs_running() == 0)
    });
    h
}

/// Waits until the tab runs the bar's current query and it finished (or failed).
fn wait_search(h: &mut Harness<'_, BracerayApp>) {
    step_until(h, "search", |a| {
        let s = &a.tabs[0].search;
        a.search.settled == a.search.query() && *s.query() == a.search.query() && s.is_done()
    });
}

fn search(h: &mut Harness<'_, BracerayApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    h.run_steps(2);
    h.state_mut().search.text.clear();
    h.get_by_label(FIELD).type_text(text);
    h.step();
    wait_search(h);
}

fn count(h: &Harness<'_, BracerayApp>) -> String {
    h.state().tabs[0].search.count_text()
}

fn choose_scope(h: &mut Harness<'_, BracerayApp>, item: &str) {
    h.get_by_label(SCOPE).click();
    h.run_steps(2);
    h.get_by_label(item).click();
    h.run_steps(1);
    wait_search(h);
}

#[test]
fn regex_toggle_runs_a_regex() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = open(dir.path());
    search(&mut h, r"[AB]-\d");
    assert_eq!(count(&h), "No matches");
    h.get_by_label(REGEX).click();
    h.run_steps(1);
    wait_search(&mut h);
    assert!(h.state().tabs[0].search.query().regex);
    assert_eq!(count(&h), "2 matches");
    h.get_by_label(REGEX).click();
    wait_search(&mut h);
    assert_eq!(count(&h), "No matches");
}

#[test]
fn scope_chip_limits_matches_to_keys_or_values() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = open(dir.path());
    search(&mut h, "sku");
    assert_eq!(count(&h), "2 matches");
    assert_eq!(
        h.get_by_label(SCOPE).accesskit_node().value().as_deref(),
        Some("All")
    );
    choose_scope(&mut h, "Values only");
    assert_eq!(h.state().search.scope, ScopeChoice::Values);
    assert_eq!(count(&h), "No matches");
    choose_scope(&mut h, "Keys only");
    assert_eq!(count(&h), "2 matches");
    assert_eq!(
        h.get_by_label(SCOPE).accesskit_node().value().as_deref(),
        Some("Keys")
    );
    // "1" is a value three times (id 1, "A-1", qty 1) and never in a key.
    search(&mut h, "1");
    assert_eq!(count(&h), "No matches");
    choose_scope(&mut h, "Values only");
    assert_eq!(count(&h), "3 matches");
    choose_scope(&mut h, "Keys and values");
    assert_eq!(count(&h), "3 matches");
}

#[test]
fn invalid_regex_shows_an_inline_error() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = open(dir.path());
    h.get_by_label(REGEX).click();
    search(&mut h, "(sku");
    assert_eq!(count(&h), "Unclosed group at position 1");
    // The message is shown under the field (the field's count and the results header have
    // it as their accessible text too).
    let below = |h: &Harness<'_, BracerayApp>| {
        let field = h.get_by_label(FIELD).rect();
        h.query_all_by_label("Unclosed group at position 1")
            .filter(|n| n.accesskit_node().role() == Role::Label)
            .any(|n| {
                let r = n.rect();
                r.top() >= field.bottom() && r.top() < field.bottom() + 30.0
            })
    };
    assert!(below(&h), "no message under the field");
    h.get_by_label(FIELD).type_text(")");
    h.step();
    wait_search(&mut h);
    assert_eq!(count(&h), "2 matches");
    assert!(!below(&h));
    assert!(h.query_by_label("Unclosed group at position 1").is_none());
}

#[test]
fn search_options_are_remembered() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut h = open(dir.path());
        h.get_by_label(REGEX).click();
        h.run_steps(1);
        choose_scope(&mut h, "Keys only");
        h.state().settings_store().flush();
    }
    let saved =
        Settings::from_json(&std::fs::read_to_string(dir.path().join("settings.json")).unwrap());
    assert!(saved.search_options.regex);
    assert_eq!(saved.search_options.scope, ScopeChoice::Keys);
    let a = app(dir.path());
    assert!(a.search.regex);
    assert_eq!(a.search.scope, ScopeChoice::Keys);

    // Switched off: the next start begins with the defaults.
    let mut h = harness(a);
    h.run_steps(2);
    h.get_by_label("Settings").click();
    h.run_steps(2);
    h.query_all_by_label(REMEMBER_SWITCH)
        .find(|n| n.accesskit_node().role() == Role::CheckBox)
        .expect("the switch")
        .click();
    h.run_steps(2);
    h.state().settings_store().flush();
    let a = app(dir.path());
    assert!(!a.search.regex);
    assert_eq!(a.search.scope, ScopeChoice::All);
}
