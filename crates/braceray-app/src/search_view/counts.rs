//! The count texts of a tab's search: the results header / tooltip sentence and the short
//! count inside the search field.

use super::{Current, TabSearch, WAITING_INDEX};
use crate::format;

impl TabSearch {
    /// "Searching… 1,204 matches (37 %)", "18,442 matches", "match 312 of 18,442",
    /// "No matches", or the query error; empty without a query.
    pub fn count_text(&self) -> String {
        if let Some(e) = &self.error {
            return e.clone();
        }
        if self.waiting_index {
            return WAITING_INDEX.to_owned();
        }
        let Some(h) = &self.handle else {
            return String::new();
        };
        let n = h.count();
        if !h.is_done() {
            return format!("Searching… {} ({:.0} %)", matches(n), h.progress() * 100.0);
        }
        match (n, self.current) {
            (0, _) => "No matches".to_owned(),
            (_, Some(Current { index: Some(i), .. })) => format!(
                "match {} of {}",
                format::group_digits(i as u64 + 1),
                format::group_digits(n)
            ),
            (_, Some(Current { index: None, .. })) => format!(
                "match > {} of {}",
                format::group_digits(h.stored() as u64),
                format::group_digits(n)
            ),
            _ => matches(n),
        }
    }

    /// The count for the search field: "33 / 18,442", "18,442", "1,204…", "No matches",
    /// "Error" (the full text is [`count_text`](Self::count_text)); empty without a query.
    pub fn short_count_text(&self) -> String {
        if self.error.is_some() {
            return "Error".to_owned();
        }
        if self.waiting_index {
            return "Indexing…".to_owned();
        }
        let Some(h) = &self.handle else {
            return String::new();
        };
        let n = format::group_digits(h.count());
        if !h.is_done() {
            return format!("{n}…");
        }
        match (h.count(), self.current) {
            (0, _) => "No matches".to_owned(),
            (_, Some(Current { index: Some(i), .. })) => {
                format!("{} / {n}", format::group_digits(i as u64 + 1))
            }
            (_, Some(Current { index: None, .. })) => {
                format!("> {} / {n}", format::group_digits(h.stored() as u64))
            }
            _ => n,
        }
    }
}

fn matches(n: u64) -> String {
    if n == 1 {
        "1 match".to_owned()
    } else {
        format!("{} matches", format::group_digits(n))
    }
}
