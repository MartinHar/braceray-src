//! Filter expressions and the nodelist evaluator for the queries inside them.

use std::rc::Rc;

use super::Ctx;
use super::value::{Val, key_is};
use crate::error::Error;
use crate::jsonpath::ast::{Arg, Comparable, Expr, FnCall, Func, Query, Selector};
use crate::jsonpath::iregexp;
use crate::nav::{CHECKPOINT_EVERY, Child, ValueKind, scan};

impl Ctx<'_> {
    /// Evaluates a filter with `@` = `cur`.
    pub(crate) fn test(&self, e: &Expr, cur: &Child) -> Result<bool, Error> {
        Ok(match e {
            Expr::Or(terms) => {
                for t in terms {
                    if self.test(t, cur)? {
                        return Ok(true);
                    }
                }
                false
            }
            Expr::And(terms) => {
                for t in terms {
                    if !self.test(t, cur)? {
                        return Ok(false);
                    }
                }
                true
            }
            Expr::Not(inner) => !self.test(inner, cur)?,
            Expr::Exists(q) if q.is_singular() && !q.absolute => {
                self.singular_node(q, *cur)?.is_some()
            }
            Expr::Exists(q) => !self.nodes(q, cur, 1)?.is_empty(),
            Expr::Test(f) => self.logical_fn(f, cur)?,
            Expr::Cmp(a, op, b) => {
                let a = self.comparable(a, cur)?;
                let b = self.comparable(b, cur)?;
                self.compare(&a, *op, &b)
            }
        })
    }

    fn comparable<'q>(&self, c: &'q Comparable, cur: &Child) -> Result<Val<'q>, Error> {
        match c {
            Comparable::Lit(l) => Ok(Val::lit(l)),
            Comparable::Query(q) => self.singular(q, cur),
            Comparable::Fn(f) => self.value_fn(f, cur),
        }
    }

    /// The value of a singular query (its first node), or Nothing.
    fn singular(&self, q: &Query, cur: &Child) -> Result<Val<'static>, Error> {
        let start = if q.absolute {
            match self.root.get() {
                Some(r) => r,
                None => return Ok(Val::Nothing),
            }
        } else {
            *cur
        };
        Ok(self
            .singular_node(q, start)?
            .map_or(Val::Nothing, |c| self.node_val(c)))
    }

    /// Follows a singular query (names and indices only) from `start` by reading only
    /// the children up to each step's target: no lists, no cache. The first member
    /// with a name wins.
    pub(crate) fn singular_node(&self, q: &Query, start: Child) -> Result<Option<Child>, Error> {
        let mut node = start;
        for seg in &q.segments {
            let Some(c) = self.nav.container_of(&node) else {
                return Ok(None);
            };
            let is_array = matches!(node.kind, ValueKind::Array | ValueKind::Records);
            let sel = &seg.selectors[0];
            let target = match sel {
                Selector::Name(_) if is_array => return Ok(None),
                Selector::Index(_) if !is_array => return Ok(None),
                Selector::Index(k) if *k >= 0 => Some(*k as u64),
                Selector::Index(k) => {
                    match self.nav.child_count(&c).checked_sub(k.unsigned_abs()) {
                        Some(i) => Some(i),
                        None => return Ok(None),
                    }
                }
                _ => None,
            };
            if let Some(t) = target.filter(|&t| t >= CHECKPOINT_EVERY || c.records) {
                // Far into an array: jump there with the checkpoint table (records: the
                // record table).
                match self.nav.children(&c, t..t + 1).first() {
                    Some(&ch) => node = ch,
                    None => return Ok(None),
                }
                continue;
            }
            let mut pos = c.start as usize + 1;
            let mut hint = self.nav.first_node_after(pos);
            let mut ends = scan::Ends::unlimited(&[]);
            let mut idx = 0u64;
            let mut found = None;
            while let Some((ch, next)) = self.nav.child_at(&c, pos, Some(&mut hint), &mut ends) {
                self.tick()?;
                let hit = match (sel, target) {
                    (_, Some(t)) => idx == t,
                    (Selector::Name(name), None) => ch
                        .key
                        .is_some_and(|k| key_is(k.slice(self.bytes), &name.text)),
                    _ => false,
                };
                if hit {
                    found = Some(ch);
                    break;
                }
                idx += 1;
                pos = next;
            }
            match found {
                Some(ch) => node = ch,
                None => return Ok(None),
            }
        }
        Ok(Some(node))
    }

    fn arg_val<'q>(&self, a: &'q Arg, cur: &Child) -> Result<Val<'q>, Error> {
        match a {
            Arg::Lit(l) => Ok(Val::lit(l)),
            Arg::Query(q) => self.singular(q, cur),
            Arg::Fn(f) => self.value_fn(f, cur),
            // The parser only allows value arguments here.
            Arg::Logical => Ok(Val::Nothing),
        }
    }

    /// `length`, `count`, `value`.
    fn value_fn<'q>(&self, f: &'q FnCall, cur: &Child) -> Result<Val<'q>, Error> {
        let Some(arg) = f.args.first() else {
            return Ok(Val::Nothing);
        };
        Ok(match f.func {
            Func::Length => match self.arg_val(arg, cur)? {
                Val::Str(s) => Val::Num(s.chars().count() as f64),
                Val::Node(c) => match self.nav.container_of(&c) {
                    Some(c) => Val::Num(self.nav.child_count(&c) as f64),
                    None => Val::Nothing,
                },
                _ => Val::Nothing,
            },
            Func::Count => match arg {
                Arg::Query(q) => Val::Num(self.nodes(q, cur, usize::MAX)?.len() as f64),
                _ => Val::Nothing,
            },
            Func::Value => match arg {
                Arg::Query(q) => match self.nodes(q, cur, 2)?[..] {
                    [one] => self.node_val(one),
                    _ => Val::Nothing,
                },
                _ => Val::Nothing,
            },
            Func::Match | Func::Search => Val::Nothing,
        })
    }

    /// `match`, `search`.
    fn logical_fn(&self, f: &FnCall, cur: &Child) -> Result<bool, Error> {
        let [subject, pattern] = &f.args[..] else {
            return Ok(false);
        };
        let Val::Str(text) = self.arg_val(subject, cur)? else {
            return Ok(false);
        };
        let full = f.func == Func::Match;
        if let Some(re) = &f.regex {
            return Ok(re.as_ref().is_some_and(|re| re.is_match(&text)));
        }
        let Val::Str(p) = self.arg_val(pattern, cur)? else {
            return Ok(false);
        };
        let mut cache = self.regexes.borrow_mut();
        if cache.len() > 256 {
            cache.clear();
        }
        let re = cache
            .entry((p.into_owned(), full))
            .or_insert_with_key(|(p, full)| iregexp::compile(p, *full));
        Ok(re.as_ref().is_some_and(|re| re.is_match(&text)))
    }

    /// The nodelist of `q` with `@` = `cur` (RFC order, duplicates kept), stopping once
    /// it has `limit` nodes. Absolute queries are evaluated once and cached.
    pub(crate) fn nodes(
        &self,
        q: &Query,
        cur: &Child,
        limit: usize,
    ) -> Result<Rc<Vec<Child>>, Error> {
        if q.absolute {
            let key = q as *const Query;
            if let Some(v) = self.absolute.borrow().get(&key) {
                return Ok(Rc::clone(v));
            }
            let Some(root) = self.root.get() else {
                return Ok(Rc::default());
            };
            let v = Rc::new(self.nodelist(q, root, usize::MAX)?);
            self.absolute.borrow_mut().insert(key, Rc::clone(&v));
            return Ok(v);
        }
        Ok(Rc::new(self.nodelist(q, *cur, limit)?))
    }

    fn nodelist(&self, q: &Query, start: Child, limit: usize) -> Result<Vec<Child>, Error> {
        let mut current = vec![start];
        let last = q.segments.len().saturating_sub(1);
        for (k, seg) in q.segments.iter().enumerate() {
            let cap = if k == last { limit } else { usize::MAX };
            let mut next = Vec::new();
            'nodes: for node in &current {
                let visit = |d: Child, next: &mut Vec<Child>| -> Result<bool, Error> {
                    for sel in &seg.selectors {
                        self.select_children(sel, &d, next)?;
                        if next.len() >= cap {
                            next.truncate(cap);
                            return Ok(false);
                        }
                    }
                    Ok(true)
                };
                if seg.descendant {
                    // Descendants-or-self in document order (explicit stack).
                    let mut stack = vec![*node];
                    while let Some(d) = stack.pop() {
                        self.tick()?;
                        if !visit(d, &mut next)? {
                            break 'nodes;
                        }
                        if let Some(c) = self.nav.container_of(&d) {
                            let kids = self.nav.children(&c, 0..u64::MAX);
                            stack.extend(kids.into_iter().rev());
                        }
                    }
                } else if !visit(*node, &mut next)? {
                    break;
                }
            }
            current = next;
            if current.is_empty() {
                break;
            }
        }
        Ok(current)
    }

    /// Appends the children of `node` that `sel` picks.
    fn select_children(
        &self,
        sel: &Selector,
        node: &Child,
        out: &mut Vec<Child>,
    ) -> Result<(), Error> {
        let Some(c) = self.nav.container_of(node) else {
            return Ok(());
        };
        let is_array = node.kind == ValueKind::Array;
        match sel {
            Selector::Name(name) => {
                if !is_array {
                    for ch in self.nav.children(&c, 0..u64::MAX) {
                        self.tick()?;
                        if ch
                            .key
                            .is_some_and(|k| key_is(k.slice(self.bytes), &name.text))
                        {
                            out.push(ch);
                        }
                    }
                }
            }
            Selector::Wildcard => out.extend(self.nav.children(&c, 0..u64::MAX)),
            Selector::Index(k) => {
                if is_array {
                    let i = if *k >= 0 {
                        Some(*k as u64)
                    } else {
                        self.nav.child_count(&c).checked_sub(k.unsigned_abs())
                    };
                    if let Some(i) = i {
                        out.extend(self.nav.children(&c, i..i + 1));
                    }
                }
            }
            Selector::Slice(s) => {
                if is_array {
                    let n = self.nav.child_count(&c);
                    let kids = self.nav.children(&c, 0..n);
                    let picked = kids
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| s.contains(*i as u64, n))
                        .map(|(_, ch)| *ch);
                    if s.step.unwrap_or(1) < 0 {
                        let mut v: Vec<Child> = picked.collect();
                        v.reverse();
                        out.extend(v);
                    } else {
                        out.extend(picked);
                    }
                }
            }
            Selector::Filter(e) => {
                for ch in self.nav.children(&c, 0..u64::MAX) {
                    self.tick()?;
                    if self.test(e, &ch)? {
                        out.push(ch);
                    }
                }
            }
        }
        Ok(())
    }
}
