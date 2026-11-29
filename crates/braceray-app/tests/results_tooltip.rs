//! The results panel shows a clipped path in full in a tooltip over the path column.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use braceray_app::ui::search::FIELD;
use braceray_app::{AppConfig, BracerayApp};
use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

const LONG: &str = "$.a_rather_long_key_name_for_the_outer_object\
                    .another_quite_long_key_name_in_the_middle\
                    .and_one_more_long_key_name_before_the_value";

fn json() -> String {
    r#"{"short": "needle", "a_rather_long_key_name_for_the_outer_object":
        {"another_quite_long_key_name_in_the_middle":
        {"and_one_more_long_key_name_before_the_value": "needle"}}}"#
        .to_owned()
}

fn open(dir: &tempfile::TempDir) -> Harness<'static, BracerayApp> {
    let path: PathBuf = dir.path().join("t.json");
    std::fs::write(&path, json()).unwrap();
    let mut app = BracerayApp::new(AppConfig {
        settings_path: Some(dir.path().join("settings.json")),
        cache_dir: None,
        hold_indexing: None,
    });
    app.open_path(path);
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

/// The rect of the result row whose label starts with `prefix`.
fn row_rect(h: &Harness<'_, BracerayApp>, prefix: &str) -> egui::Rect {
    h.query_all_by_role(egui::accesskit::Role::Row)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with(prefix))
        })
        .unwrap_or_else(|| panic!("result row {prefix}"))
        .rect()
}

/// Hovers `pos` for about a second of app time (past the tooltip delay).
fn hover(h: &mut Harness<'_, BracerayApp>, pos: egui::Pos2) {
    h.hover_at(pos);
    h.run_steps(60);
}

#[test]
fn clipped_paths_show_in_full_in_a_tooltip() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = open(&dir);
    step_until(&mut h, "index", |a| {
        a.tabs
            .first()
            .and_then(|t| t.tree.as_ref())
            .is_some_and(|v| !v.is_preview() && v.jobs_running() == 0)
    });
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    h.run_steps(2);
    h.get_by_label(FIELD).type_text("needle");
    step_until(&mut h, "row paths", |a| {
        a.search.settled == a.search.query()
            && a.tabs[0].search.is_done()
            && a.tabs[0].search.info.len() == 2
    });

    // The long path is clipped in the row; hovering its path column shows all of it.
    let long = row_rect(&h, &format!("#2 {LONG}"));
    assert!(h.query_by_label(LONG).is_none());
    hover(&mut h, long.left_center() + egui::vec2(100.0, 0.0));
    h.get_by_label(LONG);

    // Hovering the preview column doesn't.
    hover(&mut h, long.right_center() - egui::vec2(200.0, 0.0));
    assert!(h.query_by_label(LONG).is_none());

    // A path that fits gets no tooltip.
    let short = row_rect(&h, "#1 $.short");
    hover(&mut h, short.left_center() + egui::vec2(60.0, 0.0));
    assert!(h.query_by_label("$.short").is_none());
}
