//! Layout checks of the Native design (step 12b): at the minimum window size and two
//! larger ones, in both themes, with every panel on screen (sidebar, toolbar, both panes,
//! results, path bar), no interactive widget overlaps a sibling and no label sticks out of
//! its container. The default missing-glyph policy (panic) also checks that every glyph
//! the chrome uses exists in the bundled fonts.

use std::time::{Duration, Instant};

use braceray_app::tab::TabState;
use braceray_app::{AppConfig, BracerayApp};
use eframe::egui::{self, Rect, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable as _};
use egui_kittest::{Harness, Node};

const SIZES: [(f32, f32); 3] = [(900.0, 560.0), (1280.0, 800.0), (1920.0, 1080.0)];

/// Roles that take clicks or keys.
fn interactive(role: Role) -> bool {
    matches!(
        role,
        Role::Button
            | Role::RadioButton
            | Role::CheckBox
            | Role::TextInput
            | Role::Tab
            | Role::Link
            | Role::ComboBox
            | Role::Slider
            | Role::SpinButton
    )
}

fn label(n: &Node<'_>) -> String {
    let a = n.accesskit_node();
    a.label()
        .or_else(|| a.value())
        .unwrap_or_default()
        .to_owned()
}

/// The nearest ancestor that is a real container (a window, dialog, menu, …): egui wraps
/// widgets in bounds-less generic containers, so widgets side by side are rarely direct
/// siblings.
fn group(n: &Node<'_>) -> String {
    let mut p = n.parent();
    while let Some(node) = p {
        let a = node.accesskit_node();
        if a.role() != Role::GenericContainer || a.bounding_box().is_some() {
            return format!("{:?}", a.id());
        }
        p = node.parent();
    }
    format!("{:?}", n.accesskit_node().id())
}

/// Overlaps and overflows in the tree under `root` (`screen` is the window), and how many
/// widgets were checked.
fn problems(root: &Node<'_>, screen: Rect) -> (Vec<String>, usize) {
    // Interactive widgets and labels with bounds, by group.
    let mut groups: std::collections::HashMap<_, Vec<(Rect, String, bool)>> = Default::default();
    let mut out = Vec::new();
    for n in root.children_recursive() {
        let a = n.accesskit_node();
        let role = a.role();
        if a.bounding_box().is_none() || !(interactive(role) || role == Role::Label) {
            continue;
        }
        let r = n.rect();
        // Horizontally only: rows scrolled out of a scroll area keep their nodes.
        let outside = r.left() < screen.left() - 1.0 || r.right() > screen.right() + 1.0;
        if role == Role::Label && outside {
            out.push(format!(
                "label {:?} {r:?} sticks out of the window",
                label(&n)
            ));
        }
        groups
            .entry(group(&n))
            .or_default()
            .push((r, label(&n), interactive(role)));
    }
    let checked = groups.values().map(Vec::len).sum();
    for boxes in groups.values() {
        for (i, (a, la, ia)) in boxes.iter().enumerate() {
            for (b, lb, ib) in &boxes[i + 1..] {
                // Two labels may touch (wrapped text); an interactive widget overlaps
                // nothing.
                let x = a.intersect(*b);
                if (*ia || *ib) && x.is_positive() && x.area() > 1.0 {
                    out.push(format!("{la:?} {a:?} overlaps {lb:?} {b:?}"));
                }
            }
        }
    }
    (out, checked)
}

fn harness(app: BracerayApp, size: (f32, f32), dark: bool) -> Harness<'static, BracerayApp> {
    let mut h = Harness::builder()
        .with_size(egui::vec2(size.0, size.1))
        .build_ui_state(|ui, app: &mut BracerayApp| app.show(ui), app);
    h.state_mut().settings.theme = if dark {
        braceray_app::settings::ThemeChoice::Dark
    } else {
        braceray_app::settings::ThemeChoice::Light
    };
    h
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

#[test]
fn no_overlaps_at_any_size_or_theme() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("orders.json");
    let mut json = String::from("{\"orders\": [");
    for i in 0..200 {
        if i > 0 {
            json.push(',');
        }
        json.push_str(&format!(
            "{{\"id\": {i}, \"customer\": {{\"name\": \"Anna {i}\", \"city\": \"Yerevan\"}}, \
             \"items\": [{{\"sku\": \"A-{i}\", \"qty\": 2}}], \"paid\": true, \"note\": null}}"
        ));
    }
    json.push_str("]}");
    std::fs::write(&file, json).unwrap();
    // A recent file too, so the sidebar's Recent section shows.
    let other = dir.path().join("recent.json");
    std::fs::write(&other, "[]").unwrap();

    let mut failures = Vec::new();
    for dark in [false, true] {
        for size in SIZES {
            let mut app = BracerayApp::new(AppConfig {
                settings_path: Some(dir.path().join(format!("s-{dark}-{}.json", size.0))),
                cache_dir: None,
                hold_indexing: None,
            });
            app.settings.recent_files = vec![other.clone()];
            app.open_path(&file);
            let mut h = harness(app, size, dark);
            step_until(&mut h, "index", |a| {
                a.tabs.first().is_some_and(|t| {
                    matches!(t.state, TabState::Ready { .. })
                        && t.tree.as_ref().is_some_and(|v| !v.is_preview())
                })
            });
            // Select a nested value so the path bar has a few levels, then search.
            h.get_by_label("orders : [200]").click();
            h.run_steps(2);
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
            h.run_steps(2);
            h.get_by_label(braceray_app::ui::search::FIELD)
                .type_text("Yerevan");
            h.step();
            step_until(&mut h, "search", |a| {
                let s = &a.tabs[0].search;
                a.search.settled == a.search.query()
                    && s.query().text == a.search.text
                    && s.is_done()
            });
            h.key_press(egui::Key::Enter);
            h.run_steps(5);
            let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size.0, size.1));
            let (found, checked) = problems(&h.root(), screen);
            // The typed text keeps room next to the toggles and the count.
            let field = h.get_by_label(braceray_app::ui::search::FIELD).rect();
            if field.width() < 80.0 {
                failures.push(format!("{size:?}: search text only {} wide", field.width()));
            }
            assert!(checked > 40, "{size:?}: only {checked} widgets seen");
            for p in found {
                failures.push(format!("{size:?} dark={dark}: {p}"));
            }
            // The Settings page at the same size.
            h.state_mut().show_settings = true;
            h.run_steps(3);
            let (found, _) = problems(&h.root(), screen);
            for p in found {
                failures.push(format!("{size:?} dark={dark} settings: {p}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_walker_finds_an_overlap() {
    let mut h = Harness::new_ui(|ui| {
        let r = Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(80.0, 24.0));
        ui.put(r, egui::Button::new("One"));
        ui.put(r.translate(egui::vec2(40.0, 0.0)), egui::Button::new("Two"));
    });
    h.run();
    let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let (found, _) = problems(&h.root(), screen);
    assert_eq!(found.len(), 1, "{found:?}");
}
