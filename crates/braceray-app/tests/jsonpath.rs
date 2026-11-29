//! UI tests of step 14: JSONPath in the search field. `$` turns on by itself for text
//! starting with `$` (and can be turned off), queries run on the full index (waiting for
//! it), errors show the query with a caret, the examples box fills the field, and
//! JSONPath queries go to the history like text searches.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use braceray_app::search_view::WAITING_INDEX;
use braceray_app::ui::search::{CASE, EXAMPLES_NAME, FIELD, JSONPATH, caret_lines};
use braceray_app::{AppConfig, BracerayApp};
use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

const ORDERS: &str = r#"{
  "orders": [
    {"id": 1, "items": [{"sku": "A-1", "price": 3.5}, {"sku": "B-2", "price": 12}]},
    {"id": 2, "items": []},
    {"id": 3, "items": [{"sku": "C-3", "price": 40}]}
  ],
  "count": 3
}
"#;

fn app(dir: &Path, hold: Option<Arc<AtomicBool>>) -> BracerayApp {
    BracerayApp::new(AppConfig {
        settings_path: Some(dir.join("settings.json")),
        cache_dir: None,
        hold_indexing: hold,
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

fn indexed(a: &BracerayApp) -> bool {
    a.tabs
        .first()
        .and_then(|t| t.tree.as_ref())
        .is_some_and(|v| !v.is_preview() && v.jobs_running() == 0)
}

fn open(dir: &Path) -> Harness<'static, BracerayApp> {
    let mut a = app(dir, None);
    a.open_path(file(dir));
    let mut h = harness(a);
    step_until(&mut h, "index", indexed);
    h
}

/// Waits until the tab runs the bar's settled query and it finished (or failed).
fn wait_search(h: &mut Harness<'_, BracerayApp>) {
    step_until(h, "search", |a| {
        let s = &a.tabs[0].search;
        !a.search.is_unsettled()
            && *s.query() == a.search.settled
            && s.is_jsonpath() == a.search.settled_jsonpath
            && s.is_done()
            && !s.is_waiting_for_index()
    });
}

fn type_query(h: &mut Harness<'_, BracerayApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    h.run_steps(2);
    h.state_mut().search.text.clear();
    h.get_by_label(FIELD).type_text(text);
    h.step();
}

fn count(h: &Harness<'_, BracerayApp>) -> String {
    h.state().tabs[0].search.count_text()
}

#[test]
fn a_leading_dollar_runs_jsonpath() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = open(dir.path());
    type_query(&mut h, "$.orders[*].id");
    wait_search(&mut h);
    assert!(h.state().search.jsonpath, "$ turned on by itself");
    assert!(h.state().tabs[0].search.is_jsonpath());
    assert_eq!(count(&h), "3 matches");
    // The text toggles don't apply to JSONPath.
    assert!(h.get_by_label(CASE).accesskit_node().is_disabled());

    type_query(&mut h, "$..items[?@.price > 10].sku");
    wait_search(&mut h);
    assert_eq!(count(&h), "2 matches");
    let s = &h.state().tabs[0].search;
    let bytes = ORDERS.as_bytes();
    let found: Vec<&[u8]> = (0..s.stored())
        .map(|i| {
            let m = s.get(i).unwrap();
            &bytes[m.offset as usize..m.end() as usize]
        })
        .collect();
    assert_eq!(found, [&b"\"B-2\""[..], b"\"C-3\""]);

    // Next jumps to a result; a container result highlights only its bracket.
    type_query(&mut h, "$.orders[0]");
    wait_search(&mut h);
    h.key_press(Key::Enter);
    h.run_steps(3);
    let s = &h.state().tabs[0].search;
    let current = s.current.expect("a current match").m;
    assert_eq!(bytes[current.offset as usize], b'{');
    assert!(current.len > 1);
    assert_eq!(s.highlight(current, bytes).len, 1);
}

#[test]
fn dollar_can_be_turned_off_for_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = open(dir.path());
    type_query(&mut h, "$.orders");
    wait_search(&mut h);
    assert!(h.state().search.jsonpath);
    assert_eq!(count(&h), "1 match");

    h.get_by_label(JSONPATH).click();
    h.run_steps(1);
    wait_search(&mut h);
    assert!(!h.state().search.jsonpath);
    assert!(!h.state().tabs[0].search.is_jsonpath());
    assert_eq!(
        count(&h),
        "No matches",
        "searched for the text \"$.orders\""
    );
    // Typing on keeps it off.
    h.get_by_label(FIELD).type_text("[0]");
    h.step();
    assert!(!h.state().search.jsonpath);
    // Any other `$` text (here typed over the old one) turns it on again.
    type_query(&mut h, "$..id");
    wait_search(&mut h);
    assert!(h.state().search.jsonpath);
    assert_eq!(count(&h), "3 matches");
    // Text without `$` turns it off again.
    type_query(&mut h, "price");
    wait_search(&mut h);
    assert!(!h.state().search.jsonpath);
    assert_eq!(count(&h), "3 matches");
}

#[test]
fn an_invalid_query_shows_the_message_and_a_caret() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = open(dir.path());
    type_query(&mut h, "$.orders[1");
    wait_search(&mut h);
    let s = &h.state().tabs[0].search;
    let message = "Expected ',' or ']', found the end of the query";
    assert_eq!(s.error.as_deref(), Some(message));
    assert_eq!(s.error_pos, Some(10));
    // Under the field (and as the count's accessible text).
    assert!(h.query_all_by_label(message).count() >= 1);
    let (line, under) = caret_lines("$.orders[1", 10);
    h.get_by_label(&line);
    h.get_by_label(&under);
    assert_eq!(under, "          ^");

    // Leading blanks are trimmed; the caret still points into the typed text.
    type_query(&mut h, "  $.orders[?@.id = 1]");
    wait_search(&mut h);
    let s = &h.state().tabs[0].search;
    assert_eq!(
        s.error_pos,
        Some(17),
        "'=' is character 15 of the query, after 2 blanks"
    );
}

#[test]
fn examples_fill_the_field() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = open(dir.path());
    type_query(&mut h, "$");
    h.run_steps(2);
    h.get_by_label(EXAMPLES_NAME);
    h.get_by_label("$..price").click();
    h.run_steps(1);
    wait_search(&mut h);
    assert_eq!(h.state().search.text, "$..price");
    assert!(h.state().search.jsonpath);
    assert_eq!(count(&h), "3 matches");
    assert!(h.query_by_label(EXAMPLES_NAME).is_none(), "the box closes");
}

#[test]
fn queries_wait_for_the_full_index() {
    let dir = tempfile::tempdir().unwrap();
    let hold = Arc::new(AtomicBool::new(true));
    let mut a = app(dir.path(), Some(hold.clone()));
    a.open_path(file(dir.path()));
    let mut h = harness(a);
    h.run_steps(3);
    type_query(&mut h, "$..sku");
    step_until(&mut h, "the query to wait", |a| {
        a.tabs[0].search.is_waiting_for_index()
    });
    assert_eq!(count(&h), WAITING_INDEX);
    hold.store(false, Ordering::Relaxed);
    step_until(&mut h, "index", indexed);
    wait_search(&mut h);
    assert_eq!(count(&h), "3 matches");
}

#[test]
fn jsonpath_queries_go_to_the_history() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = open(dir.path());
    type_query(&mut h, "$..sku");
    wait_search(&mut h);
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert_eq!(
        h.state()
            .settings
            .search_history
            .first()
            .map(String::as_str),
        Some("$..sku")
    );
    // Picking it later (after a text search) brings JSONPath mode back.
    type_query(&mut h, "sku");
    wait_search(&mut h);
    assert!(!h.state().search.jsonpath);
    h.state_mut().search.set_text("$..sku".to_owned());
    wait_search(&mut h);
    assert!(h.state().search.jsonpath);
    assert_eq!(count(&h), "3 matches");
}

#[test]
fn a_slow_filter_shows_progress_and_a_new_query_replaces_it() {
    let dir = tempfile::tempdir().unwrap();
    // ~6 MB: several query units; each one counts every value of the file once.
    let mut text = String::from("[");
    for i in 0..60_000 {
        if i > 0 {
            text.push(',');
        }
        text.push_str(&format!(
            r#"{{"id": {i}, "tags": ["a", "b"], "p": {{"q": {i}}}}}"#
        ));
    }
    text.push(']');
    let path = dir.path().join("big.json");
    std::fs::write(&path, &text).unwrap();
    let mut a = app(dir.path(), None);
    a.open_path(path);
    let mut h = harness(a);
    step_until(&mut h, "index", indexed);
    type_query(&mut h, "$[?count($..*) > 0 && @.p.q >= 0].id");
    step_until(&mut h, "progress", |a| {
        let s = &a.tabs[0].search;
        s.handle().is_some() && (s.count_text().starts_with("Searching…") || s.is_done())
    });
    let shown = h.state().tabs[0].search.count_text();
    assert!(
        shown.starts_with("Searching…") && shown.ends_with("%)"),
        "{shown}"
    );
    // A new query drops (cancels) the running one and runs at once.
    type_query(&mut h, "$[0].id");
    wait_search(&mut h);
    assert_eq!(count(&h), "1 match");
}
