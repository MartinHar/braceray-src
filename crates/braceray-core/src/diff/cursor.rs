//! Streaming over the children of a container without building a checkpoint table (the
//! diff walks millions of small containers once; caching tables for them would only churn
//! the navigator cache).

use crate::nav::scan::Ends;
use crate::nav::{Child, Container, Navigator};

/// One child, with its index and whether it is an invalid JSON Lines record.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Item {
    pub child: Child,
    pub index: u64,
    pub invalid: bool,
}

/// Reads the children of a container one after another.
#[derive(Debug, Clone)]
pub(crate) struct ChildCursor {
    c: Container,
    pos: usize,
    hint: Option<usize>,
    index: u64,
}

impl ChildCursor {
    /// From the first child.
    pub(crate) fn new(c: Container) -> Self {
        Self::at(c, c.start as usize + 1, 0)
    }

    /// From child `index`, which starts at or after `pos` (a checkpoint offset). For the
    /// records root only `index` matters.
    pub(crate) fn at(c: Container, pos: usize, index: u64) -> Self {
        ChildCursor {
            c,
            pos,
            hint: None,
            index,
        }
    }

    /// Index of the next child.
    pub(crate) fn index(&self) -> u64 {
        self.index
    }

    /// The next child, `None` after the last.
    pub(crate) fn next(&mut self, nav: &Navigator<'_>) -> Option<Item> {
        let index = self.index;
        if self.c.records {
            let child = nav.record(index)?;
            self.index += 1;
            let invalid = nav.records().is_some_and(|r| r.error_of(index).is_some());
            return Some(Item {
                child,
                index,
                invalid,
            });
        }
        let hint = self
            .hint
            .get_or_insert_with(|| nav.first_node_after(self.pos));
        let mut ends = Ends::unlimited(&[]);
        let (child, next) = nav.child_at(&self.c, self.pos, Some(hint), &mut ends)?;
        self.pos = next;
        self.index += 1;
        Some(Item {
            child,
            index,
            invalid: false,
        })
    }
}
