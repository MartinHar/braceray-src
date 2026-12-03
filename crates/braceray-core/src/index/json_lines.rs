//! The JSON Lines builder (step 16): every non-blank line is an independent record.
//!
//! A raw `\n` can't appear inside a valid JSON string, so every `\n` ends a record and
//! the file splits into independent pieces at any newline. The bytes are cut into
//! newline-aligned chunks that are indexed in parallel: each chunk runs the reference
//! [`Parser`] once per line (re-armed with [`Parser::run_record`]), so a bad line only
//! adds an entry to the error list and the next line starts fresh. Chunk results are
//! concatenated in order with their node ids shifted.
//!
//! Adaptive mode: each chunk gets its share of the node budget and compacts on its own;
//! the merged table keeps the smallest depth limit of all chunks, so every container up
//! to that depth is stored (what navigation expects).

use rayon::prelude::*;

use super::build::{IndexOptions, line_table};
use super::chunk::MAX_CHUNK;
use super::node::{NO_PARENT, Node};
use super::parser::{Parser, Stop};
use super::records::{RecordError, Records};
use super::{Index, Validation};
use crate::document::is_json_ws;
use crate::error::Error;
use crate::job::{CancelToken, Progress};

/// What one chunk produced; node ids and record numbers are local to the chunk.
struct ChunkOut {
    nodes: Vec<Node>,
    depth: Option<u32>,
    starts: Vec<u64>,
    errors: Vec<RecordError>,
}

/// Builds the JSON Lines index of `bytes` on the current rayon pool. Progress goes from
/// 0 to 2 × the length (like the JSON builder).
pub(crate) fn build(
    bytes: &[u8],
    opts: &IndexOptions,
    cancel: &CancelToken,
    progress: &Progress,
) -> Result<Index, Error> {
    let len = bytes.len();
    progress.reset(2 * len as u64);
    let budget = opts.budget_for(len as u64);
    let chunk_size = opts.chunk_size.clamp(64, MAX_CHUNK);
    let ranges = chunk_ranges(bytes, chunk_size);

    let (chunks, lines) = rayon::join(
        || {
            ranges
                .par_iter()
                .map(|&(s, e)| {
                    let share = budget as u128 * (e - s) as u128 / len.max(1) as u128;
                    let cap = (share as usize / std::mem::size_of::<Node>()).max(64);
                    let out = index_chunk(bytes, s, e, cap, cancel);
                    progress.add(2 * (e - s) as u64);
                    out
                })
                .collect::<Result<Vec<_>, Error>>()
        },
        || line_table(bytes, cancel),
    );
    let chunks = chunks?;
    let lines = lines?;
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let (nodes, records, depth) = merge(chunks)?;
    Ok(Index {
        nodes: nodes.into(),
        lines,
        validation: Validation::Valid,
        max_stored_depth: depth,
        len: len as u64,
        records: Some(records),
    })
}

/// `true` if `line[start..]` holds exactly one complete JSON value (the NDJSON sniff).
pub(crate) fn is_single_value(line: &[u8], start: usize) -> bool {
    let cancel = CancelToken::new();
    let mut parser = Parser::new(line, None, &cancel, None);
    parser.run_record(line, start).is_ok()
}

/// Cuts `bytes` into ranges of about `size` bytes that each end just after a `\n` (or at
/// the end of the input).
fn chunk_ranges(bytes: &[u8], size: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::with_capacity(bytes.len() / size + 1);
    let mut start = 0;
    while start < bytes.len() {
        let nominal = start.saturating_add(size).min(bytes.len());
        let end = match memchr::memchr(b'\n', &bytes[nominal.saturating_sub(1)..]) {
            Some(p) => nominal.saturating_sub(1) + p + 1,
            None => bytes.len(),
        };
        out.push((start, end));
        start = end;
    }
    out
}

/// Indexes the lines of `bytes[s..e]` (`s` is a line start, `e` a line start or the end).
fn index_chunk(
    bytes: &[u8],
    s: usize,
    e: usize,
    node_cap: usize,
    cancel: &CancelToken,
) -> Result<ChunkOut, Error> {
    let mut parser = Parser::new(bytes, None, cancel, None);
    let mut starts = Vec::new();
    let mut errors = Vec::new();
    let mut pos = s;
    while pos < e {
        let line_end = memchr::memchr(b'\n', &bytes[pos..e]).map_or(e, |p| pos + p);
        if bytes[pos..line_end].iter().any(|&b| !is_json_ws(b)) {
            let record = starts.len() as u64;
            starts.push(pos as u64);
            match parser.run_record(&bytes[..line_end], pos) {
                Ok(()) => {}
                Err(Stop::Invalid(f)) => errors.push(RecordError::new(
                    record,
                    f.offset as u64,
                    f.expected,
                    bytes[..line_end].get(f.offset).copied(),
                )),
                Err(Stop::Cancelled) => return Err(Error::Cancelled),
                Err(Stop::TooManyNodes) => return Err(Error::FileTooLarge),
            }
            if parser.node_count() > node_cap {
                parser.compact(node_cap / 2);
            }
        }
        pos = line_end + 1;
    }
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let (nodes, depth) = parser.into_parts();
    Ok(ChunkOut {
        nodes,
        depth,
        starts,
        errors,
    })
}

type Merged = (Vec<Node>, Records, Option<u32>);

/// Concatenates the chunk results: node ids and record numbers shifted, nodes deeper
/// than the smallest depth limit dropped.
fn merge(chunks: Vec<ChunkOut>) -> Result<Merged, Error> {
    let depth = chunks.iter().filter_map(|c| c.depth).min();
    let keep = |n: &Node| depth.is_none_or(|d| n.depth() <= d);
    let total: usize = chunks
        .iter()
        .map(|c| c.nodes.iter().filter(|n| keep(n)).count())
        .sum();
    if total >= NO_PARENT as usize {
        return Err(Error::FileTooLarge);
    }
    let mut nodes = Vec::with_capacity(total);
    let mut starts = Vec::with_capacity(chunks.iter().map(|c| c.starts.len()).sum());
    let mut errors = Vec::new();
    let mut new_id: Vec<u32> = Vec::new();
    for c in chunks {
        let record_base = starts.len() as u64;
        // Ids of kept nodes in the merged table (a dropped node's descendants are dropped
        // too, so a kept node's parent is always kept).
        new_id.clear();
        new_id.extend(c.nodes.iter().scan(nodes.len() as u32, |next, n| {
            Some(if keep(n) {
                *next += 1;
                *next - 1
            } else {
                NO_PARENT
            })
        }));
        for n in c.nodes.iter().filter(|n| keep(n)) {
            let parent = match n.parent() {
                NO_PARENT => NO_PARENT,
                p => new_id[p as usize],
            };
            nodes.push(n.with_parent(parent));
        }
        starts.extend_from_slice(&c.starts);
        errors.extend(c.errors.iter().map(|e| e.shifted(record_base)));
    }
    Ok((nodes, Records { starts, errors }, depth))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_end_after_newlines() {
        let bytes = b"aaaa\nbb\n\ncccccccc\nd";
        for size in 1..bytes.len() + 2 {
            let r = chunk_ranges(bytes, size);
            assert_eq!(r.first().map(|x| x.0), Some(0));
            assert_eq!(r.last().map(|x| x.1), Some(bytes.len()));
            for w in r.windows(2) {
                assert_eq!(w[0].1, w[1].0);
                assert_eq!(bytes[w[0].1 - 1], b'\n', "size {size}: {r:?}");
            }
        }
        assert!(chunk_ranges(b"", 8).is_empty());
    }
}
