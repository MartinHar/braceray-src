//! Values in filter expressions: reading scalars from the document, comparisons
//! (RFC 9535 §2.3.5.2.2) and deep equality of containers without a DOM.

use std::borrow::Cow;

use super::Ctx;
use crate::jsonpath::ast::{CmpOp, Lit};
use crate::nav::{Child, ValueKind};
use crate::path::decode_key;

/// A value in a filter: a document node, a literal, a function result, or nothing.
#[derive(Debug, Clone)]
pub(crate) enum Val<'q> {
    /// An empty nodelist or a function's "Nothing".
    Nothing,
    /// An object or array in the document (compared by deep equality).
    Node(Child),
    Num(f64),
    Str(Cow<'q, str>),
    Bool(bool),
    Null,
}

impl<'q> Val<'q> {
    pub fn lit(l: &'q Lit) -> Val<'q> {
        match l {
            Lit::Num(n) => Val::Num(*n),
            Lit::Str(s) => Val::Str(Cow::Borrowed(s)),
            Lit::Bool(b) => Val::Bool(*b),
            Lit::Null => Val::Null,
        }
    }
}

/// The decoded text of a raw JSON string (quotes included); borrows when it has no escapes.
pub(crate) fn string_text(raw: &[u8]) -> Cow<'_, str> {
    let inner = crate::path::strip_quotes(raw);
    if inner.contains(&b'\\') {
        Cow::Owned(decode_key(raw))
    } else {
        String::from_utf8_lossy(inner)
    }
}

/// `true` if the raw key (quotes included) decodes to `name`.
pub(crate) fn key_is(raw: &[u8], name: &str) -> bool {
    let inner = crate::path::strip_quotes(raw);
    if inner.contains(&b'\\') {
        decode_key(raw) == name
    } else {
        inner == name.as_bytes()
    }
}

/// A number token as `f64` (`None` for malformed input).
pub(crate) fn number(raw: &[u8]) -> Option<f64> {
    std::str::from_utf8(raw).ok()?.parse().ok()
}

impl Ctx<'_> {
    /// A node as a filter value: scalars are read, containers stay nodes.
    pub(crate) fn node_val(&self, c: Child) -> Val<'static> {
        let raw = c.value.slice(self.bytes);
        match c.kind {
            ValueKind::Object | ValueKind::Array | ValueKind::Records => Val::Node(c),
            ValueKind::String => Val::Str(Cow::Owned(string_text(raw).into_owned())),
            ValueKind::Number => number(raw).map_or(Val::Nothing, Val::Num),
            ValueKind::Bool => Val::Bool(raw == b"true"),
            ValueKind::Null => Val::Null,
        }
    }

    pub(crate) fn compare(&self, a: &Val<'_>, op: CmpOp, b: &Val<'_>) -> bool {
        match op {
            CmpOp::Eq => self.equal(a, b),
            CmpOp::Ne => !self.equal(a, b),
            CmpOp::Lt => less(a, b),
            CmpOp::Le => less(a, b) || self.equal(a, b),
            CmpOp::Gt => less(b, a),
            CmpOp::Ge => less(b, a) || self.equal(a, b),
        }
    }

    fn equal(&self, a: &Val<'_>, b: &Val<'_>) -> bool {
        match (a, b) {
            (Val::Nothing, Val::Nothing) => true,
            (Val::Num(x), Val::Num(y)) => x == y,
            (Val::Str(x), Val::Str(y)) => x == y,
            (Val::Bool(x), Val::Bool(y)) => x == y,
            (Val::Null, Val::Null) => true,
            (Val::Node(x), Val::Node(y)) => self.deep_eq(*x, *y),
            _ => false,
        }
    }

    /// Structural equality of two document values: same type; numbers by value; strings
    /// decoded; arrays element by element; objects as sets of members. Uses an explicit
    /// stack (any depth).
    pub(crate) fn deep_eq(&self, a: Child, b: Child) -> bool {
        let mut stack = vec![(a, b)];
        while let Some((a, b)) = stack.pop() {
            if self.tick().is_err() {
                return false;
            }
            match (a.kind, b.kind) {
                (ValueKind::Array, ValueKind::Array) => {
                    let (Some(ca), Some(cb)) =
                        (self.nav.container_of(&a), self.nav.container_of(&b))
                    else {
                        return false;
                    };
                    let xs = self.nav.children(&ca, 0..u64::MAX);
                    let ys = self.nav.children(&cb, 0..u64::MAX);
                    if xs.len() != ys.len() {
                        return false;
                    }
                    stack.extend(xs.into_iter().zip(ys));
                }
                (ValueKind::Object, ValueKind::Object) => {
                    let (Some(ca), Some(cb)) =
                        (self.nav.container_of(&a), self.nav.container_of(&b))
                    else {
                        return false;
                    };
                    let keyed = |c| {
                        let mut v: Vec<(String, Child)> = self
                            .nav
                            .children(&c, 0..u64::MAX)
                            .into_iter()
                            .map(|ch| {
                                let k = ch.key.map(|k| decode_key(k.slice(self.bytes)));
                                (k.unwrap_or_default(), ch)
                            })
                            .collect();
                        v.sort_by(|x, y| x.0.cmp(&y.0));
                        v
                    };
                    let (xs, ys) = (keyed(ca), keyed(cb));
                    if xs.len() != ys.len() {
                        return false;
                    }
                    for ((kx, x), (ky, y)) in xs.into_iter().zip(ys) {
                        if kx != ky {
                            return false;
                        }
                        stack.push((x, y));
                    }
                }
                (ValueKind::Object | ValueKind::Array, _)
                | (_, ValueKind::Object | ValueKind::Array) => {
                    return false;
                }
                _ => {
                    if !self.equal(&self.node_val(a), &self.node_val(b)) {
                        return false;
                    }
                }
            }
        }
        true
    }
}

/// `<` per the RFC: numbers by value, strings by code point; anything else is false.
fn less(a: &Val<'_>, b: &Val<'_>) -> bool {
    match (a, b) {
        (Val::Num(x), Val::Num(y)) => x < y,
        // UTF-8 byte order is code point order.
        (Val::Str(x), Val::Str(y)) => x < y,
        _ => false,
    }
}
