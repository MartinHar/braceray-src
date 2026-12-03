//! Settings parsing, validation and persistence.

use super::*;

#[test]
fn round_trip() {
    let mut s = Settings {
        theme: ThemeChoice::Light,
        index_cache_enabled: false,
        tree_group_size: 500,
        path_format: PathFormat::Jq,
        js_root: "window.doc".to_owned(),
        copy_limit_bytes: 8 << 20,
        accent: Accent::Violet,
        pane_mode: PaneMode::Tree,
        sidebar_visible: false,
        sidebar_width: 300.0,
        results_height: 400.0,
        ..Settings::default()
    };
    s.push_recent(Path::new("/a.json"));
    s.push_recent(Path::new("/b.json"));
    assert_eq!(Settings::from_json(&s.to_json()), s);
}

#[test]
fn old_pane_toggles_become_a_pane_mode() {
    let mode = |json| Settings::from_json(json).pane_mode;
    assert_eq!(
        mode(r#"{"show_tree": false, "show_raw": false}"#),
        PaneMode::Split
    );
    assert_eq!(mode(r#"{"show_tree": false}"#), PaneMode::Raw);
    assert_eq!(mode(r#"{"show_raw": false}"#), PaneMode::Tree);
    assert_eq!(mode(r#"{}"#), PaneMode::Split);
    // The new field wins over the old ones.
    assert_eq!(
        mode(r#"{"show_raw": false, "pane_mode": "raw"}"#),
        PaneMode::Raw
    );
    assert_eq!(mode(r#"{"pane_mode": "sideways"}"#), PaneMode::Split);
}

#[test]
fn layout_sizes_are_clamped() {
    let s =
        Settings::from_json(r#"{"sidebar_width": 20, "results_height": 1e9, "accent": "teal"}"#);
    assert_eq!(s.sidebar_width, SIDEBAR_WIDTH_RANGE.0);
    assert_eq!(s.results_height, RESULTS_HEIGHT_RANGE.1);
    assert_eq!(s.accent, Accent::Cyan);
    let s = Settings::from_json(r#"{"sidebar_width": "wide"}"#);
    assert_eq!(s.sidebar_width, DEFAULT_SIDEBAR_WIDTH);
    let mut s = Settings {
        results_height: f32::NAN,
        ..Settings::default()
    };
    s.validate();
    assert_eq!(s.results_height, DEFAULT_RESULTS_HEIGHT);
}

#[test]
fn bad_values_reset_one_by_one() {
    let s = Settings::from_json(
        r#"{"theme": "purple", "index_cache_enabled": false, "index_cache_max_bytes": 5,
            "tree_group_size": "big", "max_stored_results": 2000, "extra": 1}"#,
    );
    let d = Settings::default();
    assert_eq!(s.theme, d.theme);
    assert!(!s.index_cache_enabled);
    assert_eq!(s.index_cache_max_bytes, d.index_cache_max_bytes);
    assert_eq!(s.tree_group_size, d.tree_group_size);
    assert_eq!(s.max_stored_results, 2000);
    assert_eq!(Settings::from_json("not json"), d);
    assert_eq!(Settings::from_json("[1, 2]"), d);
    assert_eq!(Settings::from_json(""), d);
}

#[test]
fn copy_settings_are_validated() {
    let s = Settings::from_json(
        r#"{"path_format": "javascript", "js_root": "1bad", "copy_limit_bytes": 12}"#,
    );
    let d = Settings::default();
    assert_eq!(s.path_format, PathFormat::JavaScript);
    assert_eq!(s.js_root, d.js_root);
    assert_eq!(s.copy_limit_bytes, d.copy_limit_bytes);
    let s = Settings::from_json(r#"{"path_format": "xpath"}"#);
    assert_eq!(s.path_format, PathFormat::JsonPath);
    for ok in ["data", "$json", "window.data", "_", "a1"] {
        assert!(valid_js_root(ok), "{ok}");
    }
    for bad in ["", "1a", ".a", "a.", "a..b", "a b", "a[0]", "a;alert(1)"] {
        assert!(!valid_js_root(bad), "{bad}");
    }
    assert!(!valid_js_root(&"a".repeat(MAX_JS_ROOT + 1)));
}

#[test]
fn search_history_is_capped_deduplicated_and_persisted() {
    let mut s = Settings::default();
    for i in 0..30 {
        s.push_history(&format!("q{i}"));
    }
    assert!(s.push_history("q5"));
    assert!(!s.push_history("q5"));
    assert!(!s.push_history(""));
    assert_eq!(s.search_history.len(), MAX_HISTORY);
    assert_eq!(s.search_history[0], "q5");
    assert_eq!(s.search_history[1], "q29");
    let back = Settings::from_json(&s.to_json());
    assert_eq!(back.search_history, s.search_history);
    let bad = Settings::from_json(r#"{"search_history": ["a", "", "a", "b"]}"#);
    assert_eq!(bad.search_history, ["a", "b"]);
}

#[test]
fn recent_list_is_capped_and_deduplicated() {
    let mut s = Settings::default();
    for i in 0..20 {
        s.push_recent(Path::new(&format!("/f{i}.json")));
    }
    s.push_recent(Path::new("/f10.json"));
    assert_eq!(s.recent_files.len(), MAX_RECENT);
    assert_eq!(s.recent_files[0], Path::new("/f10.json"));
    assert_eq!(
        s.recent_files
            .iter()
            .filter(|p| p.ends_with("f10.json"))
            .count(),
        1
    );

    let json = r#"{"recent_files": ["/a", "/a", "", "/b"]}"#;
    assert_eq!(
        Settings::from_json(json).recent_files,
        vec![PathBuf::from("/a"), PathBuf::from("/b")]
    );
}

#[test]
fn store_saves_in_background_and_loads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub").join("settings.json");
    let store = SettingsStore::new(Some(path.clone()));
    assert_eq!(store.load(), Settings::default());
    let s = Settings {
        theme: ThemeChoice::Dark,
        ..Settings::default()
    };
    store.save(&Settings::default());
    store.save(&s);
    store.flush();
    assert_eq!(SettingsStore::new(Some(path)).load(), s);
    let leftovers = std::fs::read_dir(dir.path().join("sub")).unwrap().count();
    assert_eq!(leftovers, 1, "no temp files left");
}

#[test]
fn default_path_is_absolute() {
    if let Some(p) = default_path() {
        assert!(p.is_absolute());
        assert!(p.ends_with("settings.json"));
    }
}

#[test]
fn search_options_round_trip_and_bad_values() {
    let s = Settings {
        remember_search_options: false,
        search_options: SearchToggles {
            case_sensitive: true,
            whole_word: false,
            regex: true,
            scope: ScopeChoice::Values,
        },
        ..Settings::default()
    };
    assert_eq!(Settings::from_json(&s.to_json()), s);
    assert!(Settings::default().remember_search_options);
    // A bad scope resets the whole group; missing fields get their defaults.
    let s = Settings::from_json(r#"{"search_options": {"regex": true, "scope": "both"}}"#);
    assert_eq!(s.search_options, SearchToggles::default());
    let s = Settings::from_json(r#"{"search_options": {"scope": "keys"}}"#);
    assert_eq!(s.search_options.scope, ScopeChoice::Keys);
    assert!(!s.search_options.regex);
    assert_eq!(
        ScopeChoice::Keys.scope(),
        braceray_core::search::Scope::Keys
    );
}

#[test]
fn mode_choices_are_remembered_capped_and_validated() {
    let mut s = Settings::default();
    let a = Path::new("/data/a.json");
    assert_eq!(s.mode_choice(a), None);
    s.set_mode_choice(a, true);
    s.set_mode_choice(Path::new("/data/b.log"), false);
    s.set_mode_choice(a, false);
    assert_eq!(s.mode_choice(a), Some(false));
    assert_eq!(s.mode_choices.len(), 2);
    assert_eq!(s.mode_choices[0].path, a);
    let back = Settings::from_json(&s.to_json());
    assert_eq!(back.mode_choices, s.mode_choices);

    for i in 0..MAX_MODE_CHOICES + 10 {
        s.set_mode_choice(Path::new(&format!("/f{i}")), true);
    }
    assert_eq!(s.mode_choices.len(), MAX_MODE_CHOICES);

    // A bad entry resets the field only; duplicates and empty paths are dropped.
    let bad = Settings::from_json(r#"{"mode_choices": [{"path": 3}], "tree_group_size": 50}"#);
    assert!(bad.mode_choices.is_empty());
    assert_eq!(bad.tree_group_size, 50);
    let dup = Settings::from_json(
        r#"{"mode_choices": [{"path": "/x", "json_lines": true}, {"path": "/x", "json_lines": false}, {"path": "", "json_lines": true}]}"#,
    );
    assert_eq!(dup.mode_choice(Path::new("/x")), Some(true));
    assert_eq!(dup.mode_choices.len(), 1);
}
