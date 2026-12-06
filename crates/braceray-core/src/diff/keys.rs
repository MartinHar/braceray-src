//! Suggested key fields for "Arrays: by key field".

use std::collections::{HashMap, HashSet};

use super::cursor::ChildCursor;
use super::hash::Hasher;
use crate::error::Error;
use crate::index::ContainerKind;
use crate::job::CancelToken;
use crate::nav::{Container, Navigator, ValueKind};
use crate::path::strip_quotes;

/// Elements sampled from the start of the main array.
const SAMPLE: usize = 1000;
/// A suggested field is in at least this share of the sampled objects.
const MIN_SHARE: f64 = 0.95;

struct Stat {
    first: usize,
    count: usize,
    values: HashSet<u64>,
}

/// Fields that identify the elements of the document's main array: present in more than
/// 95 % of the first 1,000 elements, with a different string or number in each. ID-like
/// names (`id`, `…_id`, `uuid`, `key`) come first, then the order they appear in. The main
/// array is the root (or the JSON Lines records), or the root object's biggest array.
/// Names are the raw key text without quotes.
///
/// # Errors
/// [`Error::Cancelled`].
///
/// # Example
/// ```
/// use braceray_core::diff::suggest_key_fields;
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::nav::Navigator;
/// use braceray_core::{CancelToken, Progress};
///
/// let bytes = br#"{"items": [{"sku": "a", "n": 1, "id": 7}, {"sku": "b", "n": 1, "id": 8}]}"#;
/// let (c, p) = (CancelToken::new(), Progress::default());
/// let index = build_bytes(bytes, &IndexOptions::default(), &c, &p)?;
/// let nav = Navigator::new(bytes, &index);
/// assert_eq!(suggest_key_fields(&nav, &c)?, ["id", "sku"]);
/// # Ok::<(), braceray_core::Error>(())
/// ```
pub fn suggest_key_fields(nav: &Navigator<'_>, cancel: &CancelToken) -> Result<Vec<String>, Error> {
    let Some(array) = main_array(nav) else {
        return Ok(Vec::new());
    };
    let hasher = Hasher {
        ordered_objects: false,
        numbers_by_value: false,
        seed: 0,
    };
    let bytes = nav.bytes();
    let mut stats: Vec<Stat> = Vec::new();
    let mut names: HashMap<&[u8], usize> = HashMap::new();
    let mut objects = 0usize;
    let mut cur = ChildCursor::new(array);
    for _ in 0..SAMPLE {
        cancel.check()?;
        let Some(item) = cur.next(nav) else {
            break;
        };
        if item.invalid || item.child.kind != ValueKind::Object {
            continue;
        }
        let Some(obj) = nav.container_of(&item.child) else {
            continue;
        };
        objects += 1;
        let mut members = ChildCursor::new(obj);
        while let Some(m) = members.next(nav) {
            let Some(key) = m.child.key else {
                continue;
            };
            if !matches!(m.child.kind, ValueKind::String | ValueKind::Number) {
                continue;
            }
            let name = strip_quotes(key.slice(bytes));
            let next = stats.len();
            let i = *names.entry(name).or_insert(next);
            if i == next {
                stats.push(Stat {
                    first: next,
                    count: 0,
                    values: HashSet::new(),
                });
            }
            stats[i].count += 1;
            stats[i]
                .values
                .insert(hasher.scalar(m.child.value.slice(bytes)));
        }
    }
    if objects < 2 {
        return Ok(Vec::new());
    }
    let mut found: Vec<(u8, usize, &[u8])> = names
        .iter()
        .filter_map(|(&name, &i)| {
            let s = &stats[i];
            let share = s.count as f64 / objects as f64;
            (share >= MIN_SHARE && s.values.len() == s.count).then_some((rank(name), s.first, name))
        })
        .collect();
    found.sort_unstable();
    Ok(found
        .into_iter()
        .map(|(_, _, n)| String::from_utf8_lossy(n).into_owned())
        .collect())
}

/// 0 for `id` / `_id`, 1 for other ID-like names, 2 for the rest.
fn rank(name: &[u8]) -> u8 {
    let lower = name.to_ascii_lowercase();
    if lower == b"id" || lower == b"_id" {
        0
    } else if [&b"id"[..], b"uuid", b"key", b"guid"]
        .iter()
        .any(|s| lower.ends_with(s))
    {
        1
    } else {
        2
    }
}

fn main_array(nav: &Navigator<'_>) -> Option<Container> {
    let root = nav.root_container()?;
    if root.records || root.kind == ContainerKind::Array {
        return Some(root);
    }
    let mut best: Option<(u64, Container)> = None;
    let mut cur = ChildCursor::new(root);
    while let Some(m) = cur.next(nav) {
        if m.child.kind != ValueKind::Array {
            continue;
        }
        let len = m.child.value.end - m.child.value.start;
        if best.is_none_or(|(l, _)| len > l)
            && let Some(c) = nav.container_of(&m.child)
        {
            best = Some((len, c));
        }
    }
    best.map(|(_, c)| c)
}
