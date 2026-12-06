//! Canonical subtree hashes (step 18, ADR 048): one xxh3-based hash per stored container,
//! computed bottom-up from the token stream, so whitespace never matters. Objects can
//! combine their members order-free ("Ignore key order"); numbers can be hashed by value.
//!
//! Every container is hashed by one sequential tokenizer over its bytes, except containers
//! of at least [`PAR_MIN`] bytes: their children are hashed in parallel blocks of
//! [`CHECKPOINT_EVERY`] children (nested big containers recurse up to [`PAR_DEPTH`]).

use std::sync::atomic::{AtomicU64, Ordering};

use rayon::prelude::*;
use xxhash_rust::xxh3::xxh3_64_with_seed;

use super::cursor::ChildCursor;
use super::number::Canonical;
use crate::error::Error;
use crate::index::{ContainerKind, Node};
use crate::job::{CancelToken, Progress};
use crate::nav::scan::{scalar_end, skip_ws, string_end};
use crate::nav::{CHECKPOINT_EVERY, Child, Container, Navigator, Span};
use crate::path::strip_quotes;

/// Containers at least this big are hashed in parallel blocks (tiny in unit tests, so the
/// parallel path is checked against the sequential one).
const PAR_MIN: u64 = if cfg!(test) { 256 } else { 16 << 20 };
/// Most nested levels of parallel hashing (bounds the recursion).
const PAR_DEPTH: u32 = 16;
/// Cancel / progress check interval of the tokenizer, in bytes.
const TICK: usize = 4 << 20;

const SEED_STR: u64 = 0x5bd1_e995_0000_0001;
const SEED_NUM: u64 = 0x5bd1_e995_0000_0002;
const SEED_BAD: u64 = 0x5bd1_e995_0000_0003;
const H_TRUE: u64 = 0x9e37_79b9_7f4a_7c15;
const H_FALSE: u64 = 0xc2b2_ae3d_27d4_eb4f;
const H_NULL: u64 = 0x1656_67b1_9e37_79f9;
const TAG_OBJECT: u64 = 0x27d4_eb2f_1656_67c5;
const TAG_ARRAY: u64 = 0x85eb_ca77_c2b2_ae63;

/// The murmur3 64-bit finaliser: a cheap full-avalanche mix.
pub(crate) fn fmix(mut k: u64) -> u64 {
    k ^= k >> 33;
    k = k.wrapping_mul(0xff51_afd7_ed55_8ccd);
    k ^= k >> 33;
    k = k.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    k ^ (k >> 33)
}

/// How values hash (the options that change equality).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Hasher {
    /// Objects hash their members in order (key order matters).
    pub ordered_objects: bool,
    /// `1.0`, `1` and `1e0` hash (and compare) equal.
    pub numbers_by_value: bool,
    /// Mixed into every hash. Random for each diff, so nobody can craft two different
    /// files whose subtrees collide (equal hashes skip a subtree unchecked).
    pub seed: u64,
}

/// A fresh random seed (std's randomly keyed `RandomState`, plus the clock).
pub(crate) fn random_seed() -> u64 {
    use std::hash::{BuildHasher, Hasher as _};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    h.write_u128(nanos);
    h.finish()
}

impl Hasher {
    /// A string token (with its quotes): its raw bytes, escapes as written.
    pub(crate) fn string(&self, raw: &[u8]) -> u64 {
        xxh3_64_with_seed(strip_quotes(raw), SEED_STR ^ self.seed)
    }

    /// Any scalar token: string, number, `true`, `false` or `null`.
    pub(crate) fn scalar(&self, raw: &[u8]) -> u64 {
        match raw.first() {
            Some(b'"') => self.string(raw),
            Some(b't') => fmix(H_TRUE ^ self.seed),
            Some(b'f') => fmix(H_FALSE ^ self.seed),
            Some(b'n') => fmix(H_NULL ^ self.seed),
            _ => self.number(raw),
        }
    }

    fn number(&self, raw: &[u8]) -> u64 {
        if self.numbers_by_value
            && let Some(c) = Canonical::parse(raw)
        {
            return c.hash(self.seed);
        }
        xxh3_64_with_seed(raw, SEED_NUM ^ self.seed)
    }

    /// Bytes that aren't valid JSON (an invalid JSON Lines record).
    pub(crate) fn invalid(&self, raw: &[u8]) -> u64 {
        xxh3_64_with_seed(raw, SEED_BAD ^ self.seed)
    }

    /// One object member.
    pub(crate) fn member(&self, key: u64, value: u64) -> u64 {
        fmix(key ^ fmix(value ^ TAG_OBJECT ^ self.seed))
    }

    /// Adds the hash `h` of the next child (a member hash in objects) to `acc`.
    pub(crate) fn add(&self, object: bool, acc: u64, h: u64) -> u64 {
        if object && !self.ordered_objects {
            acc.wrapping_add(h)
        } else {
            fmix(acc.rotate_left(23) ^ h)
        }
    }

    /// The hash of a container from its accumulated children.
    pub(crate) fn finish(&self, object: bool, acc: u64, count: u64) -> u64 {
        let tag = if object { TAG_OBJECT } else { TAG_ARRAY };
        fmix(acc ^ fmix(count ^ tag ^ self.seed))
    }

    /// `true` when two scalar tokens are equal under these options (exact, no hashing).
    pub(crate) fn scalar_eq(&self, a: &[u8], b: &[u8]) -> bool {
        if a == b {
            return true;
        }
        let numeric = |t: &[u8]| matches!(t.first(), Some(b'-' | b'0'..=b'9'));
        self.numbers_by_value
            && numeric(a)
            && numeric(b)
            && matches!((Canonical::parse(a), Canonical::parse(b)), (Some(x), Some(y)) if x == y)
    }
}

/// The hashes of one document: one per stored container, plus the root value's.
#[derive(Debug, Default)]
pub(crate) struct Hashes {
    pub nodes: Vec<u64>,
    pub root: u64,
}

impl Hashes {
    /// Hash of `child` (a container value or a scalar) in the document of `nav`.
    pub(crate) fn of(&self, nav: &Navigator<'_>, hasher: &Hasher, child: &Child) -> u64 {
        if let Some(n) = nav.node_starting_at(child.value.start)
            && let Some(&h) = self.nodes.get(n.0 as usize)
        {
            return h;
        }
        hash_span(nav.bytes(), child.value, hasher, None, &mut Ticker::none()).unwrap_or_default()
    }
}

/// Both documents' hashes and the hasher that made them (the walk needs all three).
#[derive(Debug)]
pub(crate) struct Prepared {
    pub a: Hashes,
    pub b: Hashes,
    pub hasher: Hasher,
}

/// Cancel and progress checks while tokenizing.
pub(crate) struct Ticker<'a> {
    cancel: Option<&'a CancelToken>,
    progress: Option<&'a Progress>,
}

impl<'a> Ticker<'a> {
    pub(crate) fn new(cancel: &'a CancelToken, progress: &'a Progress) -> Self {
        Ticker {
            cancel: Some(cancel),
            progress: Some(progress),
        }
    }

    pub(crate) fn none() -> Self {
        Ticker {
            cancel: None,
            progress: None,
        }
    }

    fn tick(&mut self, bytes: usize) -> Result<(), Error> {
        if let Some(p) = self.progress {
            p.add(bytes as u64);
        }
        match self.cancel {
            Some(c) => c.check(),
            None => Ok(()),
        }
    }
}

/// Where the tokenizer stores container hashes: the node table and its slots.
type Store<'s> = Option<(&'s [Node], &'s [AtomicU64])>;

struct Frame {
    object: bool,
    acc: u64,
    count: u64,
    key: u64,
    want_key: bool,
    node: Option<usize>,
}

/// Hash of the value at `span` (one complete JSON value). Stores the hash of every stored
/// container inside it into `store`. Never recurses; malformed input gives some hash
/// instead of a panic.
pub(crate) fn hash_span(
    bytes: &[u8],
    span: Span,
    hasher: &Hasher,
    store: Store<'_>,
    ticker: &mut Ticker<'_>,
) -> Result<u64, Error> {
    let end = (span.end as usize).min(bytes.len());
    let mut pos = (span.start as usize).min(end);
    let mut cursor = store.map_or(0, |(nodes, _)| {
        nodes.partition_point(|n| n.start() < pos as u64)
    });
    let mut stack: Vec<Frame> = Vec::new();
    let mut next_tick = pos + TICK;
    let mut ticked = pos;
    let mut result = None;
    loop {
        pos = skip_ws(bytes, pos, end);
        if pos >= end {
            break;
        }
        if pos >= next_tick {
            ticker.tick(pos - ticked)?;
            ticked = pos;
            next_tick = pos + TICK;
        }
        let value = match bytes[pos] {
            b @ (b'{' | b'[') => {
                let mut node = None;
                if let Some((nodes, _)) = store {
                    while nodes.get(cursor).is_some_and(|n| n.start() < pos as u64) {
                        cursor += 1;
                    }
                    if nodes.get(cursor).is_some_and(|n| n.start() == pos as u64) {
                        node = Some(cursor);
                        cursor += 1;
                    }
                }
                stack.push(Frame {
                    object: b == b'{',
                    acc: 0,
                    count: 0,
                    key: 0,
                    want_key: b == b'{',
                    node,
                });
                pos += 1;
                None
            }
            b'}' | b']' => {
                pos += 1;
                stack.pop().map(|f| close(f, hasher, store))
            }
            b'"' => {
                let e = string_end(bytes, pos, end).unwrap_or(end);
                let h = hasher.string(&bytes[pos..e]);
                pos = e;
                match stack.last_mut() {
                    Some(top) if top.object && top.want_key => {
                        top.key = h;
                        top.want_key = false;
                        None
                    }
                    _ => Some(h),
                }
            }
            b',' => {
                if let Some(top) = stack.last_mut() {
                    top.want_key = top.object;
                }
                pos += 1;
                None
            }
            b':' => {
                pos += 1;
                None
            }
            _ => {
                let e = scalar_end(bytes, pos, end).max(pos + 1);
                let h = hasher.scalar(&bytes[pos..e]);
                pos = e;
                Some(h)
            }
        };
        if let Some(h) = value {
            match stack.last_mut() {
                Some(top) => push_child(top, hasher, h),
                None => {
                    result = Some(h);
                    break;
                }
            }
        }
    }
    ticker.tick(pos.saturating_sub(ticked))?;
    // Malformed input: close what is still open.
    while let Some(f) = stack.pop() {
        let h = close(f, hasher, store);
        match stack.last_mut() {
            Some(top) => push_child(top, hasher, h),
            None => result = Some(h),
        }
    }
    Ok(result.unwrap_or_default())
}

fn push_child(top: &mut Frame, hasher: &Hasher, h: u64) {
    let h = if top.object {
        hasher.member(top.key, h)
    } else {
        h
    };
    top.acc = hasher.add(top.object, top.acc, h);
    top.count += 1;
}

fn close(f: Frame, hasher: &Hasher, store: Store<'_>) -> u64 {
    let h = hasher.finish(f.object, f.acc, f.count);
    if let (Some(n), Some((_, slots))) = (f.node, store)
        && let Some(slot) = slots.get(n)
    {
        slot.store(h, Ordering::Relaxed);
    }
    h
}

/// Hashes every stored container of the document of `nav` (and its root value).
/// `progress` grows by the document's length.
pub(crate) fn hash_document(
    nav: &Navigator<'_>,
    hasher: &Hasher,
    cancel: &CancelToken,
    progress: &Progress,
) -> Result<Hashes, Error> {
    let nodes = nav.index().nodes();
    let slots: Vec<AtomicU64> = (0..nodes.len()).map(|_| AtomicU64::new(0)).collect();
    let ctx = Ctx {
        nav,
        hasher,
        nodes,
        slots: &slots,
        cancel,
        progress,
    };
    let root = match (nav.root(), nav.root_container()) {
        (_, Some(c)) if c.records => ctx.container_par(&c, 0)?,
        (Some(root), _) => ctx.child(&root, 0)?,
        (None, _) => 0,
    };
    Ok(Hashes {
        nodes: slots.into_iter().map(AtomicU64::into_inner).collect(),
        root,
    })
}

struct Ctx<'a, 'n> {
    nav: &'a Navigator<'n>,
    hasher: &'a Hasher,
    nodes: &'a [Node],
    slots: &'a [AtomicU64],
    cancel: &'a CancelToken,
    progress: &'a Progress,
}

impl Ctx<'_, '_> {
    fn child(&self, child: &Child, depth: u32) -> Result<u64, Error> {
        if child.value.end - child.value.start >= PAR_MIN
            && depth < PAR_DEPTH
            && let Some(c) = self.nav.container_of(child)
        {
            return self.container_par(&c, depth);
        }
        let mut ticker = Ticker::new(self.cancel, self.progress);
        hash_span(
            self.nav.bytes(),
            child.value,
            self.hasher,
            Some((self.nodes, self.slots)),
            &mut ticker,
        )
    }

    /// A big container: its children in parallel blocks, then combined in order.
    fn container_par(&self, c: &Container, depth: u32) -> Result<u64, Error> {
        let object = c.kind == ContainerKind::Object && !c.records;
        let n = self.nav.child_count(c);
        let blocks = n.div_ceil(CHECKPOINT_EVERY);
        let starts = if c.records {
            None
        } else {
            Some(self.nav.checkpoints(c))
        };
        let parts: Vec<Vec<u64>> = (0..blocks)
            .into_par_iter()
            .map(|b| -> Result<Vec<u64>, Error> {
                self.cancel.check()?;
                let first = b * CHECKPOINT_EVERY;
                let mut cur = match &starts {
                    Some(cps) => ChildCursor::at(*c, cps.starts[b as usize], first),
                    None => ChildCursor::at(*c, 0, first),
                };
                let mut out = Vec::with_capacity(CHECKPOINT_EVERY as usize);
                while cur.index() < (first + CHECKPOINT_EVERY).min(n) {
                    let Some(item) = cur.next(self.nav) else {
                        break;
                    };
                    let h = if item.invalid {
                        let raw = item.child.value.slice(self.nav.bytes());
                        self.progress.add(raw.len() as u64);
                        self.hasher.invalid(raw)
                    } else {
                        self.child(&item.child, depth + 1)?
                    };
                    out.push(match item.child.key {
                        Some(k) if object => self
                            .hasher
                            .member(self.hasher.string(k.slice(self.nav.bytes())), h),
                        _ => h,
                    });
                }
                Ok(out)
            })
            .collect::<Result<_, Error>>()?;
        let mut acc = 0;
        let mut count = 0;
        for h in parts.into_iter().flatten() {
            acc = self.hasher.add(object, acc, h);
            count += 1;
        }
        let h = self.hasher.finish(object, acc, count);
        if let Some(node) = c.node
            && let Some(slot) = self.slots.get(node.0 as usize)
        {
            slot.store(h, Ordering::Relaxed);
        }
        Ok(h)
    }
}
