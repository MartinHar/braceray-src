//! The top-down walk over two documents (explicit stack, no recursion). Visitors receive
//! the differences and, for exports, the containers walked into.

use super::arrays::{self, NONE, Pair};
use super::cursor::{ChildCursor, Item};
use super::hash::{Hasher, Hashes};
use super::{ArrayMode, DiffCounts, DiffEntry, DiffKind, DiffOptions, LCS_LIMIT};
use crate::error::Error;
use crate::index::ContainerKind;
use crate::job::{CancelToken, Progress};
use crate::nav::{Child, Container, Navigator, Span, ValueKind};

/// Pairs between two cancel checks.
const CANCEL_EVERY: u32 = 1 << 12;

/// Where a pair is, relative to the container walked into last.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Seg {
    /// The root values.
    Root,
    /// An object member: its key in A and / or B (raw, with quotes).
    Key {
        left: Option<Span>,
        right: Option<Span>,
    },
    /// An array element: its index in A and / or B.
    Index {
        left: Option<u64>,
        right: Option<u64>,
    },
    /// The container walked into last (for [`DiffKind::Reordered`]).
    Here,
}

/// Receives the walk.
pub(crate) trait Visitor {
    /// Walks into two containers of the same kind that differ. `order_kept`: the paired
    /// elements are in the same order in both (always for objects and index pairing).
    fn enter(&mut self, seg: &Seg, l: &Child, r: &Child, order_kept: bool) -> Result<(), Error>;
    /// Leaves the container entered last.
    fn leave(&mut self) -> Result<(), Error>;
    /// One difference.
    fn entry(
        &mut self,
        seg: &Seg,
        kind: DiffKind,
        l: Option<&Child>,
        r: Option<&Child>,
    ) -> Result<(), Error>;
}

/// Collects entries (up to a cap) and exact counts.
pub(crate) struct Collect {
    pub entries: Vec<DiffEntry>,
    pub counts: DiffCounts,
    pub capped: bool,
    max: usize,
}

impl Collect {
    pub(crate) fn new(max: usize) -> Self {
        Collect {
            entries: Vec::new(),
            counts: DiffCounts::default(),
            capped: false,
            max,
        }
    }
}

impl Visitor for Collect {
    fn enter(&mut self, _: &Seg, _: &Child, _: &Child, _: bool) -> Result<(), Error> {
        Ok(())
    }

    fn leave(&mut self) -> Result<(), Error> {
        Ok(())
    }

    fn entry(
        &mut self,
        _: &Seg,
        kind: DiffKind,
        l: Option<&Child>,
        r: Option<&Child>,
    ) -> Result<(), Error> {
        self.counts.add(kind);
        if self.entries.len() < self.max {
            self.entries.push(DiffEntry {
                kind,
                left: l.map(|c| c.value),
                right: r.map(|c| c.value),
            });
        } else {
            self.capped = true;
        }
        Ok(())
    }
}

/// An array element kept for pairing (smaller than [`Item`]).
#[derive(Debug, Clone, Copy)]
struct Elem {
    value: Span,
    kind: ValueKind,
    invalid: bool,
}

enum Pairs {
    Stream {
        l: ChildCursor,
        r: ChildCursor,
    },
    Members {
        l: Vec<Item>,
        r: Vec<Item>,
        order: Vec<Pair>,
        pos: usize,
    },
    Elements {
        l: Vec<Elem>,
        r: Vec<Elem>,
        order: Vec<Pair>,
        pos: usize,
    },
}

type Next = (Seg, Option<Item>, Option<Item>);

impl Pairs {
    fn next(&mut self, a: &Navigator<'_>, b: &Navigator<'_>) -> Option<Next> {
        match self {
            Pairs::Stream { l, r } => {
                let (li, ri) = (l.next(a), r.next(b));
                if li.is_none() && ri.is_none() {
                    return None;
                }
                let seg = Seg::Index {
                    left: li.map(|i| i.index),
                    right: ri.map(|i| i.index),
                };
                Some((seg, li, ri))
            }
            Pairs::Members { l, r, order, pos } => {
                let &(i, j) = order.get(*pos)?;
                *pos += 1;
                let li = (i != NONE).then(|| l[i as usize]);
                let ri = (j != NONE).then(|| r[j as usize]);
                let seg = Seg::Key {
                    left: li.and_then(|x| x.child.key),
                    right: ri.and_then(|x| x.child.key),
                };
                Some((seg, li, ri))
            }
            Pairs::Elements { l, r, order, pos } => {
                let &(i, j) = order.get(*pos)?;
                *pos += 1;
                let item = |v: &[Elem], k: u32| {
                    (k != NONE).then(|| {
                        let e = v[k as usize];
                        Item {
                            child: Child {
                                key: None,
                                value: e.value,
                                kind: e.kind,
                            },
                            index: u64::from(k),
                            invalid: e.invalid,
                        }
                    })
                };
                let (li, ri) = (item(l, i), item(r, j));
                let seg = Seg::Index {
                    left: li.map(|x| x.index),
                    right: ri.map(|x| x.index),
                };
                Some((seg, li, ri))
            }
        }
    }
}

struct Walker<'w, 'n> {
    a: &'w Navigator<'n>,
    b: &'w Navigator<'n>,
    hashes: &'w (Hashes, Hashes),
    hasher: Hasher,
    options: &'w DiffOptions,
    cancel: &'w CancelToken,
    lcs_fallbacks: u64,
}

/// Walks the differences of `a` and `b` into `v`. Returns the number of arrays compared
/// by index because they were longer than [`LCS_LIMIT`] in LCS mode.
pub(crate) fn walk(
    a: &Navigator<'_>,
    b: &Navigator<'_>,
    hashes: &(Hashes, Hashes),
    options: &DiffOptions,
    v: &mut impl Visitor,
    cancel: &CancelToken,
    progress: Option<&Progress>,
) -> Result<u64, Error> {
    let (Some(ra), Some(rb)) = (a.root(), b.root()) else {
        return Ok(0);
    };
    if hashes.0.root == hashes.1.root && same_kind(ra.kind, rb.kind) {
        return Ok(0);
    }
    let mut w = Walker {
        a,
        b,
        hashes,
        hasher: super::hasher(options),
        options,
        cancel,
        lcs_fallbacks: 0,
    };
    let item = |child| Item {
        child,
        index: 0,
        invalid: false,
    };
    let mut stack: Vec<Pairs> = Vec::new();
    w.pair(
        &Seg::Root,
        Some(item(ra)),
        Some(item(rb)),
        true,
        &mut stack,
        v,
    )?;
    let mut n = 0u32;
    while let Some(top) = stack.last_mut() {
        n = n.wrapping_add(1);
        if n.is_multiple_of(CANCEL_EVERY) {
            cancel.check()?;
        }
        match top.next(a, b) {
            None => {
                stack.pop();
                v.leave()?;
            }
            Some((seg, li, ri)) => {
                if stack.len() == 1
                    && let Some(p) = progress
                {
                    let span = li
                        .or(ri)
                        .map_or(0, |i| i.child.value.end - i.child.value.start);
                    p.add(span);
                }
                w.pair(&seg, li, ri, false, &mut stack, v)?;
            }
        }
    }
    Ok(w.lcs_fallbacks)
}

/// Records and arrays are the same type for comparisons.
fn norm(k: ValueKind) -> ValueKind {
    if k == ValueKind::Records {
        ValueKind::Array
    } else {
        k
    }
}

fn same_kind(a: ValueKind, b: ValueKind) -> bool {
    norm(a) == norm(b)
}

fn container(nav: &Navigator<'_>, child: &Child) -> Option<Container> {
    if child.kind == ValueKind::Records {
        nav.root_container()
    } else {
        nav.container_of(child)
    }
}

impl Walker<'_, '_> {
    #[allow(clippy::too_many_arguments)]
    fn pair(
        &mut self,
        seg: &Seg,
        l: Option<Item>,
        r: Option<Item>,
        known_different: bool,
        stack: &mut Vec<Pairs>,
        v: &mut impl Visitor,
    ) -> Result<(), Error> {
        let (l, r) = match (l, r) {
            (None, None) => return Ok(()),
            (Some(l), None) => return v.entry(seg, DiffKind::Removed, Some(&l.child), None),
            (None, Some(r)) => return v.entry(seg, DiffKind::Added, None, Some(&r.child)),
            (Some(l), Some(r)) => (l, r),
        };
        let (lc, rc) = (&l.child, &r.child);
        let (ls, rs) = (
            lc.value.slice(self.a.bytes()),
            rc.value.slice(self.b.bytes()),
        );
        if l.invalid || r.invalid {
            if !(l.invalid && r.invalid && ls == rs) {
                v.entry(seg, DiffKind::Changed, Some(lc), Some(rc))?;
            }
            return Ok(());
        }
        let (kl, kr) = (norm(lc.kind), norm(rc.kind));
        if kl != kr {
            return v.entry(seg, DiffKind::TypeChanged, Some(lc), Some(rc));
        }
        if !matches!(kl, ValueKind::Object | ValueKind::Array) {
            if !self.hasher.scalar_eq(ls, rs) {
                v.entry(seg, DiffKind::Changed, Some(lc), Some(rc))?;
            }
            return Ok(());
        }
        if !known_different
            && self.hashes.0.of(self.a, &self.hasher, lc)
                == self.hashes.1.of(self.b, &self.hasher, rc)
        {
            return Ok(());
        }
        let (Some(cl), Some(cr)) = (container(self.a, lc), container(self.b, rc)) else {
            return v.entry(seg, DiffKind::Changed, Some(lc), Some(rc));
        };
        let (pairs, order_kept, reordered) = self.frame(&cl, &cr)?;
        v.enter(seg, lc, rc, order_kept)?;
        if reordered {
            v.entry(&Seg::Here, DiffKind::Reordered, Some(lc), Some(rc))?;
        }
        stack.push(pairs);
        Ok(())
    }

    /// How the children of two containers pair: `(pairs, order kept, reordered object)`.
    fn frame(&mut self, l: &Container, r: &Container) -> Result<(Pairs, bool, bool), Error> {
        let (a, b) = (self.a, self.b);
        let object = l.kind == ContainerKind::Object && !l.records;
        if object {
            let li = self.collect(a, *l)?;
            let ri = self.collect(b, *r)?;
            let kl: Vec<Option<&[u8]>> = li
                .iter()
                .map(|it| it.child.key.map(|k| k.slice(a.bytes())))
                .collect();
            let kr: Vec<Option<&[u8]>> = ri
                .iter()
                .map(|it| it.child.key.map(|k| k.slice(b.bytes())))
                .collect();
            let (order, kept) = arrays::match_keys(&kl, &kr);
            let reordered = !self.options.ignore_key_order && !kept;
            let pairs = Pairs::Members {
                l: li,
                r: ri,
                order,
                pos: 0,
            };
            return Ok((pairs, true, reordered));
        }
        let stream = || Pairs::Stream {
            l: ChildCursor::new(*l),
            r: ChildCursor::new(*r),
        };
        match &self.options.arrays {
            ArrayMode::Index => Ok((stream(), true, false)),
            ArrayMode::Key(field) => {
                let (el, er) = (self.elements(a, *l)?, self.elements(b, *r)?);
                let kl = self.keys(a, &el, field.as_bytes(), true);
                let kr = self.keys(b, &er, field.as_bytes(), false);
                if kl.iter().chain(&kr).all(Option::is_none) {
                    return Ok((stream(), true, false));
                }
                let (order, kept) = arrays::match_keys(&kl, &kr);
                Ok((elements(el, er, order), kept, false))
            }
            ArrayMode::Lcs => {
                if a.child_count(l) > LCS_LIMIT || b.child_count(r) > LCS_LIMIT {
                    self.lcs_fallbacks += 1;
                    return Ok((stream(), true, false));
                }
                let (el, er) = (self.elements(a, *l)?, self.elements(b, *r)?);
                let hl = self.element_hashes(a, &el, true);
                let hr = self.element_hashes(b, &er, false);
                let order = arrays::lcs(&hl, &hr);
                Ok((elements(el, er, order), true, false))
            }
        }
    }

    fn collect(&self, nav: &Navigator<'_>, c: Container) -> Result<Vec<Item>, Error> {
        let mut cur = ChildCursor::new(c);
        let mut out = Vec::new();
        while let Some(item) = cur.next(nav) {
            if out.len().is_multiple_of(1 << 16) {
                self.cancel.check()?;
            }
            out.push(item);
        }
        Ok(out)
    }

    fn elements(&self, nav: &Navigator<'_>, c: Container) -> Result<Vec<Elem>, Error> {
        let mut cur = ChildCursor::new(c);
        let mut out = Vec::new();
        while let Some(item) = cur.next(nav) {
            if out.len().is_multiple_of(1 << 16) {
                self.cancel.check()?;
            }
            if out.len() >= NONE as usize - 1 {
                return Err(Error::FileTooLarge);
            }
            out.push(Elem {
                value: item.child.value,
                kind: item.child.kind,
                invalid: item.invalid,
            });
        }
        Ok(out)
    }

    fn value_hash(&self, left: bool, child: &Child) -> u64 {
        let (nav, hashes) = if left {
            (self.a, &self.hashes.0)
        } else {
            (self.b, &self.hashes.1)
        };
        match child.kind {
            ValueKind::Object | ValueKind::Array => hashes.of(nav, &self.hasher, child),
            _ => self.hasher.scalar(child.value.slice(nav.bytes())),
        }
    }

    fn element_hashes(&self, nav: &Navigator<'_>, el: &[Elem], left: bool) -> Vec<u64> {
        el.iter()
            .map(|e| {
                if e.invalid {
                    self.hasher.invalid(e.value.slice(nav.bytes()))
                } else {
                    let child = Child {
                        key: None,
                        value: e.value,
                        kind: e.kind,
                    };
                    self.value_hash(left, &child)
                }
            })
            .collect()
    }

    /// The hash of each element's `field` value (`None`: not an object, or no such field).
    fn keys(&self, nav: &Navigator<'_>, el: &[Elem], field: &[u8], left: bool) -> Vec<Option<u64>> {
        el.iter()
            .map(|e| {
                if e.invalid || e.kind != ValueKind::Object {
                    return None;
                }
                let obj = Child {
                    key: None,
                    value: e.value,
                    kind: e.kind,
                };
                let mut cur = ChildCursor::new(nav.container_of(&obj)?);
                while let Some(m) = cur.next(nav) {
                    let k = m.child.key.map(|k| k.slice(nav.bytes()))?;
                    if crate::path::strip_quotes(k) == field {
                        return Some(self.value_hash(left, &m.child));
                    }
                }
                None
            })
            .collect()
    }
}

fn elements(l: Vec<Elem>, r: Vec<Elem>, order: Vec<Pair>) -> Pairs {
    Pairs::Elements {
        l,
        r,
        order,
        pos: 0,
    }
}
