//! Numbers by value ("Numbers by value" option): an exact decimal canonical form, so
//! `1`, `1.0`, `1e0` and `10E-1` are equal without going through `f64` (which would make
//! big integers such as IDs collide).

use xxhash_rust::xxh3::xxh3_64_with_seed;

const SEED: u64 = 0x5bd1_e995_0000_0010;

/// `±0.d₁d₂…dₙ × 10^exp` with no leading or trailing zero digit; zero has no digits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Canonical {
    negative: bool,
    digits: Vec<u8>,
    exp: i64,
}

impl Canonical {
    /// Parses a JSON number token. `None` if it isn't one.
    pub(crate) fn parse(raw: &[u8]) -> Option<Self> {
        let (negative, rest) = match raw.split_first() {
            Some((b'-', rest)) => (true, rest),
            _ => (false, raw),
        };
        let int_len = rest.iter().take_while(|b| b.is_ascii_digit()).count();
        if int_len == 0 {
            return None;
        }
        let (int, mut rest) = rest.split_at(int_len);
        let mut frac: &[u8] = &[];
        if let Some((b'.', after)) = rest.split_first() {
            let n = after.iter().take_while(|b| b.is_ascii_digit()).count();
            if n == 0 {
                return None;
            }
            (frac, rest) = after.split_at(n);
        }
        let mut exp: i64 = 0;
        if let Some((b'e' | b'E', after)) = rest.split_first() {
            let (neg, digits) = match after.split_first() {
                Some((b'-', d)) => (true, d),
                Some((b'+', d)) => (false, d),
                _ => (false, after),
            };
            if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
                return None;
            }
            for &d in digits {
                exp = exp.saturating_mul(10).saturating_add(i64::from(d - b'0'));
            }
            if neg {
                exp = -exp;
            }
            rest = &[];
        }
        if !rest.is_empty() {
            return None;
        }
        let mut digits: Vec<u8> = int.iter().chain(frac).copied().collect();
        let lead = digits.iter().take_while(|&&d| d == b'0').count();
        digits.drain(..lead);
        let trail = digits.iter().rev().take_while(|&&d| d == b'0').count();
        digits.truncate(digits.len() - trail);
        if digits.is_empty() {
            return Some(Canonical {
                negative: false,
                digits,
                exp: 0,
            });
        }
        let point = int_len as i64 - lead as i64;
        Some(Canonical {
            negative,
            digits,
            exp: exp.saturating_add(point),
        })
    }

    pub(crate) fn hash(&self, seed: u64) -> u64 {
        let seed = seed ^ SEED ^ (self.exp as u64).rotate_left(1) ^ u64::from(self.negative);
        xxh3_64_with_seed(&self.digits, seed)
    }
}

#[cfg(test)]
mod tests {
    use super::Canonical;

    fn c(s: &str) -> Canonical {
        Canonical::parse(s.as_bytes()).unwrap()
    }

    #[test]
    fn equal_values_are_equal() {
        for group in [
            &["1", "1.0", "1e0", "10E-1", "0.1e1", "1.000e+0"][..],
            &["0", "-0", "0.0", "0e10", "-0.000E-3"],
            &["123456789012345678901", "1.23456789012345678901e20"],
            &["-2.5", "-25e-1", "-0.25E1"],
            &["100", "1e2", "1E+2", "0.001e5"],
        ] {
            for s in group {
                assert_eq!(c(s), c(group[0]), "{s} vs {}", group[0]);
                assert_eq!(c(s).hash(9), c(group[0]).hash(9));
            }
        }
    }

    #[test]
    fn different_values_differ() {
        let all = [
            "1",
            "-1",
            "10",
            "0.1",
            "1.5",
            "9007199254740993",
            "9007199254740992",
        ];
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(c(a), c(b), "{a} vs {b}");
            }
        }
    }

    #[test]
    fn non_numbers_are_none() {
        for s in ["", "-", "1.", ".5", "1e", "1e+", "abc", "1x", "--1", "true"] {
            assert!(Canonical::parse(s.as_bytes()).is_none(), "{s}");
        }
    }

    #[test]
    fn huge_exponents_saturate_without_panic() {
        let big = format!("1e{}", "9".repeat(40));
        assert!(Canonical::parse(big.as_bytes()).is_some());
    }
}
