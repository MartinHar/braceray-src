//! The parsed form of a JSONPath query (RFC 9535).

use regex::Regex;

/// A query: `$` or `@` followed by segments.
#[derive(Debug, Clone)]
pub(crate) struct Query {
    /// `$…` (true) or `@…` (false, only inside filters).
    pub absolute: bool,
    pub segments: Vec<Segment>,
}

impl Query {
    /// RFC 9535 singular query: only child segments with one name or index selector.
    pub fn is_singular(&self) -> bool {
        self.segments.iter().all(|s| {
            !s.descendant && matches!(s.selectors[..], [Selector::Name(_) | Selector::Index(_)])
        })
    }
}

/// `.name`, `[…]`, `..name`, `..[…]`.
#[derive(Debug, Clone)]
pub(crate) struct Segment {
    /// A descendant segment (`..`): applies to the value and everything below it.
    pub descendant: bool,
    pub selectors: Vec<Selector>,
}

#[derive(Debug, Clone)]
pub(crate) enum Selector {
    /// Object member by (decoded) name.
    Name(Name),
    /// Every child.
    Wildcard,
    /// Array element; negative counts from the end.
    Index(i64),
    /// `start:end:step`.
    Slice(Slice),
    /// `?expr`.
    Filter(Box<Expr>),
}

/// A member name, with its bytes ready for comparing against raw keys.
#[derive(Debug, Clone)]
pub(crate) struct Name {
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Slice {
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub step: Option<i64>,
}

impl Slice {
    /// `true` if the slice's bounds depend on the array length.
    pub fn needs_len(&self) -> bool {
        let step = self.step.unwrap_or(1);
        step < 0 || self.start.is_some_and(|s| s < 0) || self.end.is_none_or(|e| e < 0)
    }

    /// Whether element `i` of an array of `len` elements is selected (RFC 9535 §2.3.4.2).
    pub fn contains(&self, i: u64, len: u64) -> bool {
        let step = self.step.unwrap_or(1);
        if step == 0 {
            return false;
        }
        let len = len.min(i64::MAX as u64) as i64;
        let i = i.min(i64::MAX as u64) as i64;
        let norm = |v: i64| if v >= 0 { v } else { len.saturating_add(v) };
        if step > 0 {
            let lower = norm(self.start.unwrap_or(0)).clamp(0, len);
            let upper = norm(self.end.unwrap_or(len)).clamp(0, len);
            i >= lower && i < upper && (i - lower) % step == 0
        } else {
            let start = self.start.map_or(len - 1, norm);
            let end = self.end.map_or(-len - 1, norm);
            let upper = start.clamp(-1, len - 1);
            let lower = end.clamp(-1, len - 1);
            // `step` is negative; `-step` can't overflow for `i64::MIN`, which the parser
            // rejects (the RFC range is ±(2^53 − 1)).
            i > lower && i <= upper && (upper - i) % (-step) == 0
        }
    }
}

/// A filter expression.
#[derive(Debug, Clone)]
pub(crate) enum Expr {
    Or(Vec<Expr>),
    And(Vec<Expr>),
    Not(Box<Expr>),
    /// A query used as a test: true if it selects at least one node.
    Exists(Query),
    /// A function with a logical result (`match`, `search`).
    Test(FnCall),
    Cmp(Box<Comparable>, CmpOp, Box<Comparable>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// One side of a comparison (value-typed).
#[derive(Debug, Clone)]
pub(crate) enum Comparable {
    Lit(Lit),
    /// A singular query.
    Query(Query),
    /// A function with a value result (`length`, `count`, `value`).
    Fn(FnCall),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Lit {
    Num(f64),
    Str(String),
    Bool(bool),
    Null,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Func {
    Length,
    Count,
    Match,
    Search,
    Value,
}

impl Func {
    pub fn from_name(name: &str) -> Option<Func> {
        Some(match name {
            "length" => Func::Length,
            "count" => Func::Count,
            "match" => Func::Match,
            "search" => Func::Search,
            "value" => Func::Value,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Func::Length => "length",
            Func::Count => "count",
            Func::Match => "match",
            Func::Search => "search",
            Func::Value => "value",
        }
    }

    /// `true` for `match` / `search` (logical result); the others give a value.
    pub fn is_logical(self) -> bool {
        matches!(self, Func::Match | Func::Search)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct FnCall {
    pub func: Func,
    pub args: Vec<Arg>,
    /// `match` / `search` with a literal pattern: compiled once (`None` inside: the
    /// pattern isn't a valid I-Regexp, so the function is always false).
    pub regex: Option<Option<Regex>>,
}

#[derive(Debug, Clone)]
pub(crate) enum Arg {
    Lit(Lit),
    Query(Query),
    Fn(FnCall),
    /// A logical expression (no RFC function takes one; kept for the error message).
    Logical,
}
