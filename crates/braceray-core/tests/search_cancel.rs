//! Cancel latency of step 13 searches: slow regex patterns and the string-state pass of
//! a keys / values search. Its own test binary, and one test at a time: every search in a
//! process shares one pool, so other tests' searches would queue in front (as I-011).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use braceray_core::job::no_repaint;
use braceray_core::search::{Scope, SearchOptions, SearchQuery, start_search};

static SERIAL: Mutex<()> = Mutex::new(());

fn regex_query(text: &str) -> SearchQuery {
    SearchQuery {
        case_sensitive: true,
        regex: true,
        ..SearchQuery::new(text)
    }
}

/// Cancel latency for patterns that scan without matching (`(a+)+$` style, and a
/// Unicode class that defeats the literal prefilter).
#[test]
fn slow_patterns_cancel_quickly() {
    let _serial = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let mut hay = vec![b'a'; 96 << 20];
    hay.push(b'b');
    let hay = Arc::new(hay);
    for pattern in ["(a+)+$", r"(\w+\s?)+x\d"] {
        let q = regex_query(pattern);
        let h = start_search(hay.clone(), &q, SearchOptions::default(), no_repaint()).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        if !h.is_running() {
            continue; // finished already (fast machine): nothing to cancel
        }
        let t = Instant::now();
        h.cancel();
        while h.is_running() {
            std::thread::yield_now();
        }
        let took = t.elapsed();
        assert!(
            took < Duration::from_millis(100),
            "{pattern}: cancel took {took:?}"
        );
    }
}

#[test]
fn scoped_search_cancels_during_the_state_pass() {
    let _serial = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let hay = Arc::new(vec![b' '; 256 << 20]);
    let q = SearchQuery {
        scope: Scope::Keys,
        ..SearchQuery::new("x")
    };
    let h = start_search(hay, &q, SearchOptions::default(), no_repaint()).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    let t = Instant::now();
    h.cancel();
    h.wait();
    assert!(!h.is_done());
    assert!(
        t.elapsed() < Duration::from_millis(100),
        "{:?}",
        t.elapsed()
    );
}
