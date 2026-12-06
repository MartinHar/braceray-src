//! Pairing children: by key (object members, or array elements by a key field) and by a
//! longest common subsequence of element hashes.

use std::collections::HashMap;
use std::hash::Hash;

/// No child on this side.
pub(crate) const NONE: u32 = u32::MAX;

/// `(index in A, index in B)`; [`NONE`] on the side that lacks the child.
pub(crate) type Pair = (u32, u32);

/// Most cells of the dynamic-programming LCS table for a region without unique anchors.
const DP_MAX: usize = 1 << 20;

/// Pairs children with equal keys (duplicates pair in order); children without a key
/// pair in order among themselves. Output: A's children in order (paired or not), then
/// B's unpaired ones in order. The flag is `true` when the paired B children keep A's
/// order.
pub(crate) fn match_keys<K: Hash + Eq>(kl: &[Option<K>], kr: &[Option<K>]) -> (Vec<Pair>, bool) {
    // First unused B index per key, and a chain to the next B child with the same key.
    let mut head: HashMap<&K, u32> = HashMap::with_capacity(kr.len());
    let mut next = vec![NONE; kr.len()];
    for (j, k) in kr.iter().enumerate().rev() {
        if let Some(k) = k {
            next[j] = head.insert(k, j as u32).unwrap_or(NONE);
        }
    }
    let mut keyless = kr
        .iter()
        .enumerate()
        .filter(|(_, k)| k.is_none())
        .map(|(j, _)| j as u32);
    let mut used = vec![false; kr.len()];
    let mut out = Vec::with_capacity(kl.len().max(kr.len()));
    let mut kept = true;
    let mut last: Option<u32> = None;
    for (i, k) in kl.iter().enumerate() {
        let m = match k {
            Some(k) => match head.get_mut(k) {
                Some(h) if *h != NONE => {
                    let j = *h;
                    *h = next[j as usize];
                    j
                }
                _ => NONE,
            },
            None => keyless.next().unwrap_or(NONE),
        };
        if m != NONE {
            used[m as usize] = true;
            if last.is_some_and(|p| m < p) {
                kept = false;
            }
            last = Some(m);
        }
        out.push((i as u32, m));
    }
    out.extend(
        used.iter()
            .enumerate()
            .filter(|(_, u)| !**u)
            .map(|(j, _)| (NONE, j as u32)),
    );
    (out, kept)
}

/// Pairs elements along a longest common subsequence of their hashes: common prefix and
/// suffix, then an exact dynamic-programming table when the rest has at most [`DP_MAX`]
/// cells, else elements unique on both sides as anchors (patience style) and the same
/// again between them. Between two matches, the remaining
/// elements pair by position (so an edited element shows as changed, not as removed and
/// added), and the rest are removed / added. The output keeps the order of both sides.
pub(crate) fn lcs(a: &[u64], b: &[u64]) -> Vec<Pair> {
    let mut matches: Vec<(usize, usize)> = Vec::new();
    let mut regions = vec![(0, a.len(), 0, b.len())];
    while let Some((mut a0, mut a1, mut b0, mut b1)) = regions.pop() {
        while a0 < a1 && b0 < b1 && a[a0] == b[b0] {
            matches.push((a0, b0));
            a0 += 1;
            b0 += 1;
        }
        while a0 < a1 && b0 < b1 && a[a1 - 1] == b[b1 - 1] {
            a1 -= 1;
            b1 -= 1;
            matches.push((a1, b1));
        }
        if a0 == a1 || b0 == b1 {
            continue;
        }
        if (a1 - a0).saturating_mul(b1 - b0) <= DP_MAX {
            // Small enough for the exact answer.
            matches.extend(
                dp_lcs(&a[a0..a1], &b[b0..b1])
                    .into_iter()
                    .map(|(i, j)| (a0 + i, b0 + j)),
            );
            continue;
        }
        // Big: anchor on elements unique on both sides (not always optimal, but linear).
        let anchors = unique_anchors(a, b, a0..a1, b0..b1);
        if !anchors.is_empty() {
            let (mut pa, mut pb) = (a0, b0);
            for (ia, ib) in anchors {
                matches.push((ia, ib));
                regions.push((pa, ia, pb, ib));
                (pa, pb) = (ia + 1, ib + 1);
            }
            regions.push((pa, a1, pb, b1));
        }
    }
    matches.sort_unstable();
    let mut out = Vec::with_capacity(a.len().max(b.len()));
    let (mut i, mut j) = (0, 0);
    for (ma, mb) in matches {
        gap(i..ma, j..mb, &mut out);
        out.push((ma as u32, mb as u32));
        (i, j) = (ma + 1, mb + 1);
    }
    gap(i..a.len(), j..b.len(), &mut out);
    out
}

fn gap(ra: std::ops::Range<usize>, rb: std::ops::Range<usize>, out: &mut Vec<Pair>) {
    let n = ra.len().min(rb.len());
    for k in 0..n {
        out.push(((ra.start + k) as u32, (rb.start + k) as u32));
    }
    out.extend((ra.start + n..ra.end).map(|i| (i as u32, NONE)));
    out.extend((rb.start + n..rb.end).map(|j| (NONE, j as u32)));
}

/// Elements that occur exactly once in both ranges, longest chain increasing on both
/// sides.
fn unique_anchors(
    a: &[u64],
    b: &[u64],
    ra: std::ops::Range<usize>,
    rb: std::ops::Range<usize>,
) -> Vec<(usize, usize)> {
    // hash → (count in A, count in B, position in A, position in B)
    let mut seen: HashMap<u64, (u32, u32, usize, usize)> = HashMap::new();
    for i in ra {
        let e = seen.entry(a[i]).or_insert((0, 0, 0, 0));
        e.0 += 1;
        e.2 = i;
    }
    for j in rb {
        if let Some(e) = seen.get_mut(&b[j]) {
            e.1 += 1;
            e.3 = j;
        }
    }
    let mut cands: Vec<(usize, usize)> = seen
        .values()
        .filter(|e| e.0 == 1 && e.1 == 1)
        .map(|e| (e.2, e.3))
        .collect();
    cands.sort_unstable();
    longest_increasing(&cands)
}

/// Longest subsequence of `cands` (sorted by `.0`) that is strictly increasing in `.1`.
fn longest_increasing(cands: &[(usize, usize)]) -> Vec<(usize, usize)> {
    // tails[k] = index into cands of the smallest tail of an increasing run of length k+1.
    let mut tails: Vec<usize> = Vec::new();
    let mut prev = vec![usize::MAX; cands.len()];
    for (i, &(_, b)) in cands.iter().enumerate() {
        let k = tails.partition_point(|&t| cands[t].1 < b);
        if k > 0 {
            prev[i] = tails[k - 1];
        }
        if k == tails.len() {
            tails.push(i);
        } else {
            tails[k] = i;
        }
    }
    let mut out = Vec::with_capacity(tails.len());
    let mut cur = tails.last().copied().unwrap_or(usize::MAX);
    while cur != usize::MAX {
        out.push(cands[cur]);
        cur = prev[cur];
    }
    out.reverse();
    out
}

/// Classic O(n·m) LCS (callers keep n·m ≤ [`DP_MAX`]).
fn dp_lcs(a: &[u64], b: &[u64]) -> Vec<(usize, usize)> {
    let (n, m) = (a.len(), b.len());
    let w = m + 1;
    let mut t = vec![0u32; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            t[i * w + j] = if a[i] == b[j] {
                t[(i + 1) * w + j + 1] + 1
            } else {
                t[(i + 1) * w + j].max(t[i * w + j + 1])
            };
        }
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            out.push((i, j));
            i += 1;
            j += 1;
        } else if t[(i + 1) * w + j] >= t[i * w + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matched(p: &[Pair], a: &[u64], b: &[u64]) -> usize {
        p.iter()
            .filter(|&&(i, j)| i != NONE && j != NONE && a[i as usize] == b[j as usize])
            .count()
    }

    fn check_cover(p: &[Pair], n: usize, m: usize) {
        let mut ia: Vec<u32> = p.iter().map(|x| x.0).filter(|&i| i != NONE).collect();
        let mut ib: Vec<u32> = p.iter().map(|x| x.1).filter(|&j| j != NONE).collect();
        assert!(ia.windows(2).all(|w| w[0] < w[1]), "A order");
        assert!(ib.windows(2).all(|w| w[0] < w[1]), "B order");
        ia.dedup();
        ib.dedup();
        assert_eq!(ia.len(), n);
        assert_eq!(ib.len(), m);
    }

    #[test]
    fn lcs_finds_insertions_in_the_middle() {
        let a = [1, 2, 3, 4, 5];
        let b = [1, 2, 9, 3, 4, 5];
        let p = lcs(&a, &b);
        check_cover(&p, 5, 6);
        assert_eq!(matched(&p, &a, &b), 5);
        assert!(p.contains(&(NONE, 2)));
    }

    #[test]
    fn lcs_pairs_edited_elements_by_position() {
        let a = [1, 2, 3];
        let b = [1, 7, 3];
        assert_eq!(lcs(&a, &b), [(0, 0), (1, 1), (2, 2)]);
    }

    #[test]
    fn lcs_handles_repeats_without_anchors() {
        let a = [5, 5, 5, 6, 5];
        let b = [5, 6, 5, 5];
        let p = lcs(&a, &b);
        check_cover(&p, 5, 4);
        // [5, 5, 5] or [5, 6, 5]: nothing longer is common.
        assert_eq!(matched(&p, &a, &b), 3);
    }

    #[test]
    fn lcs_is_optimal_on_small_random_inputs() {
        let mut seed = 7u64;
        let mut rnd = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        for _ in 0..300 {
            let a: Vec<u64> = (0..rnd(12)).map(|_| rnd(4)).collect();
            let b: Vec<u64> = (0..rnd(12)).map(|_| rnd(4)).collect();
            let p = lcs(&a, &b);
            check_cover(&p, a.len(), b.len());
            assert_eq!(matched(&p, &a, &b), dp_lcs(&a, &b).len(), "{a:?} {b:?}");
        }
    }

    #[test]
    fn keys_pair_duplicates_in_order_and_report_order() {
        let kl = [Some(1), Some(2), Some(2), None];
        let kr = [Some(2), Some(1), Some(3), Some(2), None];
        let (p, kept) = match_keys(&kl, &kr);
        assert_eq!(p, [(0, 1), (1, 0), (2, 3), (3, 4), (NONE, 2)]);
        assert!(!kept);
        let (_, kept) = match_keys(&[Some(1), Some(2)], &[Some(1), Some(3), Some(2)]);
        assert!(kept);
    }

    #[test]
    fn many_duplicate_keys_stay_linear() {
        let kl = vec![Some(0u64); 200_000];
        let kr = vec![Some(0u64); 200_000];
        let (p, kept) = match_keys(&kl, &kr);
        assert!(kept);
        assert!(
            p.iter()
                .enumerate()
                .all(|(i, &(a, b))| a as usize == i && b as usize == i)
        );
    }
}
