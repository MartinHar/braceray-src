//! Step 18 acceptance on real sizes (ignored; release only): two 1 GB files compared in
//! the app, timing the diff and the longest frame while it runs (the UI thread must never
//! block). Files: `fixtures-data/diff1g/` (see `crates/braceray-core/tests/diff_big.rs`).
//!
//! `cargo test --release -p braceray-app --test compare_big -- --ignored --nocapture`

use std::path::PathBuf;
use std::time::{Duration, Instant};

use braceray_app::compare::ArrayChoice;
use braceray_app::ui::compare::{COMPARE, STOP};
use braceray_app::{AppConfig, BracerayApp};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures-data/diff1g")
        .join(name)
}

/// Steps until `done`, returning the longest frame.
fn run_until(
    h: &mut Harness<'_, BracerayApp>,
    limit: Duration,
    done: impl Fn(&BracerayApp) -> bool,
) -> Duration {
    let start = Instant::now();
    let mut longest = Duration::ZERO;
    while !done(h.state()) {
        assert!(start.elapsed() < limit, "timed out");
        let t = Instant::now();
        h.step();
        let e = t.elapsed();
        if e > Duration::from_millis(20) {
            let v = h.state().active_compare();
            eprintln!(
                "slow frame {e:.2?}: progress {:?}, outcome {}, results {}",
                v.and_then(|v| v.progress()),
                v.is_some_and(|v| v.outcome.is_some()),
                v.is_some_and(|v| v.show_results)
            );
        }
        longest = longest.max(e);
        std::thread::sleep(Duration::from_millis(5));
    }
    longest
}

#[test]
#[ignore = "needs fixtures-data/diff1g (2 x 1 GB); run in release"]
fn two_1gb_files_compare_in_the_app_without_blocking() {
    let (a, b) = (fixture("diff_a_1g.json"), fixture("diff_b_1g.json"));
    if !a.exists() || !b.exists() {
        eprintln!("skipped: {} missing", a.display());
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let app = BracerayApp::new(AppConfig {
        settings_path: Some(dir.path().join("settings.json")),
        cache_dir: None,
        hold_indexing: None,
    });
    let mut h = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut BracerayApp| {
                ui.ctx()
                    .set_missing_glyph_policy(egui::epaint::text::MissingGlyphPolicy::Tofu);
                app.show(ui)
            },
            app,
        );
    h.run_steps(1);
    h.state_mut().new_compare(Some(a), Some(b));

    let t = Instant::now();
    let longest_index = run_until(&mut h, Duration::from_secs(120), |app| {
        app.active_compare().is_some_and(|v| v.blocker().is_none())
    });
    let indexed = t.elapsed();

    // Stop: the run ends at once and nothing is shown.
    h.get_by_label(COMPARE).click();
    h.run_steps(3);
    assert!(h.state().compares[0].progress().is_some(), "the diff runs");
    h.get_by_label(STOP).click();
    h.run_steps(2);
    let v = &h.state().compares[0];
    assert!(v.progress().is_none() && v.outcome.is_none() && !v.show_results);

    for (choice, key) in [
        (ArrayChoice::Index, ""),
        (ArrayChoice::Key, "id"),
        (ArrayChoice::Lcs, ""),
    ] {
        {
            let view = &mut h.state_mut().compares[0];
            view.setup.arrays = choice;
            view.setup.key_field = key.to_owned();
            view.show_results = false;
        }
        h.run_steps(1);
        h.get_by_label(COMPARE).click();
        let t = Instant::now();
        h.step();
        eprintln!("click frame {:.2?}", t.elapsed());
        let longest = run_until(&mut h, Duration::from_secs(60), |app| {
            app.active_compare()
                .is_some_and(|v| v.progress().is_none() && v.outcome.is_some() && v.show_results)
        });
        let took = t.elapsed();
        // Scroll through the results and step with F7 (rows texts built on demand).
        let t2 = Instant::now();
        for _ in 0..30 {
            h.key_press(egui::Key::F7);
            h.step();
            h.key_press(egui::Key::PageDown);
            h.step();
        }
        let browse = t2.elapsed() / 60;
        let o = h.state().compares[0].outcome.clone().unwrap();
        eprintln!(
            "{choice:?}: {} differences in {took:.2?} (core {:.2?}); longest frame {longest:.2?}; \
             browsing {browse:.2?} per key",
            o.diff.counts.total(),
            o.diff.elapsed
        );
        assert!(o.diff.counts.total() > 0);
        assert!(took < Duration::from_secs(30), "{choice:?} took {took:?}");
        assert!(
            longest < Duration::from_millis(50),
            "{choice:?}: a {longest:?} frame"
        );
        assert!(
            browse < Duration::from_millis(50),
            "{choice:?}: {browse:?} per key"
        );
    }
    eprintln!("indexing both: {indexed:.2?}, longest frame {longest_index:.2?}");
}
