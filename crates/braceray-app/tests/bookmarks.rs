//! UI tests of step 15: bookmarks. Toggle (Ctrl/Cmd+B, context menu), the sidebar list
//! (click jumps, double-click renames, drag reorders, ✕ / Del deletes, copy all), F2 /
//! Shift+F2, the section toggle, and persistence: across restarts, after the file was
//! regenerated (found again by path), and deep inside a grouped array.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use braceray_app::bookmarks::{NOT_A_VALUE, WRAPPED_FIRST};
use braceray_app::tab::TabState;
use braceray_app::ui::bookmarks::{COPY_ALL, HEADER, RENAME, delete_label};
use braceray_app::ui::tree::{ADD_BOOKMARK, REMOVE_BOOKMARK};
use braceray_app::{AppConfig, BracerayApp};
use eframe::egui::{self, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

const ORDERS: &str = r#"{
  "orders": [
    {"id": 1, "customer": {"name": "Ann"}},
    {"id": 2, "customer": {"name": "Bob"}},
    {"id": 3, "customer": {"name": "Cy"}}
  ],
  "count": 3
}
"#;

fn config(dir: &Path) -> AppConfig {
    AppConfig {
        settings_path: Some(dir.join("settings.json")),
        cache_dir: None,
        hold_indexing: None,
    }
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

/// Nothing is moving: bookmark jobs, locate / reveal and tree jobs are done.
fn settled(a: &BracerayApp) -> bool {
    a.tabs.first().is_some_and(|t| {
        let tree = t.tree.as_ref();
        t.bookmarks.is_ready()
            && !t.bookmarks.is_busy()
            && !t.panes.is_locating()
            && tree.is_some_and(|v| !v.is_preview() && v.jobs_running() == 0 && !v.is_revealing())
    })
}

fn open(dir: &Path, path: &Path) -> Harness<'static, BracerayApp> {
    let mut h = harness(BracerayApp::new(config(dir)));
    h.state_mut().open_path(path);
    step_until(&mut h, "index + bookmarks", |a| {
        matches!(
            a.tabs.first().map(|t| &t.state),
            Some(TabState::Ready { .. })
        ) && settled(a)
    });
    h
}

fn write(dir: &Path, text: &str) -> PathBuf {
    let path = dir.join("orders.json");
    std::fs::write(&path, text).unwrap();
    path
}

fn go_to(h: &mut Harness<'_, BracerayApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::L);
    h.run_steps(2);
    h.query_all_by_role(egui::accesskit::Role::TextInput)
        .find(|n| n.accesskit_node().label().is_none())
        .expect("the Go to field")
        .type_text(text);
    h.run_steps(1);
    h.key_press(Key::Enter);
    step_until(h, "go to", |a| a.goto.is_none() && settled(a));
}

/// The JSONPath of the tree selection.
fn selected(h: &Harness<'_, BracerayApp>) -> String {
    let tree = h.state().tabs[0].tree.as_ref().unwrap();
    let path = tree.selected_path().unwrap();
    braceray_core::path::jsonpath(tree.document().bytes(), &path)
}

fn labels(h: &Harness<'_, BracerayApp>) -> Vec<String> {
    let b = &h.state().tabs[0].bookmarks;
    b.items().iter().map(|i| i.bookmark.label.clone()).collect()
}

fn paths(h: &Harness<'_, BracerayApp>) -> Vec<String> {
    let b = &h.state().tabs[0].bookmarks;
    b.items()
        .iter()
        .map(|i| i.bookmark.jsonpath.clone())
        .collect()
}

fn toggle(h: &mut Harness<'_, BracerayApp>) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::B);
    h.run_steps(2);
    step_until(h, "bookmark", settled);
}

fn add(h: &mut Harness<'_, BracerayApp>, path: &str) {
    go_to(h, path);
    toggle(h);
}

/// The panel row of bookmark `label`.
fn mark<'h>(h: &'h Harness<'_, BracerayApp>, label: &'h str) -> egui_kittest::Node<'h> {
    h.get_by_role_and_label(egui::accesskit::Role::ListItem, label)
}

fn has_mark(h: &Harness<'_, BracerayApp>, label: &str) -> bool {
    h.query_by_role_and_label(egui::accesskit::Role::ListItem, label)
        .is_some()
}

/// Clicks the panel row of bookmark `label` and waits for the jump.
fn click_row(h: &mut Harness<'_, BracerayApp>, label: &str) {
    mark(h, label).click();
    h.run_steps(2);
    step_until(h, "jump", settled);
}

fn press(h: &mut Harness<'_, BracerayApp>, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(2);
    step_until(h, "keys", settled);
}

#[test]
fn add_list_jump_and_remove() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = open(dir.path(), &write(dir.path(), ORDERS));
    add(&mut h, "$.orders[1].customer.name");
    add(&mut h, "$.count");
    assert_eq!(labels(&h), ["name", "count"]);
    assert_eq!(paths(&h), ["$.orders[1].customer.name", "$.count"]);
    // Both are in the panel and marked in the gutters.
    mark(&h, "name");
    mark(&h, "count");
    let bob = ORDERS.find("\"Bob\"").unwrap() as u64;
    assert!(h.state().tabs[0].bookmarks.is_marked(bob));
    assert_eq!(h.state().tabs[0].bookmarks.marks().len(), 2);

    // A click on the list shows the value.
    go_to(&mut h, "$.orders[0]");
    click_row(&mut h, "name");
    assert_eq!(selected(&h), "$.orders[1].customer.name");
    // Ctrl/Cmd+B on a bookmarked value removes it.
    toggle(&mut h);
    assert_eq!(labels(&h), ["count"]);
    assert!(!h.state().tabs[0].bookmarks.is_marked(bob));

    // The tree's context menu adds and removes too.
    h.get_by_label("name : \"Bob\"").click_secondary();
    h.run_steps(2);
    h.get_by_label_contains(ADD_BOOKMARK).click();
    h.run_steps(2);
    step_until(&mut h, "added", settled);
    assert_eq!(labels(&h), ["count", "name"]);
    h.get_by_label("name : \"Bob\"").click_secondary();
    h.run_steps(2);
    h.get_by_label_contains(REMOVE_BOOKMARK).click();
    h.run_steps(2);
    assert_eq!(labels(&h), ["count"]);
}

#[test]
fn group_rows_are_not_bookmarked() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = String::from("[");
    for i in 0..1500 {
        doc.push_str(if i == 0 { "" } else { "," });
        doc.push_str(&i.to_string());
    }
    doc.push(']');
    let mut h = open(dir.path(), &write(dir.path(), &doc));
    // Row 0 is the root, row 1 the first group ([0 … 999]).
    h.key_press(Key::ArrowDown);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    toggle(&mut h);
    assert!(labels(&h).is_empty());
    let toast = h.state().tabs[0].search.toast.clone().unwrap().0;
    assert_eq!(toast, NOT_A_VALUE);
}

#[test]
fn rename_reorder_copy_and_delete() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = open(dir.path(), &write(dir.path(), ORDERS));
    h.state_mut().record_copies();
    add(&mut h, "$.orders[0].id");
    add(&mut h, "$.orders[1].customer.name");
    add(&mut h, "$.count");
    assert_eq!(labels(&h), ["id", "name", "count"]);

    // Double-click renames; Enter saves.
    mark(&h, "name").click();
    h.run_steps(2);
    mark(&h, "name").click();
    h.run_steps(3);
    h.get_by_label(RENAME).type_text("Bob's name");
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(labels(&h), ["id", "Bob's name", "count"]);
    // Esc cancels a rename (after the double-click time).
    h.run_steps(30);
    mark(&h, "id").click();
    h.run_steps(2);
    mark(&h, "id").click();
    h.run_steps(3);
    h.get_by_label(RENAME).type_text("nope");
    h.run_steps(1);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert_eq!(labels(&h), ["id", "Bob's name", "count"]);
    step_until(&mut h, "jumps", settled);

    // Drag "count" above "id".
    let from = mark(&h, "count").rect().center();
    let to = mark(&h, "id").rect().center() - egui::vec2(0.0, 10.0);
    h.event(egui::Event::PointerMoved(from));
    h.event(egui::Event::PointerButton {
        pos: from,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    for k in 1..=10 {
        let p = from + (to - from) * (k as f32 / 10.0);
        h.event(egui::Event::PointerMoved(p));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: to,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(3);
    assert_eq!(labels(&h), ["count", "id", "Bob's name"]);

    h.get_by_label(COPY_ALL).click();
    h.run_steps(2);
    assert_eq!(
        h.state_mut().take_copies(),
        ["$.count\n$.orders[0].id\n$.orders[1].customer.name\n"]
    );

    // ✕ deletes; so does Del when the list has the keyboard.
    h.get_by_label(&delete_label("id")).click();
    h.run_steps(2);
    assert_eq!(labels(&h), ["count", "Bob's name"]);
    click_row(&mut h, "count");
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(h.state().tabs[0].bookmarks.selected, Some(1));
    press(&mut h, Modifiers::NONE, Key::Delete);
    assert_eq!(labels(&h), ["count"]);
    // Enter jumps to the selected row (the list keeps the keyboard).
    h.state_mut().tabs[0].tree.as_mut().unwrap().select(0);
    h.run_steps(2);
    assert_eq!(selected(&h), "$");
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(selected(&h), "$.count");
}

#[test]
fn f2_steps_through_bookmarks_in_document_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = open(dir.path(), &write(dir.path(), ORDERS));
    // Added out of document order.
    add(&mut h, "$.count");
    add(&mut h, "$.orders[1].customer.name");
    add(&mut h, "$.orders[0].id");
    go_to(&mut h, "$.orders[0]");
    let mut seen = Vec::new();
    for _ in 0..4 {
        press(&mut h, Modifiers::NONE, Key::F2);
        seen.push(selected(&h));
    }
    assert_eq!(
        seen,
        [
            "$.orders[0].id",
            "$.orders[1].customer.name",
            "$.count",
            "$.orders[0].id"
        ]
    );
    let toast = h.state().tabs[0].search.toast.clone().unwrap().0;
    assert_eq!(toast, WRAPPED_FIRST);
    press(&mut h, Modifiers::SHIFT, Key::F2);
    assert_eq!(selected(&h), "$.count");
    press(&mut h, Modifiers::SHIFT, Key::F2);
    assert_eq!(selected(&h), "$.orders[1].customer.name");
    // The panel follows.
    assert_eq!(h.state().tabs[0].bookmarks.selected, Some(1));
}

#[test]
fn the_section_collapses_and_is_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = open(dir.path(), &write(dir.path(), ORDERS));
    add(&mut h, "$.count");
    assert_eq!(
        h.get_by_label(HEADER).accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::B);
    h.run_steps(2);
    assert!(!h.state().settings.bookmarks_open);
    assert!(!has_mark(&h, "count"), "rows hidden");
    h.get_by_label(HEADER).click();
    h.run_steps(2);
    assert!(h.state().settings.bookmarks_open);
    mark(&h, "count");
    // With the sidebar hidden, the shortcut shows it with the section open.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num0);
    h.run_steps(2);
    assert!(!h.state().settings.sidebar_visible);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::B);
    h.run_steps(2);
    assert!(h.state().settings.sidebar_visible && h.state().settings.bookmarks_open);
}

fn set_mtime(path: &Path, secs: u64) {
    let f = std::fs::File::options().write(true).open(path).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap();
}

#[test]
fn bookmarks_survive_a_restart_and_a_regenerated_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(dir.path(), ORDERS);
    {
        let mut h = open(dir.path(), &path);
        add(&mut h, "$.orders[1].customer.name");
        add(&mut h, "$.count");
        mark(&h, "name").click();
        h.run_steps(2);
        mark(&h, "name").click();
        h.run_steps(3);
        h.get_by_label(RENAME).type_text("Bob");
        h.key_press(Key::Enter);
        h.run_steps(3);
        h.state_mut().flush_bookmarks();
    }
    assert!(dir.path().join("bookmarks.json").exists());

    // Restart: same file, same offsets.
    let old_bob = ORDERS.find("\"Bob\"").unwrap() as u64;
    {
        let mut h = open(dir.path(), &path);
        assert_eq!(labels(&h), ["Bob", "count"]);
        let b = &h.state().tabs[0].bookmarks;
        assert!(b.items().iter().all(|i| i.at.is_some()));
        assert!(b.is_marked(old_bob));
        click_row(&mut h, "Bob");
        assert_eq!(selected(&h), "$.orders[1].customer.name");
        h.state_mut().flush_bookmarks();
    }

    // Regenerated: same structure, a new member first (other offsets), `count` gone.
    let new = ORDERS
        .replace(
            "{\n  \"orders\"",
            "{\n  \"meta\": {\"v\": 2},\n  \"orders\"",
        )
        .replace(",\n  \"count\": 3", "");
    std::fs::write(&path, &new).unwrap();
    set_mtime(&path, 2_000_000_000);
    {
        let mut h = open(dir.path(), &path);
        assert_eq!(labels(&h), ["Bob", "count"]);
        let b = &h.state().tabs[0].bookmarks;
        let new_bob = new.find("\"Bob\"").unwrap() as u64;
        assert_ne!(new_bob, old_bob);
        assert_eq!(b.items()[0].at.unwrap().value.start, new_bob);
        assert!(b.items()[1].at.is_none(), "count is not found");
        assert!(b.items()[1].bookmark.not_found);
        click_row(&mut h, "Bob");
        assert_eq!(selected(&h), "$.orders[1].customer.name");
        h.state_mut().flush_bookmarks();
    }
    // The new offsets and identity were saved; the missing one is kept.
    let saved = std::fs::read_to_string(dir.path().join("bookmarks.json")).unwrap();
    let store = braceray_core::bookmarks::BookmarkStore::from_json(&saved);
    let entry = &store.files()[0];
    assert_eq!(entry.bookmarks.len(), 2);
    assert_eq!(
        entry.bookmarks[0].byte_offset,
        new.find("\"Bob\"").unwrap() as u64
    );
    assert!(entry.bookmarks[1].not_found);
}

#[test]
fn bookmarks_deep_inside_grouped_arrays_jump_correctly() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = String::from("{\"rows\": [\n");
    for i in 0..5000 {
        if i > 0 {
            doc.push_str(",\n");
        }
        doc.push_str(&format!(
            "  {{\"id\": {i}, \"deep\": {{\"x\": {{\"y\": [{i}, \"v{i}\"]}}}}}}"
        ));
    }
    doc.push_str("\n]}\n");
    let path = write(dir.path(), &doc);
    // Saved for another version of the file: found by path.
    let canonical = std::fs::canonicalize(&path).unwrap();
    let store = serde_json::json!({
        "version": 1,
        "files": [{
            "path": canonical,
            "identity": {"size": 1, "mtime_ns": 1, "content_hash": 1},
            "bookmarks": [
                {"label": "deep y", "jsonpath": "$.rows[4321].deep.x.y[1]", "byte_offset": 0, "created_at": 0},
                {"label": "early", "jsonpath": "$.rows[17].id", "byte_offset": 0, "created_at": 0}
            ]
        }]
    });
    std::fs::write(dir.path().join("bookmarks.json"), store.to_string()).unwrap();
    let mut h = open(dir.path(), &path);
    assert_eq!(labels(&h), ["deep y", "early"]);
    click_row(&mut h, "deep y");
    assert_eq!(selected(&h), "$.rows[4321].deep.x.y[1]");
    let tree = h.state().tabs[0].tree.as_ref().unwrap();
    let row = tree.row(tree.selected.unwrap()).unwrap();
    let text = braceray_core::nav::Span::slice(
        &match row.item {
            braceray_core::tree::RowItem::Value(v) => v.child.value,
            _ => panic!("a value row"),
        },
        tree.document().bytes(),
    )
    .to_vec();
    assert_eq!(text, b"\"v4321\"");
    // F2 from there wraps to the early one; Shift+F2 goes back.
    press(&mut h, Modifiers::NONE, Key::F2);
    assert_eq!(selected(&h), "$.rows[17].id");
    press(&mut h, Modifiers::SHIFT, Key::F2);
    assert_eq!(selected(&h), "$.rows[4321].deep.x.y[1]");
}
