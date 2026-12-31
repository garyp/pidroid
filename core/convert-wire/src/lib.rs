//! The converter's wire format (plan 1d Tasks 8b and 11b), shared by the converter
//! (`pidroid-convert`: the desktop child process and Android's isolated service) and its reader
//! in pidroid-core, which must not link the converter itself.
//!
//! Every output ends in one status byte; a stream that does not (empty, cut short by a crash or
//! a kill) is a crash, whatever the process or pipe reported ([`WireError::Incomplete`]).
//!
//! - **HTML to text** ([`encode`], [`decode`]): the text (at most `max_out` bytes of UTF-8),
//!   then [`COMPLETE`] or [`CUT`]. Neither byte ever occurs in UTF-8, so the reader reads at most
//!   `max_out + 1` bytes.
//! - **Image prepare** ([`encode_image`], [`decode_image`]): a fixed header (outcome, types,
//!   sizes), the encoded image's bytes, then [`COMPLETE`].
//! - **TypeScript to JavaScript** ([`transpile_input`], [`encode_transpiled`],
//!   [`decode_transpiled`]): the input is the file's path, a NUL, then its source; the output is
//!   [`TRANSPILED`] and the JavaScript, or [`REFUSED`] and the error, then [`COMPLETE`].
//! - **The JS build** ([`encode_bundle`], [`decode_bundle`]): the input is a tree's tar
//!   (`pidroid_bundle::Tree::to_tar`); the output is [`BUNDLED`] and the build's files and report
//!   (length-prefixed), or [`REFUSED`] and the error, or [`NOT_RUN`] and why the converter could
//!   not start on it ([`encode_not_run`]), then [`COMPLETE`].
//! - **Unpacking a package** ([`write_record`], [`read_record`]): the input is an npm tarball
//!   (gzip tar); the output is one [`UnpackRecord::File`] per file, each followed by its bytes,
//!   then [`UnpackRecord::Done`] or [`UnpackRecord::Refused`], then [`COMPLETE`]. It is read
//!   as it is made, so neither side holds a package.
//! - **Resolving packages** ([`write_resolve_record`], [`read_resolve_record`]): the input is the
//!   [`ResolveRecord`]s, up to [`ResolveRecord::End`]; the output is one [`Resolved`] as JSON, then
//!   [`COMPLETE`] ([`decode_resolved`]).

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use pidroid_bundle::{BuildOutput, ChunkReport};

mod resolve;

pub use resolve::{
    decode_resolved, encode_resolved, read_resolve_record, write_resolve_header,
    write_resolve_record, write_stored_header, ResolveKind, ResolveRecord, Resolved,
    RESOLVE_MAX_OUTPUT,
};

/// The last byte of a conversion whose text is all there.
pub const COMPLETE: u8 = 0xFE;
/// The last byte of a conversion whose text was cut at `max_out`.
pub const CUT: u8 = 0xFF;

/// Converted text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    /// At most the `max_out` given, cut at a character boundary.
    pub text: String,
    /// The text was longer than `max_out`.
    pub cut: bool,
}

/// Why [`decode`] refused a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireError {
    /// No status byte at the end: the converter did not finish (it crashed or was killed).
    Incomplete,
    /// A finished stream that breaks the format (too long, or not UTF-8).
    Invalid(String),
    /// The converter did not run the op, for this reason: it could not set itself up.
    NotRun(String),
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Incomplete => write!(f, "the converter's output ended without a status byte"),
            Self::Invalid(e) => write!(f, "bad converter output: {e}"),
            Self::NotRun(e) => f.write_str(e),
        }
    }
}

/// `text` on the wire: its bytes, then [`CUT`] or [`COMPLETE`].
pub fn encode(text: &Text) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.text.len() + 1);
    out.extend_from_slice(text.text.as_bytes());
    out.push(if text.cut { CUT } else { COMPLETE });
    out
}

/// Reads [`encode`]'s output for a conversion with `max_out`.
pub fn decode(mut bytes: Vec<u8>, max_out: usize) -> Result<Text, WireError> {
    let cut = match bytes.pop() {
        Some(COMPLETE) => false,
        Some(CUT) => true,
        _ => return Err(WireError::Incomplete),
    };
    if bytes.len() > max_out {
        return Err(WireError::Invalid(format!(
            "{} bytes of text, over {max_out}",
            bytes.len()
        )));
    }
    let text = String::from_utf8(bytes).map_err(|e| WireError::Invalid(e.to_string()))?;
    Ok(Text { text, cut })
}

/// What the model may take: `limits` of Pi Durable's `ImageProcessor.prepare`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageLimits {
    pub max_width: u32,
    pub max_height: u32,
    /// Bytes of base64.
    pub max_bytes: usize,
}

/// The `max_out` of a streamed [`Op::Bundle`] that lifts the converter's caps on its input and its
/// output, leaving the process's memory as the limit. The value survives [`Op::encode`] and
/// [`Op::decode`].
pub const UNCAPPED: usize = usize::MAX >> 1;

/// The longest path or message in an unpack record.
pub const MAX_RECORD_PATH: usize = 4096;
/// The longest package name or version in an unpack record.
pub const MAX_RECORD_NAME: usize = 256;

const RECORD_FILE: u8 = 1;
const RECORD_DONE: u8 = 2;
const RECORD_REFUSED: u8 = 3;

/// One record of [`Op::Unpack`]'s output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnpackRecord {
    /// A file at `path` within the package; its `size` bytes follow.
    File { path: String, size: u64 },
    /// Every file was written: the package's own name and version.
    Done { name: String, version: String },
    /// Why the tarball is not taken.
    Refused(String),
}

/// Writes `r`: a tag byte, each string as its length (u32, little-endian) and its bytes, a size
/// as a u64. A string over its limit is refused.
pub fn write_record(w: &mut impl Write, r: &UnpackRecord) -> io::Result<()> {
    fn text(w: &mut impl Write, s: &str, max: usize) -> io::Result<()> {
        if s.len() > max {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a record's text is too long",
            ));
        }
        w.write_all(&(s.len() as u32).to_le_bytes())?;
        w.write_all(s.as_bytes())
    }
    match r {
        UnpackRecord::File { path, size } => {
            w.write_all(&[RECORD_FILE])?;
            text(w, path, MAX_RECORD_PATH)?;
            w.write_all(&size.to_le_bytes())
        }
        UnpackRecord::Done { name, version } => {
            w.write_all(&[RECORD_DONE])?;
            text(w, name, MAX_RECORD_NAME)?;
            text(w, version, MAX_RECORD_NAME)
        }
        UnpackRecord::Refused(message) => {
            w.write_all(&[RECORD_REFUSED])?;
            text(w, message, MAX_RECORD_PATH)
        }
    }
}

/// Reads one record of [`write_record`]'s. The bytes are untrusted: a text over its limit is
/// refused before it is read.
pub fn read_record(r: &mut impl Read) -> io::Result<UnpackRecord> {
    fn array<const N: usize>(r: &mut impl Read) -> io::Result<[u8; N]> {
        let mut b = [0; N];
        r.read_exact(&mut b)?;
        Ok(b)
    }
    fn invalid(why: &str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, why.to_string())
    }
    fn text(r: &mut impl Read, max: usize) -> io::Result<String> {
        let len = u32::from_le_bytes(array(r)?) as usize;
        if len > max {
            return Err(invalid("a record's text is too long"));
        }
        let mut b = vec![0; len];
        r.read_exact(&mut b)?;
        String::from_utf8(b).map_err(|_| invalid("a record's text is not UTF-8"))
    }
    Ok(match array::<1>(r)?[0] {
        RECORD_FILE => UnpackRecord::File {
            path: text(r, MAX_RECORD_PATH)?,
            size: u64::from_le_bytes(array(r)?),
        },
        RECORD_DONE => UnpackRecord::Done {
            name: text(r, MAX_RECORD_NAME)?,
            version: text(r, MAX_RECORD_NAME)?,
        },
        RECORD_REFUSED => UnpackRecord::Refused(text(r, MAX_RECORD_PATH)?),
        _ => return Err(invalid("an unknown record")),
    })
}

/// What a converter is asked to do; its code and numbers are the child's arguments and the
/// Android service's `op` and `params`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// HTML to text, at most `max_out` bytes.
    Html { max_out: usize },
    /// An image prepared to fit the limits, within `timeout_ms` (the size steps stop there).
    /// With `reencode`, it is always decoded and encoded again (PNG or JPEG), even when it
    /// already fits: a surface's image (Task 15) never reaches Flutter's decoder as given.
    Image {
        limits: ImageLimits,
        timeout_ms: u64,
        reencode: bool,
    },
    /// An extension's TypeScript or JavaScript file as JavaScript (plan 2a Task 5), at most
    /// `max_out` bytes of it.
    Transpile { max_out: usize },
    /// A tree's tar built into PiDroid's agent bundle (Rolldown), at most `max_out` bytes
    /// of encoded output. The input is at most [`BUNDLE_MAX_INPUT`], unless `max_out` is
    /// [`UNCAPPED`].
    Bundle {
        max_out: usize,
        /// The bytes of memory the converter may take beyond what it holds when it starts, which
        /// it limits itself to before a streamed build; 0 sets no limit.
        memory: u64,
    },
    /// An npm tarball unpacked into [`UnpackRecord`]s, as it is read. Streamed only.
    Unpack,
    /// An npm lock made from [`ResolveRecord`]s, or the names it still needs. Streamed only.
    Resolve {
        /// As [`Op::Bundle`]'s `memory`.
        memory: u64,
    },
}

impl Op {
    pub const HTML: i32 = 1;
    pub const IMAGE: i32 = 2;
    pub const TRANSPILE: i32 = 3;
    pub const BUNDLE: i32 = 4;
    pub const UNPACK: i32 = 5;
    pub const RESOLVE: i32 = 6;

    /// The op's name as the desktop child's first argument.
    pub fn name(self) -> &'static str {
        match self {
            Self::Html { .. } => "html",
            Self::Image { .. } => "image",
            Self::Transpile { .. } => "transpile",
            Self::Bundle { .. } => "bundle",
            Self::Unpack => "unpack",
            Self::Resolve { .. } => "resolve",
        }
    }

    /// The code of the op named `name` ([`Op::name`]), or 0.
    pub fn code_of(name: &str) -> i32 {
        match name {
            "html" => Self::HTML,
            "image" => Self::IMAGE,
            "transpile" => Self::TRANSPILE,
            "bundle" => Self::BUNDLE,
            "unpack" => Self::UNPACK,
            "resolve" => Self::RESOLVE,
            _ => 0,
        }
    }

    /// `(code, params)`.
    pub fn encode(self) -> (i32, Vec<i64>) {
        let n = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
        match self {
            Self::Html { max_out } => (Self::HTML, vec![n(max_out as u64)]),
            Self::Image {
                limits,
                timeout_ms,
                reencode,
            } => (
                Self::IMAGE,
                vec![
                    i64::from(limits.max_width),
                    i64::from(limits.max_height),
                    n(limits.max_bytes as u64),
                    n(timeout_ms),
                    i64::from(reencode),
                ],
            ),
            Self::Transpile { max_out } => (Self::TRANSPILE, vec![n(max_out as u64)]),
            Self::Bundle { max_out, memory } => (Self::BUNDLE, vec![n(max_out as u64), n(memory)]),
            Self::Unpack => (Self::UNPACK, Vec::new()),
            Self::Resolve { memory } => (Self::RESOLVE, vec![n(memory)]),
        }
    }

    /// The op of `code` with `params`, if well formed.
    pub fn decode(code: i32, params: &[i64]) -> Option<Self> {
        let u = |i: usize| params.get(i).and_then(|v| u64::try_from(*v).ok());
        match (code, params.len()) {
            (Self::HTML, 1) => Some(Self::Html {
                max_out: usize::try_from(u(0)?).ok()?,
            }),
            (Self::TRANSPILE, 1) => Some(Self::Transpile {
                max_out: usize::try_from(u(0)?).ok()?,
            }),
            (Self::BUNDLE, 2) => Some(Self::Bundle {
                max_out: usize::try_from(u(0)?).ok()?,
                memory: u(1)?,
            }),
            (Self::UNPACK, 0) => Some(Self::Unpack),
            (Self::RESOLVE, 1) => Some(Self::Resolve { memory: u(0)? }),
            (Self::IMAGE, 5) => Some(Self::Image {
                limits: ImageLimits {
                    max_width: u32::try_from(u(0)?).ok()?,
                    max_height: u32::try_from(u(1)?).ok()?,
                    max_bytes: usize::try_from(u(2)?).ok()?,
                },
                timeout_ms: u(3)?,
                reencode: match u(4)? {
                    0 => false,
                    1 => true,
                    _ => return None,
                },
            }),
            _ => None,
        }
    }
}

/// An image type the converter reads or writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageType {
    Png = 1,
    Jpeg = 2,
    Gif = 3,
    Webp = 4,
    Bmp = 5,
    Heif = 6,
    Avif = 7,
}

impl ImageType {
    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
            Self::Bmp => "image/bmp",
            Self::Heif => "image/heic",
            Self::Avif => "image/avif",
        }
    }

    pub fn from_code(c: u8) -> Option<Self> {
        Some(match c {
            1 => Self::Png,
            2 => Self::Jpeg,
            3 => Self::Gif,
            4 => Self::Webp,
            5 => Self::Bmp,
            6 => Self::Heif,
            7 => Self::Avif,
            _ => return None,
        })
    }
}

/// Whether `head` (a file's first 12 bytes or more) is an ISO-BMFF HEIF or AVIF image: an
/// `ftyp` box with a HEIF or AVIF major brand. Sniffing only, never decoding.
pub fn heif_type(head: &[u8]) -> Option<ImageType> {
    if head.len() < 12 || &head[4..8] != b"ftyp" {
        return None;
    }
    match &head[8..12] {
        b"avif" | b"avis" => Some(ImageType::Avif),
        b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" | b"mif1" | b"msf1" => {
            Some(ImageType::Heif)
        }
        _ => None,
    }
}

/// Why an image was not prepared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Not an image this converter reads, or damaged.
    Undecodable = 1,
    /// Its header declares more pixels or memory than the converter decodes.
    TooLarge = 2,
    /// A type this converter cannot decode here (HEIF/AVIF on desktop, or where the platform
    /// decoder is unavailable).
    Unsupported = 3,
    /// No encoding fitted the limits before the deadline.
    TooSlow = 4,
}

impl Refusal {
    fn from_code(c: u8) -> Option<Self> {
        Some(match c {
            1 => Self::Undecodable,
            2 => Self::TooLarge,
            3 => Self::Unsupported,
            4 => Self::TooSlow,
            _ => return None,
        })
    }
}

/// A prepared image: `bytes` of type `mime`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub mime: ImageType,
    /// The source type, when it differs from `mime`.
    pub converted_from: Option<ImageType>,
    /// `(from, to)` sizes, upright, when the image was scaled.
    pub resized: Option<((u32, u32), (u32, u32))>,
    pub bytes: Vec<u8>,
}

/// What the converter made of an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageOutcome {
    Prepared(Prepared),
    Refused(Refusal),
}

/// Bytes before an image's data: outcome, type, source type, resized flag, four sizes.
pub const IMAGE_HEADER: usize = 4 + 16;

/// The most bytes [`decode_image`] reads for a result whose base64 is at most `max_base64`.
pub fn image_read_limit(max_base64: usize) -> usize {
    IMAGE_HEADER + max_base64 / 4 * 3 + 3 + 1
}

/// `outcome` on the wire.
pub fn encode_image(outcome: &ImageOutcome) -> Vec<u8> {
    let mut out = Vec::new();
    match outcome {
        ImageOutcome::Refused(r) => {
            out.extend_from_slice(&[0, *r as u8]);
        }
        ImageOutcome::Prepared(p) => {
            out.reserve(IMAGE_HEADER + p.bytes.len() + 1);
            let ((fw, fh), (tw, th)) = p.resized.unwrap_or_default();
            out.extend_from_slice(&[
                1,
                p.mime as u8,
                p.converted_from.map_or(0, |t| t as u8),
                u8::from(p.resized.is_some()),
            ]);
            for n in [fw, fh, tw, th] {
                out.extend_from_slice(&n.to_le_bytes());
            }
            out.extend_from_slice(&p.bytes);
        }
    }
    out.push(COMPLETE);
    out
}

/// Reads [`encode_image`]'s output; at most `max_bytes` of image data.
pub fn decode_image(mut bytes: Vec<u8>, max_bytes: usize) -> Result<ImageOutcome, WireError> {
    if bytes.pop() != Some(COMPLETE) {
        return Err(WireError::Incomplete);
    }
    let bad = |e: &str| WireError::Invalid(e.to_string());
    match bytes.first() {
        Some(0) if bytes.len() == 2 => Refusal::from_code(bytes[1])
            .map(ImageOutcome::Refused)
            .ok_or_else(|| bad("unknown refusal")),
        Some(1) if bytes.len() >= IMAGE_HEADER => {
            let mime = ImageType::from_code(bytes[1]).ok_or_else(|| bad("unknown type"))?;
            let converted_from = match bytes[2] {
                0 => None,
                c => Some(ImageType::from_code(c).ok_or_else(|| bad("unknown source type"))?),
            };
            let n = |i: usize| u32::from_le_bytes(bytes[4 + 4 * i..8 + 4 * i].try_into().unwrap());
            let resized = match bytes[3] {
                0 => None,
                1 => Some(((n(0), n(1)), (n(2), n(3)))),
                _ => return Err(bad("bad resized flag")),
            };
            if bytes.len() - IMAGE_HEADER > max_bytes {
                return Err(bad("image over its limit"));
            }
            bytes.drain(..IMAGE_HEADER);
            Ok(ImageOutcome::Prepared(Prepared {
                mime,
                converted_from,
                resized,
                bytes,
            }))
        }
        _ => Err(bad("bad image header")),
    }
}

/// The oxc release the converter transpiles with (`core/Cargo.toml`; a pidroid-core test checks
/// it against `Cargo.lock`). Part of pidroid-core's transpile cache key.
pub const OXC_VERSION: &str = "0.163.0";

/// What a transpile's output depends on besides oxc: the converter's options and checks
/// (`pidroid-convert` `transpile`). Part of the cache key; change it whenever they change.
pub const TRANSPILE_SCHEME: &str = "pidroid-ext-js/1 esnext no-decorators";

/// The largest source file transpiled (a snapshot file's cap, 512 KiB).
pub const MAX_TRANSPILE_SOURCE: usize = 512 * 1024;
/// The longest path given with a source (a snapshot path: 6 segments of at most 64 bytes).
pub const MAX_TRANSPILE_PATH: usize = 6 * 65;

/// The deepest bracket nesting (`(`, `[`, `{`, counted over the raw text) a file may have.
/// Real code stays far below it; a file above it is refused before it is parsed. Brackets in
/// strings and comments count too, so this is a fast refusal only, not a bound.
pub const MAX_NESTING: usize = 1000;

/// The deepest nesting of `(`, `[` and `{` in `source`, read as raw bytes.
pub fn max_nesting(source: &str) -> usize {
    let (mut depth, mut max) = (0usize, 0usize);
    for b in source.bytes() {
        match b {
            b'(' | b'[' | b'{' => {
                depth += 1;
                max = max.max(depth);
            }
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    max
}

/// The first byte of a transpile's output that holds the JavaScript.
pub const TRANSPILED: u8 = 1;
/// The first byte of a transpile's output that holds the error.
pub const REFUSED: u8 = 0;

/// A transpile's input: `path`, a NUL, then `source`.
pub fn transpile_input(path: &str, source: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(path.len() + 1 + source.len());
    out.extend_from_slice(path.as_bytes());
    out.push(0);
    out.extend_from_slice(source.as_bytes());
    out
}

/// Splits [`transpile_input`]'s bytes into the path and the source (both UTF-8).
pub fn split_transpile_input(input: &[u8]) -> Result<(&str, &str), String> {
    let i = input
        .iter()
        .position(|b| *b == 0)
        .ok_or("transpile input: no path")?;
    fn text(b: &[u8]) -> Result<&str, String> {
        std::str::from_utf8(b).map_err(|e| format!("transpile input: {e}"))
    }
    Ok((text(&input[..i])?, text(&input[i + 1..])?))
}

/// A transpile's outcome on the wire.
pub fn encode_transpiled(outcome: &Result<String, String>) -> Vec<u8> {
    let (tag, text) = match outcome {
        Ok(js) => (TRANSPILED, js),
        Err(e) => (REFUSED, e),
    };
    let mut out = Vec::with_capacity(text.len() + 2);
    out.push(tag);
    out.extend_from_slice(text.as_bytes());
    out.push(COMPLETE);
    out
}

/// The most bytes [`decode_transpiled`] reads for at most `max_out` bytes of JavaScript.
pub fn transpile_read_limit(max_out: usize) -> usize {
    max_out + 2
}

/// Reads [`encode_transpiled`]'s output: the JavaScript (at most `max_out` bytes) or the
/// converter's error.
pub fn decode_transpiled(
    mut bytes: Vec<u8>,
    max_out: usize,
) -> Result<Result<String, String>, WireError> {
    if bytes.pop() != Some(COMPLETE) {
        return Err(WireError::Incomplete);
    }
    if bytes.is_empty() {
        return Err(WireError::Invalid("no transpile outcome".into()));
    }
    let tag = bytes.remove(0);
    if bytes.len() > max_out {
        return Err(WireError::Invalid(format!(
            "{} bytes of output, over {max_out}",
            bytes.len()
        )));
    }
    let text = String::from_utf8(bytes).map_err(|e| WireError::Invalid(e.to_string()))?;
    match tag {
        TRANSPILED => Ok(Ok(text)),
        REFUSED => Ok(Err(text)),
        _ => Err(WireError::Invalid("unknown transpile outcome".into())),
    }
}

/// The most tree tar a bundle reads: 64 MiB, six times the base tree's 10.9 MB (1,272 files raw;
/// the output is about 7.6 MB), and the Android service's own input cap. A larger tar is refused,
/// never cut.
pub const BUNDLE_MAX_INPUT: usize = 64 << 20;

/// How long a bundle may take, the converter's start included: 30 s. A cold build measured 0.81
/// to 0.94 s on the Android emulator; the transpile deadline is 10 s.
pub const BUNDLE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(30);

/// The first byte of a bundle's output that holds the build ([`REFUSED`] holds the error).
pub const BUNDLED: u8 = 2;
/// The first byte of a bundle's output that says why it was not run.
pub const NOT_RUN: u8 = 3;

/// The output of a build the converter could not start on: nothing was built, and nothing is
/// known about the tree.
pub fn encode_not_run(why: &str) -> Vec<u8> {
    let mut out = vec![NOT_RUN];
    out.extend_from_slice(why.as_bytes());
    out.push(COMPLETE);
    out
}

fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
    out.extend_from_slice(b);
}

fn put_strs(out: &mut Vec<u8>, items: &[String]) {
    out.extend_from_slice(&(items.len() as u32).to_le_bytes());
    for s in items {
        put_bytes(out, s.as_bytes());
    }
}

/// A bundle's outcome on the wire: [`BUNDLED`] and the output's entry, its source, the chunks, the
/// report and the inputs (each length a u32, little endian), or [`REFUSED`] and the build's error
/// text; then [`COMPLETE`].
pub fn encode_bundle(outcome: &Result<BuildOutput, String>) -> Vec<u8> {
    let mut out = Vec::new();
    match outcome {
        Err(e) => {
            out.push(REFUSED);
            out.extend_from_slice(e.as_bytes());
        }
        Ok(b) => {
            out.push(BUNDLED);
            put_bytes(&mut out, b.entry.as_bytes());
            put_bytes(&mut out, &b.entry_source);
            out.extend_from_slice(&(b.chunks.len() as u32).to_le_bytes());
            for (name, source) in &b.chunks {
                put_bytes(&mut out, name.as_bytes());
                put_bytes(&mut out, source);
            }
            out.extend_from_slice(&(b.report.len() as u32).to_le_bytes());
            for r in &b.report {
                put_bytes(&mut out, r.name.as_bytes());
                put_strs(&mut out, &r.imports);
                put_strs(&mut out, &r.dynamic_imports);
                match &r.entry_point {
                    None => out.push(0),
                    Some(p) => {
                        out.push(1);
                        put_bytes(&mut out, p.as_bytes());
                    }
                }
                out.extend_from_slice(&(r.modules.len() as u32).to_le_bytes());
                for (path, bytes) in &r.modules {
                    put_bytes(&mut out, path.as_bytes());
                    out.extend_from_slice(&bytes.to_le_bytes());
                }
            }
            put_strs(&mut out, &b.inputs);
            // The converter's peak memory, which [`set_peak`] states.
            out.extend_from_slice(&0u64.to_le_bytes());
        }
    }
    out.push(COMPLETE);
    out
}

/// States in [`encode_bundle`]'s output how much the converter's memory grew by; an output that holds no build is left
/// as it is.
pub fn set_peak(wire: &mut [u8], bytes: u64) {
    let length = wire.len();
    if wire.first() == Some(&BUNDLED) && length >= 10 {
        wire[length - 9..length - 1].copy_from_slice(&bytes.to_le_bytes());
    }
}

/// The most bytes [`decode_bundle`] reads for at most `max_out` bytes of output.
pub fn bundle_read_limit(max_out: usize) -> usize {
    max_out + 2
}

/// A cursor over a bundle's bytes; every read is bounds-checked, and no count allocates more than
/// the bytes left could hold.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bad() -> WireError {
        WireError::Invalid("a bundle output that is cut short".into())
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], WireError> {
        if n > self.0.len() {
            return Err(Self::bad());
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }
    fn u8(&mut self) -> Result<u8, WireError> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, WireError> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().expect("4 bytes"),
        ))
    }
    fn u64(&mut self) -> Result<u64, WireError> {
        Ok(u64::from_le_bytes(
            self.take(8)?.try_into().expect("8 bytes"),
        ))
    }
    fn bytes(&mut self) -> Result<Vec<u8>, WireError> {
        let n = self.u32()? as usize;
        Ok(self.take(n)?.to_vec())
    }
    fn string(&mut self) -> Result<String, WireError> {
        String::from_utf8(self.bytes()?).map_err(|e| WireError::Invalid(e.to_string()))
    }
    /// A count of items that each take at least `min` bytes.
    fn count(&mut self, min: usize) -> Result<usize, WireError> {
        let n = self.u32()? as usize;
        if n > self.0.len() / min {
            return Err(Self::bad());
        }
        Ok(n)
    }
    fn strings(&mut self) -> Result<Vec<String>, WireError> {
        let n = self.count(4)?;
        (0..n).map(|_| self.string()).collect()
    }
}

/// A relative `/`-separated path with no empty, `.` or `..` segment, NUL or backslash.
fn relative_path(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('/')
        && !p.contains(['\\', '\0'])
        && p.split('/').all(|s| !s.is_empty() && s != "." && s != "..")
}

/// `chunks/<name>-<8 letters or digits>.mjs`, where `<name>` is one or more of `[A-Za-z0-9_-]`.
fn chunk_name(n: &str) -> bool {
    let Some(stem) = n
        .strip_prefix("chunks/")
        .and_then(|r| r.strip_suffix(".mjs"))
    else {
        return false;
    };
    let ok = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    match stem.len().checked_sub(9) {
        Some(at) if at >= 1 && stem.is_char_boundary(at) => {
            let (name, hash) = stem.split_at(at);
            name.chars().all(ok)
                && hash.starts_with('-')
                && hash[1..].chars().all(|c| c.is_ascii_alphanumeric())
        }
        _ => false,
    }
}

/// The shape of a build as the converter reports it, checked once at the wire boundary: the entry is
/// `agent.mjs`; chunk names are `chunks/<name>-<hash>.mjs` and unique; the report names, imports and
/// dynamic imports are outputs that exist; every tree path (modules, entry points, inputs) is relative and
/// stays inside the tree. The error names the problem.
pub fn validate_bundle(b: &BuildOutput) -> Result<(), String> {
    let bad = |what: String| Err(format!("the build's output is malformed: {what}"));
    if b.entry != "agent.mjs" {
        return bad(format!("the entry is {:?}, not agent.mjs", b.entry));
    }
    let mut names = std::collections::BTreeSet::from([b.entry.as_str()]);
    for (name, _) in &b.chunks {
        if !chunk_name(name) {
            return bad(format!(
                "the chunk name {name:?} is not chunks/<name>-<hash>.mjs"
            ));
        }
        if !names.insert(name) {
            return bad(format!("the chunk {name:?} is listed twice"));
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for r in &b.report {
        if !names.contains(r.name.as_str()) {
            return bad(format!(
                "the report names {:?}, which is not an output",
                r.name
            ));
        }
        if !seen.insert(r.name.as_str()) {
            return bad(format!("the report lists {:?} twice", r.name));
        }
        for i in r.imports.iter().chain(&r.dynamic_imports) {
            if !names.contains(i.as_str()) {
                return bad(format!(
                    "{:?} imports {i:?}, which is not an output",
                    r.name
                ));
            }
        }
        let tree_paths = r.entry_point.iter().chain(r.modules.iter().map(|(p, _)| p));
        for p in tree_paths {
            // Rolldown's virtual modules (`\0pidroid:surface@a2ui`) lead with a NUL; the rest is checked alike.
            if !relative_path(p.strip_prefix('\0').unwrap_or(p)) {
                return bad(format!(
                    "the module path {p:?} is not a relative path inside the tree"
                ));
            }
        }
    }
    for p in &b.inputs {
        if !relative_path(p) {
            return bad(format!(
                "the input path {p:?} is not a relative path inside the tree"
            ));
        }
    }
    Ok(())
}

/// Reads [`encode_bundle`]'s output: the build (at most `max_out` bytes of output, its shape checked by
/// [`validate_bundle`]; a malformed one is an error text, like a refusal) or the converter's error text.
pub fn decode_bundle(
    mut bytes: Vec<u8>,
    max_out: usize,
) -> Result<Result<BuildOutput, String>, WireError> {
    if bytes.pop() != Some(COMPLETE) {
        return Err(WireError::Incomplete);
    }
    if bytes.len() > max_out {
        return Err(WireError::Invalid(format!(
            "{} bytes of output, over {max_out}",
            bytes.len()
        )));
    }
    let mut r = Reader(&bytes);
    match r
        .u8()
        .map_err(|_| WireError::Invalid("no bundle outcome".into()))?
    {
        REFUSED => String::from_utf8(r.0.to_vec())
            .map(Err)
            .map_err(|e| WireError::Invalid(e.to_string())),
        NOT_RUN => Err(WireError::NotRun(String::from_utf8_lossy(r.0).into_owned())),
        BUNDLED => {
            let entry = r.string()?;
            let entry_source = r.bytes()?;
            let n = r.count(8)?;
            let chunks = (0..n)
                .map(|_| Ok((r.string()?, r.bytes()?)))
                .collect::<Result<Vec<_>, WireError>>()?;
            // A report item is at least 17 bytes (name, two counts, a flag, a count); no capacity is
            // reserved from the count, which comes from the converter's bytes.
            let n = r.count(17)?;
            let mut report = Vec::new();
            for _ in 0..n {
                let name = r.string()?;
                let imports = r.strings()?;
                let dynamic_imports = r.strings()?;
                let entry_point = match r.u8()? {
                    0 => None,
                    1 => Some(r.string()?),
                    _ => return Err(WireError::Invalid("bad bundle report".into())),
                };
                let m = r.count(12)?;
                let modules = (0..m)
                    .map(|_| Ok((r.string()?, r.u64()?)))
                    .collect::<Result<Vec<_>, WireError>>()?;
                report.push(ChunkReport {
                    name,
                    imports,
                    dynamic_imports,
                    entry_point,
                    modules,
                });
            }
            let inputs = r.strings()?;
            r.u64()?;
            if !r.0.is_empty() {
                return Err(WireError::Invalid("bytes after the bundle".into()));
            }
            let build = BuildOutput {
                entry,
                entry_source,
                chunks,
                report,
                inputs,
            };
            Ok(validate_bundle(&build).map(|()| build))
        }
        _ => Err(WireError::Invalid("unknown bundle outcome".into())),
    }
}

/// Why [`decode_bundle_to_dir`] did not write a build.
#[derive(Debug)]
pub enum DecodeError {
    Wire(WireError),
    /// An output file over the most one may be.
    TooLarge {
        name: String,
        bytes: u64,
    },
    Io(io::Error),
}

/// Reads [`encode_bundle`]'s output from `wire` into the empty folder `dir`, writing each output file as it comes, so
/// that nothing but a piece of one is held: the build's file names, the entry first, with the converter's stated peak
/// memory ([`set_peak`]; 0 where none was), or the build's error text. A file
/// may be at most `max_file` bytes, and its name must be one `.mjs` file of `dir`. The report and the inputs are
/// read past. The folder holds the build only when this returns its names; on any failure the caller removes it.
pub fn decode_bundle_to_dir(
    wire: &mut impl Read,
    dir: &Path,
    max_file: u64,
) -> Result<Result<(Vec<String>, u64), String>, DecodeError> {
    let mut wire = Stream(wire);
    match wire.u8()? {
        BUNDLED => {}
        status @ (REFUSED | NOT_RUN) => {
            let text = wire.text()?;
            return match status {
                REFUSED => Ok(Err(text)),
                _ => Err(DecodeError::Wire(WireError::NotRun(text))),
            };
        }
        _ => return Err(invalid("unknown bundle outcome")),
    }
    let mut names = Vec::new();
    names.push(wire.file(dir, max_file)?);
    for _ in 0..wire.u32()? {
        names.push(wire.file(dir, max_file)?);
    }
    // The report: a name, two lists of names, an entry point, and the modules with their sizes.
    for _ in 0..wire.u32()? {
        wire.skip_string()?;
        wire.skip_strings()?;
        wire.skip_strings()?;
        match wire.u8()? {
            0 => {}
            1 => wire.skip_string()?,
            _ => return Err(invalid("bad bundle report")),
        }
        for _ in 0..wire.u32()? {
            wire.skip_string()?;
            wire.skip(8)?;
        }
    }
    wire.skip_strings()?;
    let mut peak = [0; 8];
    wire.fill(&mut peak)?;
    if wire.u8()? != COMPLETE {
        return Err(invalid("bytes after the bundle"));
    }
    match wire.0.read(&mut [0]).map_err(DecodeError::Io)? {
        0 => Ok(Ok((names, u64::from_le_bytes(peak)))),
        _ => Err(invalid("bytes after the bundle")),
    }
}

fn invalid(why: &str) -> DecodeError {
    DecodeError::Wire(WireError::Invalid(why.into()))
}

/// Whether `name` is one `.mjs` file of a folder.
fn output_name(name: &str) -> bool {
    name.len() <= 255
        && !name.starts_with('.')
        && !name.contains(['/', '\\', '\0'])
        && name.ends_with(".mjs")
}

/// A bundle's bytes as they arrive: they end only where the converter stopped.
struct Stream<'a, R>(&'a mut R);

impl<R: Read> Stream<'_, R> {
    fn fill(&mut self, buf: &mut [u8]) -> Result<(), DecodeError> {
        self.0.read_exact(buf).map_err(|e| match e.kind() {
            io::ErrorKind::UnexpectedEof => DecodeError::Wire(WireError::Incomplete),
            _ => DecodeError::Io(e),
        })
    }

    fn u8(&mut self) -> Result<u8, DecodeError> {
        let mut b = [0];
        self.fill(&mut b)?;
        Ok(b[0])
    }

    fn u32(&mut self) -> Result<u32, DecodeError> {
        let mut b = [0; 4];
        self.fill(&mut b)?;
        Ok(u32::from_le_bytes(b))
    }

    /// Passes the next `bytes` bytes to `to`, a piece at a time.
    fn pass(
        &mut self,
        mut bytes: u64,
        mut to: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> Result<(), DecodeError> {
        let mut piece = [0; 8 << 10];
        while bytes > 0 {
            let n = bytes.min(piece.len() as u64) as usize;
            self.fill(&mut piece[..n])?;
            to(&piece[..n]).map_err(DecodeError::Io)?;
            bytes -= n as u64;
        }
        Ok(())
    }

    fn skip(&mut self, bytes: u64) -> Result<(), DecodeError> {
        self.pass(bytes, |_| Ok(()))
    }

    fn skip_string(&mut self) -> Result<(), DecodeError> {
        let n = self.u32()?;
        self.skip(n.into())
    }

    fn skip_strings(&mut self) -> Result<(), DecodeError> {
        for _ in 0..self.u32()? {
            self.skip_string()?;
        }
        Ok(())
    }

    /// A name and its source, written to a new file of `dir`.
    fn file(&mut self, dir: &Path, max_file: u64) -> Result<String, DecodeError> {
        let length = self.u32()? as usize;
        if length > 255 {
            return Err(invalid("an output's name is too long"));
        }
        let mut name = vec![0; length];
        self.fill(&mut name)?;
        let name = String::from_utf8(name).map_err(|_| invalid("an output's name is not text"))?;
        if !output_name(&name) {
            return Err(invalid("an output's name is not a file of the build"));
        }
        let bytes = u64::from(self.u32()?);
        if bytes > max_file {
            return Err(DecodeError::TooLarge { name, bytes });
        }
        let mut file = File::create_new(dir.join(&name)).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => invalid("an output is listed twice"),
            _ => DecodeError::Io(e),
        })?;
        self.pass(bytes, |piece| file.write_all(piece))?;
        Ok(name)
    }

    /// The text of a refusal, up to the closing [`COMPLETE`]: the first 64 KiB of it.
    fn text(&mut self) -> Result<String, DecodeError> {
        const KEPT: usize = 64 << 10;
        let mut piece = [0; 8 << 10];
        let (mut text, mut length, mut last) = (Vec::new(), 0, 0);
        loop {
            let n = match self.0.read(&mut piece) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(DecodeError::Io(e)),
            };
            text.extend_from_slice(&piece[..n.min(KEPT - text.len())]);
            length += n;
            last = piece[n - 1];
        }
        if length == 0 || last != COMPLETE {
            return Err(DecodeError::Wire(WireError::Incomplete));
        }
        if text.len() == length {
            text.pop();
        }
        Ok(String::from_utf8_lossy(&text).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(chunks: &[(&str, &str)]) -> BuildOutput {
        BuildOutput {
            entry: "e0.mjs".into(),
            entry_source: b"the entry".to_vec(),
            chunks: chunks
                .iter()
                .map(|(n, c)| (n.to_string(), c.as_bytes().to_vec()))
                .collect(),
            report: vec![ChunkReport {
                name: "e0.mjs".into(),
                imports: vec!["test.mjs".into()],
                dynamic_imports: vec![],
                entry_point: Some("ext/index.ts".into()),
                modules: vec![("ext/index.ts".into(), 9)],
            }],
            inputs: vec!["ext/index.ts".into()],
        }
    }

    fn to_dir(
        wire: &[u8],
        max_file: u64,
    ) -> (
        tempfile::TempDir,
        Result<Result<(Vec<String>, u64), String>, DecodeError>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let got = decode_bundle_to_dir(&mut &wire[..], dir.path(), max_file);
        (dir, got)
    }

    #[test]
    fn a_build_is_written_file_by_file() {
        let wire = encode_bundle(&Ok(build(&[("test.mjs", "the test")])));
        let (dir, got) = to_dir(&wire, 100);
        let (names, peak) = got.unwrap().unwrap();
        assert_eq!((names, peak), (vec!["e0.mjs".into(), "test.mjs".into()], 0));
        let read = |n: &str| std::fs::read(dir.path().join(n)).unwrap();
        assert_eq!(read("e0.mjs"), b"the entry");
        assert_eq!(read("test.mjs"), b"the test");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn a_build_states_the_converters_peak_memory() {
        let mut wire = encode_bundle(&Ok(build(&[])));
        set_peak(&mut wire, 123);
        assert_eq!(to_dir(&wire, 100).1.unwrap().unwrap().1, 123);
        assert!(decode_bundle(wire, 1000).is_ok());
        let mut refused = encode_bundle(&Err("no, and no again".into()));
        let before = refused.clone();
        set_peak(&mut refused, 123);
        assert_eq!(refused, before);
    }

    #[test]
    fn a_refusal_gives_its_text_and_a_converter_that_did_not_run_says_why() {
        let (_dir, got) = to_dir(&encode_bundle(&Err("it does not build".into())), 100);
        assert_eq!(got.unwrap().unwrap_err(), "it does not build");
        let (_dir, got) = to_dir(&encode_not_run("no limit"), 100);
        assert!(
            matches!(&got, Err(DecodeError::Wire(WireError::NotRun(w))) if w == "no limit"),
            "{got:?}"
        );
    }

    #[test]
    fn a_name_that_is_not_one_output_file_is_refused() {
        for name in [
            "../x.mjs", "a/b.mjs", "x.js", ".mjs", ".x.mjs", "a\\b.mjs", "a\0b.mjs", "e0.mjs",
        ] {
            let (dir, got) = to_dir(&encode_bundle(&Ok(build(&[(name, "x")]))), 100);
            assert!(
                matches!(got, Err(DecodeError::Wire(WireError::Invalid(_)))),
                "{name:?}: {got:?}"
            );
            assert!(!dir.path().parent().unwrap().join("x.mjs").exists());
        }
        let long = format!("{}.mjs", "a".repeat(300));
        let (_dir, got) = to_dir(&encode_bundle(&Ok(build(&[(&long, "x")]))), 100);
        assert!(got.is_err());
    }

    #[test]
    fn a_cut_output_is_incomplete() {
        let wire = encode_bundle(&Ok(build(&[("test.mjs", "the test")])));
        for end in 0..wire.len() {
            let (_dir, got) = to_dir(&wire[..end], 100);
            assert!(
                matches!(got, Err(DecodeError::Wire(WireError::Incomplete))),
                "{end}: {got:?}"
            );
        }
        let mut long = wire.clone();
        long.push(0);
        let (_dir, got) = to_dir(&long, 100);
        assert!(got.is_err(), "bytes after the end: {got:?}");
        let refusal = encode_bundle(&Err("no".into()));
        let (_dir, got) = to_dir(&refusal[..refusal.len() - 1], 100);
        assert!(got.is_err(), "{got:?}");
    }

    #[test]
    fn a_file_over_the_limit_is_refused_with_its_size() {
        let wire = encode_bundle(&Ok(build(&[("test.mjs", "0123456789abcdef")])));
        let (_dir, got) = to_dir(&wire, 15);
        assert!(
            matches!(&got, Err(DecodeError::TooLarge { name, bytes: 16 }) if name == "test.mjs"),
            "{got:?}"
        );
        let (_dir, got) = to_dir(&wire, 16);
        assert!(got.is_ok(), "{got:?}");
    }

    #[test]
    fn ops_roundtrip() {
        for op in [
            Op::Html { max_out: 65536 },
            Op::Image {
                limits: ImageLimits {
                    max_width: 2000,
                    max_height: 1000,
                    max_bytes: 4_718_592,
                },
                timeout_ms: 10_000,
                reencode: false,
            },
            Op::Image {
                limits: ImageLimits {
                    max_width: 2048,
                    max_height: 2048,
                    max_bytes: 16 << 20,
                },
                timeout_ms: 10_000,
                reencode: true,
            },
            Op::Transpile { max_out: 1 << 21 },
            Op::Bundle {
                max_out: 32 << 20,
                memory: 1 << 30,
            },
        ] {
            let (code, params) = op.encode();
            assert_eq!(Op::decode(code, &params), Some(op));
            assert_eq!(Op::code_of(op.name()), code);
        }
        assert_eq!(Op::decode(Op::HTML, &[]), None);
        assert_eq!(Op::decode(Op::IMAGE, &[1, 2, -3, 4, 0]), None);
        assert_eq!(Op::decode(Op::IMAGE, &[1, 2, 3, 4, 2]), None);
        assert_eq!(Op::decode(Op::IMAGE, &[1, 2, 3, 4]), None);
        assert_eq!(Op::decode(9, &[1]), None);
    }

    #[test]
    fn image_roundtrip() {
        for o in [
            ImageOutcome::Refused(Refusal::TooLarge),
            ImageOutcome::Prepared(Prepared {
                mime: ImageType::Jpeg,
                converted_from: Some(ImageType::Heif),
                resized: Some(((4000, 3000), (2000, 1500))),
                bytes: vec![1, 2, 3],
            }),
            ImageOutcome::Prepared(Prepared {
                mime: ImageType::Png,
                converted_from: None,
                resized: None,
                bytes: Vec::new(),
            }),
        ] {
            assert_eq!(decode_image(encode_image(&o), 3).unwrap(), o);
        }
        let mut cut = encode_image(&ImageOutcome::Refused(Refusal::Undecodable));
        cut.pop();
        assert_eq!(decode_image(cut, 3), Err(WireError::Incomplete));
        assert_eq!(decode_image(Vec::new(), 3), Err(WireError::Incomplete));
        assert!(matches!(
            decode_image(vec![1, COMPLETE], 3),
            Err(WireError::Invalid(_))
        ));
        let big = ImageOutcome::Prepared(Prepared {
            mime: ImageType::Png,
            converted_from: None,
            resized: None,
            bytes: vec![0; 4],
        });
        assert!(matches!(
            decode_image(encode_image(&big), 3),
            Err(WireError::Invalid(_))
        ));
    }

    #[test]
    fn transpile_roundtrip() {
        let input = transpile_input("a/index.ts", "let x = 1;");
        assert_eq!(
            split_transpile_input(&input),
            Ok(("a/index.ts", "let x = 1;"))
        );
        assert!(split_transpile_input(b"no-nul").is_err());
        for o in [
            Ok("let x = 1;".to_string()),
            Err("a.ts:1:1: bad".to_string()),
            Ok(String::new()),
        ] {
            assert_eq!(decode_transpiled(encode_transpiled(&o), 20).unwrap(), o);
        }
        let mut cut = encode_transpiled(&Ok("x".into()));
        cut.pop();
        assert_eq!(decode_transpiled(cut, 10), Err(WireError::Incomplete));
        assert_eq!(
            decode_transpiled(Vec::new(), 10),
            Err(WireError::Incomplete)
        );
        assert!(matches!(
            decode_transpiled(encode_transpiled(&Ok("x".repeat(11))), 10),
            Err(WireError::Invalid(_))
        ));
        assert!(matches!(
            decode_transpiled(vec![7, COMPLETE], 10),
            Err(WireError::Invalid(_))
        ));
        assert_eq!(max_nesting("f(a[{}])"), 3);
        assert_eq!(max_nesting(")))(("), 2);
    }

    #[test]
    fn heif_sniffed() {
        let boxed = |brand: &[u8]| [&[0, 0, 0, 0x18][..], b"ftyp", brand].concat();
        assert_eq!(heif_type(&boxed(b"heic")), Some(ImageType::Heif));
        assert_eq!(heif_type(&boxed(b"mif1")), Some(ImageType::Heif));
        assert_eq!(heif_type(&boxed(b"avif")), Some(ImageType::Avif));
        assert_eq!(heif_type(&boxed(b"isom")), None); // an MP4 video
        assert_eq!(heif_type(&[0xFF, 0xD8, 0xFF]), None);
    }

    #[test]
    fn roundtrip() {
        for t in [
            Text {
                text: "aé".into(),
                cut: false,
            },
            Text {
                text: "a".into(),
                cut: true,
            },
            Text {
                text: String::new(),
                cut: false,
            },
            Text {
                text: String::new(),
                cut: true,
            },
        ] {
            assert_eq!(decode(encode(&t), 3).unwrap(), t);
        }
    }

    /// A stream cut short (a crash after part of the text, or nothing at all) is incomplete,
    /// never text.
    #[test]
    fn missing_status_is_incomplete() {
        assert_eq!(decode(Vec::new(), 10), Err(WireError::Incomplete));
        assert_eq!(decode(b"abc".to_vec(), 10), Err(WireError::Incomplete));
        // Truncated mid-character: the last byte is not a status byte.
        assert_eq!(
            decode("aé".as_bytes()[..2].to_vec(), 10),
            Err(WireError::Incomplete)
        );
        let mut full = encode(&Text {
            text: "hello".into(),
            cut: false,
        });
        full.pop();
        assert_eq!(decode(full, 10), Err(WireError::Incomplete));
    }

    #[test]
    fn invalid_finished_stream() {
        assert!(matches!(
            decode(b"abcd\xFE".to_vec(), 3),
            Err(WireError::Invalid(_))
        ));
        assert!(matches!(
            decode(vec![b'a', 0xC3, COMPLETE], 3),
            Err(WireError::Invalid(_))
        ));
    }

    #[test]
    fn bundle_roundtrip() {
        let out = BuildOutput {
            entry: "agent.mjs".into(),
            entry_source: b"import './chunks/a-AbC12345.mjs';".to_vec(),
            chunks: vec![("chunks/a-AbC12345.mjs".into(), vec![0, 1, 2, 255])],
            report: vec![ChunkReport {
                name: "agent.mjs".into(),
                imports: vec!["chunks/a-AbC12345.mjs".into()],
                dynamic_imports: vec![],
                entry_point: Some("src/entry.ts".into()),
                modules: vec![("src/entry.ts".into(), 12)],
            }],
            inputs: vec!["src/entry.ts".into(), "node_modules/x/package.json".into()],
        };
        let wire = encode_bundle(&Ok(out.clone()));
        assert_eq!(decode_bundle(wire.clone(), wire.len()), Ok(Ok(out)));
        assert!(matches!(
            decode_bundle(wire.clone(), 5),
            Err(WireError::Invalid(_))
        ));
        // Every cut-short stream fails cleanly, never panics.
        for n in 0..wire.len() - 1 {
            let mut cut = wire[..n].to_vec();
            cut.push(COMPLETE);
            assert!(decode_bundle(cut, usize::MAX).is_err(), "{n}");
        }
        let refused = encode_bundle(&Err("src/a.ts imports ./b, which is not in the tree".into()));
        assert_eq!(
            decode_bundle(refused, 1000),
            Ok(Err("src/a.ts imports ./b, which is not in the tree".into()))
        );
        assert_eq!(decode_bundle(vec![], 10), Err(WireError::Incomplete));
        // A huge count with no bytes behind it does not allocate.
        let mut lie = vec![BUNDLED, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255];
        lie.push(COMPLETE);
        assert!(decode_bundle(lie, usize::MAX).is_err());
    }

    #[test]
    fn bundle_shape_is_validated() {
        let good = BuildOutput {
            entry: "agent.mjs".into(),
            entry_source: vec![],
            chunks: vec![("chunks/a_b-c-AbC12345.mjs".into(), vec![])],
            report: vec![ChunkReport {
                name: "agent.mjs".into(),
                imports: vec!["chunks/a_b-c-AbC12345.mjs".into()],
                dynamic_imports: vec![],
                entry_point: Some("src/entry.ts".into()),
                modules: vec![
                    ("src/entry.ts".into(), 1),
                    ("\0pidroid:surface@a2ui".into(), 2),
                ],
            }],
            inputs: vec!["src/entry.ts".into()],
        };
        let decode = |b: &BuildOutput| {
            let wire = encode_bundle(&Ok(b.clone()));
            decode_bundle(wire, usize::MAX).expect("well formed bytes")
        };
        assert_eq!(decode(&good), Ok(good.clone()));
        let chunk = |n: &str| {
            let mut b = good.clone();
            b.chunks[0].0 = n.into();
            b.report.clear();
            b
        };
        let mut cases: Vec<(&str, BuildOutput)> = vec![];
        for n in [
            "chunks/../x-AbC12345.mjs",
            "/chunks/a-AbC12345.mjs",
            "chunks/a-AbC1234.mjs",
            "chunks/a-AbC123456.mjs",
            "chunks/-AbC12345.mjs",
            "chunks/a/b-AbC12345.mjs",
            "chunks/a\\b-AbC12345.mjs",
            "chunks/a\0-AbC12345.mjs",
            "chunks/a-AbC12345.js",
            "agent.mjs",
        ] {
            cases.push(("chunk name", chunk(n)));
        }
        let mut b = good.clone();
        b.entry = "other.mjs".into();
        cases.push(("entry", b));
        let mut b = good.clone();
        b.chunks.push(b.chunks[0].clone());
        cases.push(("twice", b));
        let mut b = good.clone();
        b.report[0].name = "chunks/x-AbC12345.mjs".into();
        cases.push(("not an output", b));
        let mut b = good.clone();
        b.report[0].imports = vec!["chunks/x-AbC12345.mjs".into()];
        cases.push(("import of a missing output", b));
        let mut b = good.clone();
        b.report[0].dynamic_imports = vec!["../agent.mjs".into()];
        cases.push(("dynamic import of a missing output", b));
        for p in ["../etc/passwd", "/abs", "a//b", "a\\b", "a\0b", "./a", ""] {
            let mut b = good.clone();
            b.inputs = vec![p.into()];
            cases.push(("input path", b));
            let mut b = good.clone();
            b.report[0].modules = vec![(p.into(), 1)];
            cases.push(("module path", b));
            let mut b = good.clone();
            b.report[0].entry_point = Some(p.into());
            cases.push(("entry point path", b));
        }
        for (what, b) in cases {
            match decode(&b) {
                Err(e) => assert!(e.contains("malformed"), "{what}: {e}"),
                Ok(_) => panic!("{what}: accepted {b:?}"),
            }
        }
    }
    #[test]
    fn unpack_records_read_back_as_written() {
        let records = [
            UnpackRecord::File {
                path: "lib/a.js".into(),
                size: u64::MAX,
            },
            UnpackRecord::Done {
                name: "@s/p".into(),
                version: "1.0.0".into(),
            },
            UnpackRecord::Refused("no".into()),
        ];
        let mut wire = Vec::new();
        for r in &records {
            write_record(&mut wire, r).unwrap();
        }
        let mut wire = wire.as_slice();
        for r in &records {
            assert_eq!(read_record(&mut wire).unwrap(), *r);
        }
        let end = read_record(&mut wire).unwrap_err();
        assert_eq!(end.kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(Op::decode(Op::UNPACK, &[]), Some(Op::Unpack));
        assert_eq!(Op::code_of("unpack"), Op::UNPACK);
    }

    #[test]
    fn a_hostile_unpack_record_is_refused() {
        let kind = |wire: &[u8]| read_record(&mut { wire }).unwrap_err().kind();
        // An unknown tag, a path of 4097 bytes, a name of 257, text that is not UTF-8.
        assert_eq!(kind(&[9]), io::ErrorKind::InvalidData);
        let long = |tag: u8, len: u32| [&[tag][..], &len.to_le_bytes()].concat();
        assert_eq!(kind(&long(1, 4097)), io::ErrorKind::InvalidData);
        assert_eq!(kind(&long(2, 257)), io::ErrorKind::InvalidData);
        assert_eq!(kind(&long(3, u32::MAX)), io::ErrorKind::InvalidData);
        assert_eq!(kind(&[3, 1, 0, 0, 0, 0xFF]), io::ErrorKind::InvalidData);
        let too_long = UnpackRecord::Refused("x".repeat(4097));
        assert!(write_record(&mut Vec::new(), &too_long).is_err());
    }
}
