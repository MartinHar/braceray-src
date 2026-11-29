//! The RFC 9535 compliance test suite (vendored in `tests/fixtures/jsonpath-cts/`).
//!
//! Braceray reports each selected value once, in document order, so a case passes when
//! our results' normalized paths equal the **set** of the expected paths (for cases with
//! several allowed results, any of them), our values equal the expected values, and our
//! results are sorted by offset. Invalid selectors must fail to parse.

mod common;

use std::collections::BTreeMap;

use braceray_core::index::{IndexOptions, build_bytes};
use braceray_core::jsonpath::{JsonPath, normalized_path, select};
use braceray_core::nav::Navigator;
use braceray_core::{CancelToken, Progress};
use serde_json::Value;

#[derive(serde::Deserialize)]
struct Case {
    name: String,
    selector: String,
    #[serde(default)]
    document: Option<Value>,
    #[serde(default)]
    result: Option<Vec<Value>>,
    #[serde(default)]
    result_paths: Option<Vec<String>>,
    #[serde(default)]
    results: Option<Vec<Vec<Value>>>,
    #[serde(default)]
    results_paths: Option<Vec<Vec<String>>>,
    #[serde(default)]
    invalid_selector: bool,
}

#[derive(serde::Deserialize)]
struct Suite {
    tests: Vec<Case>,
}

/// Our results for `case`: (normalized path, value) in document order.
fn run(case: &Case, doc: &Value) -> Result<Vec<(String, Value)>, String> {
    let q = JsonPath::parse(&case.selector).map_err(|e| format!("parse error: {e}"))?;
    let bytes = serde_json::to_vec(doc).map_err(|e| e.to_string())?;
    let index = build_bytes(
        &bytes,
        &IndexOptions::default(),
        &CancelToken::new(),
        &Progress::default(),
    )
    .map_err(|e| e.to_string())?;
    let found = select(&bytes, &index, &q, &CancelToken::new()).map_err(|e| e.to_string())?;
    if found
        .windows(2)
        .any(|w| w[0].value.start >= w[1].value.start)
    {
        return Err("results are not in document order".to_owned());
    }
    let nav = Navigator::new(&bytes, &index);
    found
        .iter()
        .map(|c| {
            let path = normalized_path(&bytes, &nav.path_of(&nav.node_at_offset(c.value.start)));
            let v: Value =
                serde_json::from_slice(c.value.slice(&bytes)).map_err(|e| e.to_string())?;
            Ok((path, v))
        })
        .collect()
}

/// Does `got` match one expected (values, paths) pair as a set?
fn matches(got: &[(String, Value)], values: &[Value], paths: &[String]) -> bool {
    let want: BTreeMap<&String, &Value> = paths.iter().zip(values).collect();
    let got_map: BTreeMap<&String, &Value> = got.iter().map(|(p, v)| (p, v)).collect();
    got_map.len() == got.len() && got_map == want
}

#[test]
fn compliance_suite() {
    let text = std::fs::read_to_string(common::fixture("jsonpath-cts/cts.json")).unwrap();
    let suite: Suite = serde_json::from_str(&text).unwrap();
    let mut failures = Vec::new();
    let (mut valid, mut invalid) = (0, 0);
    for case in &suite.tests {
        if case.invalid_selector {
            invalid += 1;
            if JsonPath::parse(&case.selector).is_ok() {
                failures.push(format!(
                    "{}: `{}` should be invalid",
                    case.name, case.selector
                ));
            }
            continue;
        }
        valid += 1;
        let Some(doc) = &case.document else {
            failures.push(format!("{}: no document", case.name));
            continue;
        };
        let got = match run(case, doc) {
            Ok(g) => g,
            Err(e) => {
                failures.push(format!("{}: `{}`: {e}", case.name, case.selector));
                continue;
            }
        };
        let ok = match (
            &case.result,
            &case.result_paths,
            &case.results,
            &case.results_paths,
        ) {
            (Some(v), Some(p), _, _) => matches(&got, v, p),
            (_, _, Some(vs), Some(ps)) => vs.iter().zip(ps).any(|(v, p)| matches(&got, v, p)),
            _ => false,
        };
        if !ok {
            let paths: Vec<&String> = got.iter().map(|(p, _)| p).collect();
            failures.push(format!(
                "{}: `{}` gave {paths:?}, want {:?}",
                case.name,
                case.selector,
                case.result_paths
                    .as_ref()
                    .or(case.results_paths.as_ref().and_then(|p| p.first()))
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases failed ({valid} valid, {invalid} invalid):\n{}",
        failures.len(),
        suite.tests.len(),
        failures.join("\n")
    );
}
