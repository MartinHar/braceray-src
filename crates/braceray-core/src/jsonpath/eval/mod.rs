//! Evaluating a query over the document and its index, without a DOM.
//!
//! The main query runs as **one document-order walk** that carries, for each value, the
//! set of query states reached there (bit `s`: the first `s` segments matched; an NFA over
//! the segments). A child's states follow from its parent's: a child segment advances
//! when one of its selectors picks the child, a descendant segment also stays. A value
//! that reaches the last state is a result. So results come out in document order,
//! each value at most once, and `..` never walks a subtree twice. Containers whose state
//! set is empty are skipped without reading them.
//!
//! The walk can be limited to a byte range ([`Unit`]): it then reads only children that
//! overlap the range and reports only values that start in it, so disjoint ranges can be
//! walked in parallel and their results concatenated.
//!
//! Filters use a small nodelist evaluator (RFC order and duplicates, which `count()`
//! needs) over the candidate's subtree.

mod filter;
mod value;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use regex::Regex;

use super::ast::{Query, Segment, Selector};
use crate::error::Error;
use crate::job::CancelToken;
use crate::nav::{Child, Container, Navigator, scan};

/// Values read between cancel checks.
const CANCEL_EVERY: u32 = 1 << 12;

/// A known position inside a container: child `idx` starts at byte `pos` (before its
/// leading whitespace, as `child_at` takes it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Seek {
    /// Offset of the container's `{` / `[`.
    pub container: u64,
    pub pos: usize,
    pub idx: u64,
}

/// A byte range of the document to evaluate: values starting in `lo..hi` are reported.
/// `seeks` (sorted by container) let the walk start mid-container instead of reading
/// every earlier child.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Unit<'s> {
    pub lo: u64,
    pub hi: u64,
    pub seeks: &'s [Seek],
}

impl Unit<'_> {
    /// The whole document.
    pub fn all() -> Unit<'static> {
        Unit {
            lo: 0,
            hi: u64::MAX,
            seeks: &[],
        }
    }

    fn seek(&self, container: u64) -> Option<Seek> {
        let i = self
            .seeks
            .binary_search_by_key(&container, |s| s.container)
            .ok()?;
        Some(self.seeks[i])
    }
}

/// Evaluation context of one worker: the navigator, the cancel token and caches.
pub(crate) struct Ctx<'a> {
    pub nav: Navigator<'a>,
    pub bytes: &'a [u8],
    cancel: &'a CancelToken,
    ticks: Cell<u32>,
    root: Option<Child>,
    /// Results of absolute queries inside filters (they don't depend on `@`).
    absolute: RefCell<HashMap<*const Query, Rc<Vec<Child>>>>,
    /// Patterns of `match()` / `search()` that came from the document.
    regexes: RefCell<HashMap<(String, bool), Option<Regex>>>,
}

impl<'a> Ctx<'a> {
    pub fn new(nav: Navigator<'a>, cancel: &'a CancelToken) -> Self {
        let bytes = nav.bytes();
        let root = nav.root();
        Ctx {
            nav,
            bytes,
            cancel,
            ticks: Cell::new(0),
            root,
            absolute: RefCell::default(),
            regexes: RefCell::default(),
        }
    }

    /// Counts one unit of work; checks the cancel token every [`CANCEL_EVERY`].
    fn tick(&self) -> Result<(), Error> {
        let t = self.ticks.get().wrapping_add(1);
        self.ticks.set(t);
        if t.is_multiple_of(CANCEL_EVERY) {
            self.cancel.check()?;
        }
        Ok(())
    }

    /// The first value `query` selects from the root, in document order. A singular query
    /// (names and indices only) is followed directly; others walk the document.
    pub fn first(&self, query: &Query) -> Result<Option<Child>, Error> {
        let Some(root) = self.root else {
            return Ok(None);
        };
        if query.is_singular() {
            return self.singular_node(query, root);
        }
        let mut first = None;
        self.walk(query, Unit::all(), &mut |c| {
            first.get_or_insert(c);
        })?;
        Ok(first)
    }

    /// Runs the main `query` over `unit`, calling `emit` for each result in document order.
    pub fn walk(
        &self,
        query: &Query,
        unit: Unit<'_>,
        emit: &mut dyn FnMut(Child),
    ) -> Result<(), Error> {
        let Some(root) = self.root else {
            return Ok(());
        };
        let n = query.segments.len();
        debug_assert!(n < 64, "the parser limits segments");
        let done = 1u64 << n;
        let owns = |c: &Child| c.value.start >= unit.lo && c.value.start < unit.hi;
        if n == 0 {
            if owns(&root) {
                emit(root);
            }
            return Ok(());
        }
        let mut stack: Vec<Frame> = Vec::new();
        if let Some(c) = self.nav.container_of(&root)
            && root.value.start < unit.hi
            && root.value.end > unit.lo
        {
            stack.push(self.frame(c, 1, unit));
        }
        let mut ends = scan::Ends::unlimited(&[]);
        while let Some(top) = stack.last_mut() {
            self.tick()?;
            let Some((child, next)) =
                self.nav
                    .child_at(&top.c, top.pos, Some(&mut top.hint), &mut ends)
            else {
                stack.pop();
                continue;
            };
            let idx = top.idx;
            top.pos = next;
            top.idx += 1;
            if child.value.start >= unit.hi {
                stack.pop();
                continue;
            }
            if child.value.end <= unit.lo {
                continue;
            }
            let (c, mask) = (top.c, top.mask);
            let mut len = top.len;
            let mut m = 0u64;
            for s in Bits(mask) {
                let seg = &query.segments[s];
                if seg.descendant {
                    m |= 1 << s;
                }
                if m & (1 << (s + 1)) == 0 && self.selects(seg, &c, &mut len, &child, idx)? {
                    m |= 1 << (s + 1);
                }
            }
            if let Some(top) = stack.last_mut() {
                top.len = len;
            }
            if m & done != 0 && owns(&child) {
                emit(child);
            }
            let rest = m & !done;
            if rest != 0
                && let Some(inner) = self.nav.container_of(&child)
            {
                stack.push(self.frame(inner, rest, unit));
            }
        }
        Ok(())
    }

    fn frame(&self, c: Container, mask: u64, unit: Unit<'_>) -> Frame {
        let (pos, idx) = match unit.seek(c.start) {
            Some(s) => (s.pos, s.idx),
            None => (c.start as usize + 1, 0),
        };
        Frame {
            c,
            pos,
            idx,
            mask,
            len: None,
            hint: self.nav.first_node_after(pos),
        }
    }

    /// Does one of `seg`'s selectors pick `child` (number `idx` of container `c`)? `len`
    /// caches the child count of `c` (read only when an index or slice needs it).
    fn selects(
        &self,
        seg: &Segment,
        c: &Container,
        len: &mut Option<u64>,
        child: &Child,
        idx: u64,
    ) -> Result<bool, Error> {
        for sel in &seg.selectors {
            let hit = match sel {
                Selector::Name(name) => child
                    .key
                    .is_some_and(|k| value::key_is(k.slice(self.bytes), &name.text)),
                Selector::Wildcard => true,
                Selector::Index(k) => {
                    child.key.is_none()
                        && if *k >= 0 {
                            idx == *k as u64
                        } else {
                            let n = *len.get_or_insert_with(|| self.nav.child_count(c));
                            n.checked_sub(k.unsigned_abs()) == Some(idx)
                        }
                }
                Selector::Slice(s) => {
                    child.key.is_none() && {
                        let n = if s.needs_len() {
                            *len.get_or_insert_with(|| self.nav.child_count(c))
                        } else {
                            u64::MAX
                        };
                        s.contains(idx, n)
                    }
                }
                Selector::Filter(e) => self.test(e, child)?,
            };
            if hit {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// A container being walked.
struct Frame {
    c: Container,
    /// Where the next child starts and its number.
    pos: usize,
    idx: u64,
    /// States that apply to this container's children.
    mask: u64,
    /// Child count, once needed.
    len: Option<u64>,
    /// Node-table hint for `child_at`.
    hint: usize,
}

/// The set bits of a mask, lowest first.
struct Bits(u64);

impl Iterator for Bits {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        if self.0 == 0 {
            return None;
        }
        let i = self.0.trailing_zeros() as usize;
        self.0 &= self.0 - 1;
        Some(i)
    }
}
