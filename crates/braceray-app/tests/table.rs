//! UI tests of the table view (step 16b): switching to it, the header's sort indicator,
//! drilling into a nested value and back, a cell selecting its value in the tree, copying
//! one cell and a block of cells (TSV), and the column layout kept across restarts.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use braceray_app::tab::TabState;
use braceray_app::table_view::TableView;
use braceray_app::ui::table_header::header_label;
use braceray_app::{AppConfig, BracerayApp};
use braceray_core::table::SortOrder;
use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

/// 30 orders; ids 1000.., totals descending so sorting reverses them.
fn orders() -> String {
    let rows: Vec<String> = (0..30)
        .map(|i| {
            format!(
                r#"{{"id": {}, "name": "n{i}", "total": {}, "customer": {{"city": "c{i}", "zip": {i}}}}}"#,
                1000 + i,
                500 - i * 10
            )
        })
        .collect();
    format!("[{}]", rows.join(",\n"))
}

struct Env {
    dir: tempfile::TempDir,
    /// The document (default: [`orders`]).
    text: Option<String>,
}

impl Env {
    fn new() -> Self {
        Env {
            dir: tempfile::tempdir().unwrap(),
            text: None,
        }
    }

    fn with(text: &str) -> Self {
        Env {
            text: Some(text.to_owned()),
            ..Env::new()
        }
    }

    fn config(&self) -> AppConfig {
        AppConfig {
            settings_path: Some(self.dir.path().join("settings.json")),
            cache_dir: None,
            hold_indexing: None,
        }
    }

    fn file(&self) -> PathBuf {
        let path = self.dir.path().join("orders.json");
        if !path.exists() {
            std::fs::write(&path, self.text.as_deref().unwrap_or(&orders())).unwrap();
        }
        path
    }

    /// A fresh app with the orders open, indexed, and shown as a table.
    fn open_table(&self) -> Harness<'static, BracerayApp> {
        let mut h = Harness::builder()
            .with_size(egui::vec2(1200.0, 700.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                |ui, app: &mut BracerayApp| app.show(ui),
                BracerayApp::new(self.config()),
            );
        h.state_mut().record_copies();
        h.state_mut().open_path(self.file());
        step_until(&mut h, "index", |a| {
            a.tabs.first().is_some_and(|t| {
                matches!(t.state, TabState::Ready { .. })
                    && t.tree
                        .as_ref()
                        .is_some_and(|v| v.full_index().is_some() && v.jobs_running() == 0)
                    && !t.panes.is_locating()
            })
        });
        h.get_by_label("Table view").click();
        wait_table(&mut h);
        h
    }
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
    h.run_steps(3);
}

fn table<'h>(h: &'h Harness<'_, BracerayApp>) -> &'h TableView {
    h.state().tabs[0].table.as_ref().expect("a table")
}

/// Waits for the current level's columns, its jobs and its first rows.
fn wait_table(h: &mut Harness<'_, BracerayApp>) {
    step_until(h, "table", |a| {
        a.tabs[0]
            .table
            .as_ref()
            .is_some_and(|t| t.on && t.level().columns.is_some() && t.busy().is_none())
    });
    let start = Instant::now();
    while h.query_by_label("…").is_some() || h.query_by_label("Reading columns…").is_some() {
        assert!(start.elapsed() < Duration::from_secs(20), "rows never came");
        h.step();
        std::thread::sleep(Duration::from_millis(2));
    }
    h.run_steps(2);
}

/// Texts put on the (mock) clipboard, waiting for the first one.
fn wait_copied(h: &mut Harness<'_, BracerayApp>) -> String {
    let start = Instant::now();
    loop {
        if let Some(t) = h.state_mut().take_copies().into_iter().next() {
            return t;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "nothing copied");
        h.step();
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn table_shows_columns_and_sorts_from_the_header() {
    let env = Env::new();
    let mut h = env.open_table();
    assert!(h.state().tabs[0].table_shown());
    for name in ["id", "name", "total", "customer"] {
        h.get_by_label(name);
    }
    h.get_by_label("1000");
    h.get_by_label("30 rows · 4 columns");

    h.get_by_label("total").click();
    wait_table(&mut h);
    h.get_by_label(&header_label("total", Some(SortOrder::Ascending)));
    assert_eq!(
        table(&h).level().sort.map(|(_, o)| o),
        Some(SortOrder::Ascending)
    );
    // Ascending totals: the last order (smallest total) comes first.
    let first = table(&h).level().element(0);
    assert_eq!(first, Some(29));

    h.get_by_label(&header_label("total", Some(SortOrder::Ascending)))
        .click();
    wait_table(&mut h);
    h.get_by_label(&header_label("total", Some(SortOrder::Descending)));
    assert_eq!(table(&h).level().element(0), Some(0));

    h.get_by_label(&header_label("total", Some(SortOrder::Descending)))
        .click();
    wait_table(&mut h);
    h.get_by_label("total");
    assert_eq!(table(&h).level().sort, None);
}

#[test]
fn nested_values_open_one_level_down_and_backspace_goes_back() {
    let env = Env::new();
    let mut h = env.open_table();
    // Keyboard: the cursor on `id` of row 0, then right to `customer`, Enter opens it.
    h.get_by_label("1000").click();
    h.run_steps(2);
    for _ in 0..3 {
        h.key_press(Key::ArrowRight);
    }
    h.key_press(Key::Enter);
    wait_table(&mut h);
    assert_eq!(table(&h).levels.len(), 2);
    // The layout key covers the column (every row's customer shares one layout).
    assert_eq!(table(&h).level().path, "$[*]['customer']");
    h.get_by_label("city");
    h.get_by_label("c0");
    h.get_by_label("1 row · 2 columns");

    h.key_press(Key::Backspace);
    wait_table(&mut h);
    assert_eq!(table(&h).levels.len(), 1);
    h.get_by_label("1000");

    // Double-click opens too; the breadcrumb goes back.
    h.get_by_label("1003").click();
    h.run_steps(2);
    for _ in 0..3 {
        h.key_press(Key::ArrowRight);
    }
    h.run_steps(2);
    let cursor = table(&h).level().cursor;
    assert_eq!(cursor, Some((3, 3)));
    h.key_press(Key::Enter);
    wait_table(&mut h);
    h.get_by_label("c3");
    // The breadcrumb's `$` (the status bar has one too, lower down).
    h.get_all_by_label("$")
        .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("a breadcrumb")
        .click();
    wait_table(&mut h);
    assert_eq!(table(&h).levels.len(), 1);
}

#[test]
fn a_cell_selects_its_value_in_the_tree() {
    let env = Env::new();
    let mut h = env.open_table();
    h.get_by_label("n4").click();
    step_until(&mut h, "tree selection", |a| {
        let t = a.tabs[0].tree.as_ref().unwrap();
        t.selected.and_then(|r| t.model.address(r)) == Some(vec![4, 1])
    });
}

#[test]
fn copy_gives_a_cell_or_a_tsv_block() {
    let env = Env::new();
    let mut h = env.open_table();
    h.get_by_label("n2").click();
    h.run_steps(2);
    h.event(egui::Event::Copy);
    assert_eq!(wait_copied(&mut h), "n2");

    // Shift+arrows extend the selection: 2 rows × 2 columns (name, total).
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowDown);
    h.run_steps(2);
    h.event(egui::Event::Copy);
    assert_eq!(wait_copied(&mut h), "n2\t480\nn3\t470\n");
}

#[test]
fn column_layout_is_kept_for_the_file() {
    let env = Env::new();
    {
        let mut h = env.open_table();
        let id = table(&h)
            .level()
            .columns
            .as_ref()
            .unwrap()
            .as_slice()
            .iter()
            .position(|c| c.name == "name")
            .unwrap();
        let tv = h.state_mut().tabs[0].table.as_mut().unwrap();
        tv.level_mut().layout.set_hidden(id, true);
        tv.level_mut().layout.set_width(0, 222.0);
        tv.layout_dirty = true;
        h.run_steps(3);
    }
    let h = env.open_table();
    let level = table(&h).level();
    let name = level
        .columns
        .as_ref()
        .unwrap()
        .as_slice()
        .iter()
        .position(|c| c.name == "name")
        .unwrap();
    assert!(level.layout.is_hidden(name));
    assert_eq!(level.layout.width(0), 222.0);
    assert!(h.query_by_label("n0").is_none());
}

#[test]
fn tsv_quotes_tabs_newlines_and_quotes_and_keeps_unicode() {
    let env = Env::with(
        r#"[{"k": "first", "v": "a\tb", "w": 1},
            {"k": "second", "v": "line1\nline2", "w": null},
            {"k": "third", "v": "say \"hi\"", "w": "=SUM(A1)"},
            {"k": "fourth", "v": "Ünï ёлка €"}]"#,
    );
    let mut h = env.open_table();
    h.get_by_label("first").click();
    h.run_steps(2);
    for _ in 0..3 {
        h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowDown);
    }
    for _ in 0..2 {
        h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
    }
    h.run_steps(2);
    h.event(egui::Event::Copy);
    assert_eq!(
        wait_copied(&mut h),
        "first\t\"a\tb\"\t1\n\
         second\t\"line1\nline2\"\tnull\n\
         third\t\"say \"\"hi\"\"\"\t'=SUM(A1)\n\
         fourth\tÜnï ёлка €\t\n"
    );
}
