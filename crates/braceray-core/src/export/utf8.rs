//! "Convert to UTF-8…": a UTF-16 or UTF-32 file (with or without a byte-order mark)
//! becomes a UTF-8 copy that Braceray can open. The original is never modified.
//!
//! The file is read front to back in chunks of [`CHUNK`] bytes with plain reads, not
//! mapped: one forward pass gains nothing from a mapping, and this way memory stays flat
//! (two chunk buffers and the output buffer) whatever the size (ADR 049). A code unit or a
//! surrogate pair split by a chunk border is joined, since the decoder's state carries
//! over. Unpaired surrogates, code points past U+10FFFF and a trailing partial code unit
//! become U+FFFD and are counted.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use crate::document::detect;
use crate::error::{Encoding, Error};
use crate::export::{check_free_space, write_file};
use crate::job::{CancelToken, Progress};

/// Input bytes per read.
pub const CHUNK: usize = 4 << 20;

const REPLACEMENT: char = char::REPLACEMENT_CHARACTER;

/// What [`convert_file`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Converted {
    /// The encoding of the original.
    pub encoding: Encoding,
    /// UTF-8 bytes written.
    pub written: u64,
    /// Invalid code units or points written as U+FFFD.
    pub replaced: u64,
}

/// The UTF-16 / UTF-32 encoding of `bytes` and the length of its byte-order mark, or
/// `None` when it isn't UTF-16 / UTF-32 (UTF-8, binary data).
///
/// # Example
/// ```
/// use braceray_core::export::utf8::detect_encoding;
/// use braceray_core::Encoding;
///
/// assert_eq!(detect_encoding(b"\xFF\xFE{\0}\0"), Some((Encoding::Utf16Le, 2)));
/// assert_eq!(detect_encoding(b"{\0\"\0a\0\"\0:\0 \0\x31\0}\0"), Some((Encoding::Utf16Le, 0)));
/// assert_eq!(detect_encoding(br#"{"a": 1}"#), None);
/// ```
pub fn detect_encoding(bytes: &[u8]) -> Option<(Encoding, usize)> {
    let convertible = |e: Encoding| e != Encoding::Binary;
    match detect::check_bom(bytes) {
        Err(e) if convertible(e) => {
            let bom = match e {
                Encoding::Utf16Le | Encoding::Utf16Be => 2,
                _ => 4,
            };
            Some((e, bom))
        }
        Err(_) => None,
        Ok(skip) => {
            let content = &bytes[skip..];
            let sample = &content[..content.len().min(detect::ENCODING_SAMPLE)];
            match detect::check_sample(sample) {
                Err(e) if convertible(e) => Some((e, 0)),
                _ => None,
            }
        }
    }
}

/// Writes `src` (a UTF-16 / UTF-32 file) as UTF-8 to `dst`: checks that the disk has room
/// for at least the smallest possible output, then writes a temporary file and renames it
/// (see [`write_file`]). `progress` counts input bytes after the byte-order mark.
///
/// # Errors
/// [`Error::Io`] reading `src`, [`Error::EmptyFile`], [`Error::NothingToConvert`] when `src` isn't
/// UTF-16 / UTF-32, [`Error::NotEnoughSpace`], [`Error::WouldOverwriteSource`],
/// [`Error::Write`] / [`Error::DiskFull`], [`Error::Cancelled`].
///
/// # Example
/// ```
/// use braceray_core::export::utf8::convert_file;
/// use braceray_core::{CancelToken, Encoding, Progress};
///
/// let dir = tempfile::tempdir()?;
/// let src = dir.path().join("in.json");
/// let text = r#"{"city": "Երևան"}"#;
/// let mut utf16 = vec![0xFF, 0xFE];
/// utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
/// std::fs::write(&src, &utf16)?;
///
/// let dst = dir.path().join("in.utf8.json");
/// let done = convert_file(&src, &dst, &CancelToken::new(), &Progress::default())?;
/// assert_eq!(done.encoding, Encoding::Utf16Le);
/// assert_eq!(std::fs::read_to_string(&dst)?, text);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn convert_file(
    src: &Path,
    dst: &Path,
    cancel: &CancelToken,
    progress: &Progress,
) -> Result<Converted, Error> {
    let io = |source| Error::Io {
        path: src.to_path_buf(),
        source,
    };
    let mut file = File::open(src).map_err(io)?;
    let len = file.metadata().map_err(io)?.len();
    if len == 0 {
        return Err(Error::EmptyFile);
    }
    let mut head = Vec::with_capacity(detect::ENCODING_SAMPLE + 4);
    (&mut file)
        .take((detect::ENCODING_SAMPLE + 4) as u64)
        .read_to_end(&mut head)
        .map_err(io)?;
    let Some((encoding, bom)) = detect_encoding(&head) else {
        return Err(Error::NothingToConvert);
    };
    let body_len = len.saturating_sub(bom as u64);
    check_free_space(dst, body_len / unit_size(encoding) as u64)?;
    let (written, replaced) = write_file(dst, &[src], |w| {
        progress.reset(body_len);
        let mut t = Transcoder::new(encoding, w, dst);
        t.feed(&head[bom..])?;
        progress.add((head.len() - bom) as u64);
        let mut buf = vec![0u8; CHUNK];
        loop {
            cancel.check()?;
            let n = match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(io(e)),
            };
            t.feed(&buf[..n])?;
            progress.add(n as u64);
        }
        t.finish()
    })?;
    Ok(Converted {
        encoding,
        written,
        replaced,
    })
}

fn unit_size(encoding: Encoding) -> usize {
    match encoding {
        Encoding::Utf16Le | Encoding::Utf16Be => 2,
        _ => 4,
    }
}

/// Transcodes `body` (no byte-order mark) from `encoding` to UTF-8 into `out`, `chunk`
/// input bytes at a time (any size: code units cut by a chunk border are joined). Returns
/// `(bytes written, characters replaced)`. [`Encoding::Binary`] writes nothing.
///
/// # Errors
/// [`Error::Write`] / [`Error::DiskFull`] (naming `path`), [`Error::Cancelled`].
///
/// # Example
/// ```
/// use braceray_core::export::utf8::transcode;
/// use braceray_core::{CancelToken, Encoding, Progress};
///
/// // "a😀" in UTF-16 BE, then a lone high surrogate.
/// let body = [0x00, 0x61, 0xD8, 0x3D, 0xDE, 0x00, 0xD8, 0x00];
/// let mut out = Vec::new();
/// let (c, p) = (CancelToken::new(), Progress::default());
/// // Chunks of 3 bytes split code units and the emoji's surrogate pair: both are joined.
/// let (written, replaced) = transcode(&body, Encoding::Utf16Be, 3, &mut out, "o".as_ref(), &c, &p)?;
/// assert_eq!(String::from_utf8(out).unwrap(), "a😀\u{FFFD}");
/// assert_eq!((written, replaced), (8, 1));
/// # Ok::<(), braceray_core::Error>(())
/// ```
#[allow(clippy::too_many_arguments)]
pub fn transcode(
    body: &[u8],
    encoding: Encoding,
    chunk: usize,
    out: &mut impl Write,
    path: &Path,
    cancel: &CancelToken,
    progress: &Progress,
) -> Result<(u64, u64), Error> {
    progress.reset(body.len() as u64);
    let mut t = Transcoder::new(encoding, out, path);
    for piece in body.chunks(chunk.max(1)) {
        cancel.check()?;
        t.feed(piece)?;
        progress.add(piece.len() as u64);
    }
    t.finish()
}

/// The streaming decoder: takes input in pieces of any size and writes UTF-8 after each.
struct Transcoder<'a, W: Write> {
    encoding: Encoding,
    out: &'a mut W,
    path: &'a Path,
    /// UTF-8 of the current piece.
    buf: Vec<u8>,
    /// Bytes of a code unit cut by the end of the last piece.
    partial: [u8; 4],
    partial_len: usize,
    /// A high surrogate waiting for its pair.
    pending: Option<u16>,
    written: u64,
    replaced: u64,
}

impl<'a, W: Write> Transcoder<'a, W> {
    fn new(encoding: Encoding, out: &'a mut W, path: &'a Path) -> Self {
        Self {
            encoding,
            out,
            path,
            buf: Vec::new(),
            partial: [0; 4],
            partial_len: 0,
            pending: None,
            written: 0,
            replaced: 0,
        }
    }

    fn feed(&mut self, mut input: &[u8]) -> Result<(), Error> {
        if self.encoding == Encoding::Binary {
            return Ok(());
        }
        let unit = unit_size(self.encoding);
        if self.partial_len > 0 {
            let take = (unit - self.partial_len).min(input.len());
            self.partial[self.partial_len..self.partial_len + take].copy_from_slice(&input[..take]);
            self.partial_len += take;
            input = &input[take..];
            if self.partial_len < unit {
                return Ok(());
            }
            let whole = self.partial;
            self.partial_len = 0;
            self.decode(&whole[..unit]);
        }
        let whole = input.len() / unit * unit;
        self.decode(&input[..whole]);
        let rest = &input[whole..];
        self.partial[..rest.len()].copy_from_slice(rest);
        self.partial_len = rest.len();
        self.flush()
    }

    /// Decodes whole code units.
    fn decode(&mut self, units: &[u8]) {
        let buf = &mut self.buf;
        buf.reserve(units.len() * 2);
        match self.encoding {
            Encoding::Utf16Le | Encoding::Utf16Be => {
                let le = self.encoding == Encoding::Utf16Le;
                for &pair in units.as_chunks::<2>().0 {
                    let u = if le {
                        u16::from_le_bytes(pair)
                    } else {
                        u16::from_be_bytes(pair)
                    };
                    utf16_unit(u, &mut self.pending, buf, &mut self.replaced);
                }
            }
            _ => {
                let le = self.encoding == Encoding::Utf32Le;
                for &quad in units.as_chunks::<4>().0 {
                    let v = if le {
                        u32::from_le_bytes(quad)
                    } else {
                        u32::from_be_bytes(quad)
                    };
                    let c = char::from_u32(v).unwrap_or_else(|| {
                        self.replaced += 1;
                        REPLACEMENT
                    });
                    push(buf, c);
                }
            }
        }
    }

    fn flush(&mut self) -> Result<(), Error> {
        self.out
            .write_all(&self.buf)
            .map_err(|e| Error::write(self.path, e))?;
        self.written += self.buf.len() as u64;
        self.buf.clear();
        Ok(())
    }

    /// Ends the input: a waiting high surrogate or a partial code unit becomes U+FFFD.
    /// Returns `(bytes written, characters replaced)`.
    fn finish(mut self) -> Result<(u64, u64), Error> {
        if self.pending.take().is_some() {
            push(&mut self.buf, REPLACEMENT);
            self.replaced += 1;
        }
        if self.partial_len > 0 {
            push(&mut self.buf, REPLACEMENT);
            self.replaced += 1;
        }
        self.flush()?;
        Ok((self.written, self.replaced))
    }
}

/// Decodes one UTF-16 code unit; `pending` holds a high surrogate waiting for its pair.
#[inline]
fn utf16_unit(u: u16, pending: &mut Option<u16>, buf: &mut Vec<u8>, replaced: &mut u64) {
    if let Some(hi) = pending.take() {
        if (0xDC00..=0xDFFF).contains(&u) {
            let v = 0x10000 + ((u32::from(hi) - 0xD800) << 10) + (u32::from(u) - 0xDC00);
            push(buf, char::from_u32(v).unwrap_or(REPLACEMENT));
            return;
        }
        push(buf, REPLACEMENT);
        *replaced += 1;
    }
    match u {
        0..=0x7F => buf.push(u as u8),
        0xD800..=0xDBFF => *pending = Some(u),
        0xDC00..=0xDFFF => {
            push(buf, REPLACEMENT);
            *replaced += 1;
        }
        _ => push(buf, char::from_u32(u32::from(u)).unwrap_or(REPLACEMENT)),
    }
}

#[inline]
fn push(buf: &mut Vec<u8>, c: char) {
    let mut tmp = [0u8; 4];
    buf.extend_from_slice(c.encode_utf8(&mut tmp).as_bytes());
}

#[cfg(test)]
#[path = "utf8_tests.rs"]
mod tests;
