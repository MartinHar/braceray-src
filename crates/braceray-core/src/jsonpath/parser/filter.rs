//! Filter expressions: `||`, `&&`, `!`, parentheses, comparisons, tests, literals and
//! function calls, with RFC 9535 well-typedness checks (§2.4.3).

use super::{PResult, Parser};
use crate::jsonpath::ast::{Arg, CmpOp, Comparable, Expr, FnCall, Func, Lit, Query};
use crate::jsonpath::iregexp;

/// What a primary (the operand of a comparison or a test) turned out to be.
enum Primary {
    Lit(Lit),
    Query(Query),
    Fn(FnCall),
}

impl Parser<'_> {
    /// `logical-or-expr`.
    pub(super) fn logical(&mut self) -> PResult<Expr> {
        let mut terms = vec![self.and()?];
        loop {
            let save = self.i;
            self.ws();
            if self.peek() == Some(b'|') && self.peek_at(1) == Some(b'|') {
                self.i += 2;
                self.ws();
                terms.push(self.and()?);
            } else {
                self.i = save;
                break;
            }
        }
        Ok(if terms.len() == 1 {
            terms.pop().unwrap_or(Expr::Or(Vec::new()))
        } else {
            Expr::Or(terms)
        })
    }

    fn and(&mut self) -> PResult<Expr> {
        let mut terms = vec![self.basic()?];
        loop {
            let save = self.i;
            self.ws();
            if self.peek() == Some(b'&') && self.peek_at(1) == Some(b'&') {
                self.i += 2;
                self.ws();
                terms.push(self.basic()?);
            } else {
                self.i = save;
                break;
            }
        }
        Ok(if terms.len() == 1 {
            terms.pop().unwrap_or(Expr::And(Vec::new()))
        } else {
            Expr::And(terms)
        })
    }

    /// `paren-expr / comparison-expr / test-expr`.
    fn basic(&mut self) -> PResult<Expr> {
        if self.eat(b'!') {
            self.ws();
            if self.peek() == Some(b'(') {
                return Ok(Expr::Not(Box::new(self.paren()?)));
            }
            let at = self.i;
            let p = self.primary()?;
            let e = self.test_of(p, at)?;
            let save = self.i;
            self.ws();
            if self.comparison_op().is_some() {
                self.i = save;
                return self.fail("Put the comparison in parentheses to negate it: !(… == …)");
            }
            self.i = save;
            return Ok(Expr::Not(Box::new(e)));
        }
        if self.peek() == Some(b'(') {
            return self.paren();
        }
        let at = self.i;
        let left = self.primary()?;
        let save = self.i;
        self.ws();
        let Some(op) = self.comparison_op() else {
            self.i = save;
            return self.test_of(left, at);
        };
        let left = self.comparable(left, at)?;
        self.ws();
        let at = self.i;
        let right = self.primary()?;
        let right = self.comparable(right, at)?;
        Ok(Expr::Cmp(Box::new(left), op, Box::new(right)))
    }

    fn paren(&mut self) -> PResult<Expr> {
        self.i += 1; // '('
        self.enter()?;
        self.ws();
        let e = self.logical()?;
        self.ws();
        self.expect(b')', "')'")?;
        self.leave();
        Ok(e)
    }

    /// Reads a comparison operator if one is at the cursor.
    fn comparison_op(&mut self) -> Option<CmpOp> {
        let two = (self.peek(), self.peek_at(1));
        let (op, len) = match two {
            (Some(b'='), Some(b'=')) => (CmpOp::Eq, 2),
            (Some(b'!'), Some(b'=')) => (CmpOp::Ne, 2),
            (Some(b'<'), Some(b'=')) => (CmpOp::Le, 2),
            (Some(b'>'), Some(b'=')) => (CmpOp::Ge, 2),
            (Some(b'<'), _) => (CmpOp::Lt, 1),
            (Some(b'>'), _) => (CmpOp::Gt, 1),
            _ => return None,
        };
        self.i += len;
        Some(op)
    }

    /// A literal, a query or a function call.
    fn primary(&mut self) -> PResult<Primary> {
        match self.peek() {
            Some(b'@' | b'$') => {
                let absolute = self.peek() == Some(b'$');
                self.i += 1;
                let segments = self.segments()?;
                Ok(Primary::Query(Query { absolute, segments }))
            }
            Some(b'\'' | b'"') => Ok(Primary::Lit(Lit::Str(self.string()?))),
            Some(b'-' | b'0'..=b'9') => Ok(Primary::Lit(self.number()?)),
            Some(b'a'..=b'z') => {
                let start = self.i;
                while matches!(self.peek(), Some(b'a'..=b'z' | b'0'..=b'9' | b'_')) {
                    self.i += 1;
                }
                let name = &self.s[start..self.i];
                if self.peek() == Some(b'(') {
                    let Some(func) = Func::from_name(name) else {
                        self.i = start;
                        return self.fail(format!(
                            "Unknown function '{name}' (use length, count, match, search or value)"
                        ));
                    };
                    return self.call(func, start).map(Primary::Fn);
                }
                match name {
                    "true" => Ok(Primary::Lit(Lit::Bool(true))),
                    "false" => Ok(Primary::Lit(Lit::Bool(false))),
                    "null" => Ok(Primary::Lit(Lit::Null)),
                    _ if Func::from_name(name).is_some() => {
                        self.fail(format!("Expected '(' right after {name}"))
                    }
                    _ => {
                        self.i = start;
                        self.fail(format!("Unknown name '{name}' (did you mean @.{name}?)"))
                    }
                }
            }
            _ => self.expected("a query (@… or $…), a literal or a function"),
        }
    }

    /// `name(args)` (the cursor is on `(`); checks the argument count and types.
    fn call(&mut self, func: Func, start: usize) -> PResult<FnCall> {
        self.i += 1; // '('
        self.enter()?;
        self.ws();
        let mut args = Vec::new();
        if !self.eat(b')') {
            loop {
                let at = self.i;
                args.push((self.arg()?, at));
                self.ws();
                if self.eat(b',') {
                    self.ws();
                    continue;
                }
                self.expect(b')', "',' or ')'")?;
                break;
            }
        }
        self.leave();
        let want = if matches!(func, Func::Match | Func::Search) {
            2
        } else {
            1
        };
        if args.len() != want {
            self.i = start;
            let s = if want == 1 { "" } else { "s" };
            return self.fail(format!(
                "{}() takes {want} argument{s}, not {}",
                func.name(),
                args.len()
            ));
        }
        for (arg, at) in &args {
            let ok = match func {
                Func::Count | Func::Value => matches!(arg, Arg::Query(_)),
                Func::Length | Func::Match | Func::Search => is_value_arg(arg),
            };
            if !ok {
                self.i = *at;
                return self.fail(match func {
                    Func::Count | Func::Value => {
                        format!(
                            "{}() takes a query, like {}(@.items[*])",
                            func.name(),
                            func.name()
                        )
                    }
                    _ => format!(
                        "{}() takes a value: a literal, a single-value query like @.name, \
                         or length / count / value",
                        func.name()
                    ),
                });
            }
        }
        let regex = match (func, args.get(1)) {
            (Func::Match | Func::Search, Some((Arg::Lit(Lit::Str(p)), _))) => {
                Some(iregexp::compile(p, func == Func::Match))
            }
            _ => None,
        };
        Ok(FnCall {
            func,
            args: args.into_iter().map(|(a, _)| a).collect(),
            regex,
        })
    }

    /// A function argument: a literal, a query, a function call or a logical expression.
    fn arg(&mut self) -> PResult<Arg> {
        let start = self.i;
        if !matches!(self.peek(), Some(b'(' | b'!')) {
            let p = self.primary()?;
            let save = self.i;
            self.ws();
            if matches!(self.peek(), Some(b',' | b')')) {
                self.i = save;
                return Ok(match p {
                    Primary::Lit(l) => Arg::Lit(l),
                    Primary::Query(q) => Arg::Query(q),
                    Primary::Fn(f) => Arg::Fn(f),
                });
            }
            self.i = start;
        }
        self.logical()?;
        Ok(Arg::Logical)
    }

    /// A primary used as a test expression.
    fn test_of(&mut self, p: Primary, at: usize) -> PResult<Expr> {
        match p {
            Primary::Query(q) => Ok(Expr::Exists(q)),
            Primary::Fn(f) if f.func.is_logical() => Ok(Expr::Test(f)),
            Primary::Fn(f) => {
                self.i = at;
                self.fail(format!(
                    "{}() gives a value; compare it, like {}(…) > 1",
                    f.func.name(),
                    f.func.name()
                ))
            }
            Primary::Lit(_) => {
                self.i = at;
                self.fail("A literal alone isn't a test; compare it, like @.a == 1")
            }
        }
    }

    /// A primary used as one side of a comparison.
    fn comparable(&mut self, p: Primary, at: usize) -> PResult<Comparable> {
        match p {
            Primary::Lit(l) => Ok(Comparable::Lit(l)),
            Primary::Query(q) if q.is_singular() => Ok(Comparable::Query(q)),
            Primary::Query(_) => {
                self.i = at;
                self.fail(
                    "Only a single-value query (like @.price or @[0]) can be compared; \
                     wildcards, slices, filters and '..' select many",
                )
            }
            Primary::Fn(f) if !f.func.is_logical() => Ok(Comparable::Fn(f)),
            Primary::Fn(f) => {
                self.i = at;
                self.fail(format!(
                    "{}() gives true or false; use it without a comparison",
                    f.func.name()
                ))
            }
        }
    }
}

/// An argument of value type: a literal, a singular query or a value function.
fn is_value_arg(arg: &Arg) -> bool {
    match arg {
        Arg::Lit(_) => true,
        Arg::Query(q) => q.is_singular(),
        Arg::Fn(f) => !f.func.is_logical(),
        Arg::Logical => false,
    }
}
