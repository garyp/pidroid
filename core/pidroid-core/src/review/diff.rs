//! The whole diff of two sets of files, spooled to a file as rows in chunks, so that a screen can show one of any length
//! a chunk at a time (`docs/superpowers/specs/2026-12-29-diffs-of-any-length.md` 4.1). It reads files and decides
//! nothing. Every row's text is untrusted and cleaned with [`clean`].
//!
//! A text is spooled the same way ([`Spool::open_text`]), for a reader of one file as it is: its lines as `context`
//! rows with no mark.
//!
//! A spool is a cache, named by the digest of what it was made from. It holds the rows (a kind byte, a byte that is `>`
//! for a row continuing a line, the text and a newline each), then the index as JSON, then the index's offset and [`MAGIC`]: a file that was not written whole does not end
//! in them.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use similar::udiff::UnifiedHunkHeader;
use similar::{ChangeTag, DiffOp, DiffableStr};

use crate::ext::proposal::clean;

pub(crate) type Files = BTreeMap<String, Vec<u8>>;

/// The version of the rows, their cleaning and the spool's layout. It is part of the digest, so another build's spool is
/// never read. The same digest gives the same rows, except for a file guarded because the app died comparing it (see
/// `write_file`): its rows change when it is compared again, so rows must not be cached by digest alone.
const FORMAT: u32 = 2;

const MAGIC: &[u8; 8] = b"pidiff\r\n";

/// Characters in a row; a longer line takes several rows. It protects frame time: a row is the least a screen can lay
/// out. A starting value, not yet measured on a phone.
pub(crate) const MAX_ROW_CHARS: usize = 2_000;

/// Rows in a chunk. It protects frame time and the size of one message to the app: a chunk is built, highlighted and
/// sent whole. A starting value, not yet measured on a phone.
pub(crate) const CHUNK_ROWS: usize = 200;

/// Bytes of row text in a chunk, at least one row's worth. It protects what [`CHUNK_ROWS`] does, for long rows. A
/// starting value, not yet measured on a phone.
pub(crate) const CHUNK_BYTES: usize = 64 << 10;

/// Files in one page of [`Spool::files`]. It protects the size of one message to the app: an entry is a path and five
/// numbers. A starting value, not measured.
pub(crate) const FILE_PAGE: usize = 200;

/// Lines of both sides together, between the common first lines and the common last ones, that are compared. A longer
/// middle is shown as removed whole and then added whole. It protects CPU time, and is a bound on the input, not on
/// the clock, so that the same two sides always give the same rows. Comparing on x86-64 Linux (release build, one
/// core of a loaded 4-core VM), lines of a few bytes, all of them reordered or drawn from a small set of values, at
/// 300,000 lines: up to 1.1 s; at 200,000: 0.6 s; at 400,000: 1.6 s; at 800,000: 4.4 s. Sides with no line in common
/// take far less. Not measured on a phone.
const MAX_COMPARED_LINES: usize = 300_000;

/// What comparing a pair of files is taken to need beyond the files themselves: [`MEMORY_PER_LINE`] for each line of
/// both sides and [`MEMORY_PER_BYTE`] for each byte. It protects the app's memory (the comparison keeps entries for each
/// line). Peak resident memory over that before [`Spool::open`], on x86-64 Linux (glibc, similar optimised), generated
/// files of 1, 4 and 16 MiB a side, in bytes per line with the line's length: empty lines added 24 to 25 (1 byte), one
/// changed among empty lines 20 to 21 (1), numbered lines added 24 to 29 (7), numbered lines replaced or edited 98 to
/// 124 (8), short repeating lines 20 to 24 (2), code added 27 to 106 (54), code replaced or edited 113 to 132 (54), 200
/// byte lines replaced 112 to 334 (200); one line of 16 MiB, under 3 MiB in all. The two constants together are above
/// every case but for a fixed 2.5 MiB or so, which shows only in files of few lines. Not measured on a phone.
const MEMORY_PER_LINE: u64 = 120;
/// See [`MEMORY_PER_LINE`].
const MEMORY_PER_BYTE: u64 = 1;

/// A comparison estimated to need more than this is guarded: a marker says it is under way, and one found later means
/// the process died in it, so it is not tried again unasked. It protects the app's memory: the system kills an app that
/// takes too much, which may be less than [`memory_budget`]. It is a floor so that a kill that had nothing to do with
/// the comparison does not hide a small file's diff. Not measured on a phone.
const GUARD_FLOOR: u64 = 32 << 20;

/// What bounds comparing a pair of files.
#[derive(Debug, Clone)]
pub(crate) struct Bounds {
    /// A pair estimated to need more is not compared ([`memory_budget`]).
    memory: u64,
    /// The folder of the markers of comparisons under way ([`GUARD_FLOOR`]).
    guard: Option<PathBuf>,
}

impl Bounds {
    pub fn new(memory: u64, guard: PathBuf) -> Self {
        Bounds {
            memory,
            guard: Some(guard),
        }
    }
}

#[cfg(test)]
impl From<u64> for Bounds {
    fn from(memory: u64) -> Self {
        Bounds {
            memory,
            guard: None,
        }
    }
}

/// The memory a comparison may need: a quarter of the device's memory. A fixed share of the total, not what is free at
/// the moment, so that a spool made again has the rows it had. Without a total to read there is no bound.
pub(crate) fn memory_budget() -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|info| budget_of(&info))
        .unwrap_or(u64::MAX)
}

/// [`memory_budget`] from the text of `/proc/meminfo`.
fn budget_of(meminfo: &str) -> Option<u64> {
    let total = meminfo.lines().find_map(|l| l.strip_prefix("MemTotal:"))?;
    let kib: u64 = total.split_whitespace().next()?.parse().ok()?;
    Some(kib.saturating_mul(1024) / 4)
}

/// What comparing `side` is taken to need (see [`MEMORY_PER_LINE`]). A lone carriage return ends a line too.
fn need(side: &str) -> u64 {
    let bytes = side.as_bytes();
    let ends = bytes
        .iter()
        .enumerate()
        .filter(|&(i, &b)| b == b'\n' || (b == b'\r' && bytes.get(i + 1) != Some(&b'\n')))
        .count();
    let unended = usize::from(bytes.last().is_some_and(|&b| b != b'\n' && b != b'\r'));
    ((ends + unended) as u64)
        .saturating_mul(MEMORY_PER_LINE)
        .saturating_add((bytes.len() as u64).saturating_mul(MEMORY_PER_BYTE))
}

/// One line of the diff, or a part of a long one. Its kind is `header`, `hunk`, `added`, `removed`, `context` or
/// `closed` (in place of a file that was not compared because the process died comparing it). The
/// first row of an added or removed line starts with `+` or `-`; the rows that continue it have no mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub kind: &'static str,
    pub text: String,
    /// The second or a later row of a long line.
    pub continued: bool,
}

/// The kinds of [`Row`], each with its byte in the spool.
const KINDS: [(u8, &str); 6] = [
    (b'h', "header"),
    (b'@', "hunk"),
    (b'+', "added"),
    (b'-', "removed"),
    (b' ', "context"),
    // A file left out because the process died while comparing it.
    (b'!', "closed"),
];

/// The kinds of change of a file, as the spool's index numbers them.
const CHANGES: [&str; 3] = ["added", "changed", "deleted"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileEntry {
    /// The path, cleaned.
    pub shown: String,
    /// `added`, `changed` or `deleted`.
    pub change: &'static str,
    /// Lines added; 0 for a file that was not compared.
    pub added: u64,
    /// Lines removed; 0 for a file that was not compared.
    pub removed: u64,
    pub binary: bool,
    /// The chunk that holds the file's first row.
    pub first_chunk: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Summary {
    pub digest: String,
    pub chunks: u64,
    pub rows: u64,
    /// Files too large to compare in the memory there was, or left out after the process died comparing them.
    pub unreadable: u64,
}

/// What a spool keeps beside its rows. It is held in memory while the spool is open: an entry for each file and each
/// chunk, not the rows.
#[derive(Default, Serialize, Deserialize)]
struct Index {
    rows: u64,
    unreadable: u64,
    files: Vec<IndexFile>,
    /// Each chunk's offset and length in bytes.
    chunks: Vec<(u64, u64)>,
}

#[derive(Serialize, Deserialize)]
struct IndexFile {
    shown: String,
    change: u8,
    added: u64,
    removed: u64,
    binary: bool,
    first_chunk: u64,
    unreadable: bool,
    /// The marker that kept the file from being compared.
    #[serde(default)]
    marker: Option<String>,
}

/// Held while a spool is made and while spools are cleared.
static BUILDING: Mutex<()> = Mutex::new(());

pub(crate) struct Spool {
    /// Read through this handle: the spool stays readable whatever happens to its name.
    file: File,
    summary: Summary,
    index: Index,
}

impl Spool {
    /// Opens the spool of these two sides under `dir`, making it first when it is missing or not whole. One spool is
    /// made at a time, which also keeps to one comparison's memory and CPU. `note`, if any, is the first row. A pair of files whose comparison would need more than `memory` bytes is not compared, and a
    /// row says so. Nor is one the process died comparing ([`GUARD_FLOOR`]).
    pub fn open(
        dir: &Path,
        note: Option<&str>,
        old: &Files,
        new: &Files,
        bounds: impl Into<Bounds>,
    ) -> io::Result<Spool> {
        let digest = digest(FORMAT, note, old, new);
        let bounds = bounds.into();
        Spool::made(dir, digest, |file| {
            write_spool(file, note, old, new, &bounds)
        })
    }

    /// Opens the spool of `text`'s lines under `dir`, making it first when it is missing or not whole.
    pub fn open_text(dir: &Path, text: &str) -> io::Result<Spool> {
        Spool::made(dir, text_digest(text), |file| {
            write_rows(file, |w| {
                for line in text.split_terminator('\n') {
                    w.line("context", "", line)?;
                }
                Ok(())
            })
        })
    }

    /// The spool named `digest` under `dir`, written with `write` when it is not there whole.
    fn made(
        dir: &Path,
        digest: String,
        write: impl FnOnce(&mut File) -> io::Result<Index>,
    ) -> io::Result<Spool> {
        if let Ok(spool) = Spool::at(dir, &digest) {
            return Ok(spool);
        }
        let _building = BUILDING.lock().unwrap_or_else(PoisonError::into_inner);
        // Made while this call waited.
        if let Ok(spool) = Spool::at(dir, &digest) {
            return Ok(spool);
        }
        std::fs::create_dir_all(dir)?;
        // Renamed into place when whole; dropped, and so removed, on a failure.
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        let index = write(temp.as_file_mut())?;
        let file = temp.persist(dir.join(&digest)).map_err(|e| e.error)?;
        Ok(Spool::of(file, digest, index))
    }

    /// The whole spool named `digest` under `dir`; an error when there is none.
    pub fn at(dir: &Path, digest: &str) -> io::Result<Spool> {
        let path = spool_path(dir, digest)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such diff spool"))?;
        let file = File::open(path)?;
        let index = read_index(&file)?;
        Ok(Spool::of(file, digest.to_owned(), index))
    }

    fn of(file: File, digest: String, index: Index) -> Spool {
        let summary = Summary {
            digest,
            chunks: index.chunks.len() as u64,
            rows: index.rows,
            unreadable: index.unreadable,
        };
        Spool {
            file,
            summary,
            index,
        }
    }

    /// The shown paths of the files too large to compare.
    pub fn unreadable(&self) -> impl Iterator<Item = &str> {
        let files = self.index.files.iter();
        files.filter(|f| f.unreadable).map(|f| f.shown.as_str())
    }

    /// Whether a file was left out because the process died comparing it.
    pub fn has_closed(&self) -> bool {
        self.index.files.iter().any(|f| f.marker.is_some())
    }

    /// Forgets that the process died comparing the files this spool left out for it, and removes the spool, so that
    /// opening it again compares them.
    pub fn retry(&self, dir: &Path, guard: &Path) {
        // Not while one of them is being compared.
        let _building = BUILDING.lock().unwrap_or_else(PoisonError::into_inner);
        for name in self.index.files.iter().filter_map(|f| f.marker.as_deref()) {
            remove(guard, name);
        }
        remove(dir, &self.summary.digest);
    }

    pub fn summary(&self) -> &Summary {
        &self.summary
    }

    /// The files from number `from`, in path order: at most [`FILE_PAGE`].
    pub fn files(&self, from: u64) -> Vec<FileEntry> {
        let from = usize::try_from(from).unwrap_or(usize::MAX);
        self.index
            .files
            .iter()
            .skip(from)
            .take(FILE_PAGE)
            .map(|f| FileEntry {
                shown: f.shown.clone(),
                change: CHANGES.get(usize::from(f.change)).unwrap_or(&CHANGES[1]),
                added: f.added,
                removed: f.removed,
                binary: f.binary,
                first_chunk: f.first_chunk,
            })
            .collect()
    }

    /// The rows of chunk `n`; none past the end.
    pub fn chunk(&self, n: u64) -> io::Result<Vec<Row>> {
        let found = usize::try_from(n)
            .ok()
            .and_then(|n| self.index.chunks.get(n));
        let Some(&(offset, len)) = found else {
            return Ok(Vec::new());
        };
        let damaged = || io::Error::new(io::ErrorKind::InvalidData, "damaged diff spool");
        // No chunk is longer than its text and three bytes a row.
        if len > (CHUNK_BYTES + 3 * CHUNK_ROWS) as u64 {
            return Err(damaged());
        }
        let mut bytes = vec![0; len as usize];
        self.file.read_exact_at(&mut bytes, offset)?;
        let text = String::from_utf8(bytes).map_err(|_| damaged())?;
        text.split_terminator('\n')
            .map(|line| {
                let (_, kind) = KINDS
                    .iter()
                    .find(|(byte, _)| line.as_bytes().first() == Some(byte))
                    .ok_or_else(damaged)?;
                let continued = match line.as_bytes().get(1) {
                    Some(b' ') => false,
                    Some(b'>') => true,
                    _ => return Err(damaged()),
                };
                Ok(Row {
                    kind,
                    text: line[2..].to_owned(),
                    continued,
                })
            })
            .collect()
    }

    /// The first `rows` rows, or as many of them as fit [`CHUNK_BYTES`].
    pub fn preview(&self, rows: usize) -> io::Result<Vec<Row>> {
        let mut out = Vec::new();
        let mut bytes = 0;
        for n in 0..self.summary.chunks {
            for row in self.chunk(n)? {
                bytes += row.text.len();
                if out.len() == rows || bytes > CHUNK_BYTES {
                    return Ok(out);
                }
                out.push(row);
            }
        }
        Ok(out)
    }
}

/// Where the spool named `digest` is; `None` for what is not a digest.
fn spool_path(dir: &Path, digest: &str) -> Option<PathBuf> {
    let is_digest = digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit());
    is_digest.then(|| dir.join(digest))
}

/// Removes the file named `digest` in `dir` (a spool, or a marker), if it is there. Equal sides have one spool between
/// them.
pub(crate) fn remove(dir: &Path, digest: &str) {
    let Some(path) = spool_path(dir, digest) else {
        return;
    };
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            log::warn!(target: "pidroid::review", "removing a diff's file: {e}");
        }
        _ => {}
    }
}

/// Removes every spool in `dir`, which holds nothing else.
pub(crate) fn clear(dir: &Path) {
    // Not while a spool is being written into it.
    let _building = BUILDING.lock().unwrap_or_else(PoisonError::into_inner);
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            log::warn!(target: "pidroid::review", "removing the diff spools: {e}");
        }
        _ => {}
    }
}

/// The name [`Spool::open`] gives the spool of these.
pub(crate) fn digest_of(note: Option<&str>, old: &Files, new: &Files) -> String {
    digest(FORMAT, note, old, new)
}

/// The name [`Spool::open_text`] gives the spool of `text`.
pub(crate) fn text_digest(text: &str) -> String {
    // The top bit keeps a text's name apart from every diff's.
    let none = Files::new();
    digest(FORMAT | 1 << 31, Some(text), &none, &none)
}

/// [`digest_fields`] of the files of either side.
fn digest(format: u32, note: Option<&str>, old: &Files, new: &Files) -> String {
    let files = paths(old, new).into_iter().map(|path| {
        let (o, n) = (old.get(path), new.get(path));
        (path.as_str(), o.map(Vec::as_slice), n.map(Vec::as_slice))
    });
    digest_fields(format, note, files)
}

/// SHA-256, in hex, over `format`, the note, then each path with its old and new side, each length-prefixed. A missing
/// note, or a side that has no such file, has a length nothing has.
fn digest_fields<'a>(
    format: u32,
    note: Option<&str>,
    files: impl IntoIterator<Item = (&'a str, Option<&'a [u8]>, Option<&'a [u8]>)>,
) -> String {
    let mut sha = Sha256::new();
    sha.update(format.to_le_bytes());
    let mut field = |bytes: Option<&[u8]>| {
        sha.update(bytes.map_or(u64::MAX, |b| b.len() as u64).to_le_bytes());
        sha.update(bytes.unwrap_or_default());
    };
    field(note.map(str::as_bytes));
    for (path, old, new) in files {
        field(Some(path.as_bytes()));
        field(old);
        field(new);
    }
    crate::skills::hex(&sha.finalize())
}

/// The paths of either side, in order.
fn paths<'a>(old: &'a Files, new: &'a Files) -> BTreeSet<&'a String> {
    old.keys().chain(new.keys()).collect()
}

fn read_index(mut file: &File) -> io::Result<Index> {
    let damaged = || io::Error::new(io::ErrorKind::InvalidData, "not a whole diff spool");
    let end = file.metadata()?.len().checked_sub(16).ok_or_else(damaged)?;
    file.seek(SeekFrom::Start(end))?;
    let (mut offset, mut magic) = ([0; 8], [0; 8]);
    file.read_exact(&mut offset)?;
    file.read_exact(&mut magic)?;
    let offset = u64::from_le_bytes(offset);
    if &magic != MAGIC || offset > end {
        return Err(damaged());
    }
    file.seek(SeekFrom::Start(offset))?;
    Ok(serde_json::from_reader(io::BufReader::new(
        file.take(end - offset),
    ))?)
}

fn write_spool(
    file: &mut File,
    note: Option<&str>,
    old: &Files,
    new: &Files,
    bounds: &Bounds,
) -> io::Result<Index> {
    write_rows(file, |w| {
        if let Some(note) = note {
            w.line("context", "", note)?;
        }
        for path in paths(old, new) {
            let (o, n) = (old.get(path), new.get(path));
            if o != n {
                write_file(w, path, o, n, bounds)?;
            }
        }
        Ok(())
    })
}

/// A spool of the rows `rows` writes.
fn write_rows(
    file: &mut File,
    rows: impl FnOnce(&mut Writer<BufWriter<&mut File>>) -> io::Result<()>,
) -> io::Result<Index> {
    let mut w = Writer::new(BufWriter::new(file));
    rows(&mut w)?;
    w.end_run()?;
    w.close_chunk();
    let index = w.index;
    serde_json::to_writer(&mut w.out, &index)?;
    w.out.write_all(&w.offset.to_le_bytes())?;
    w.out.write_all(MAGIC)?;
    w.out.flush()?;
    Ok(index)
}

/// A file's size as a person reads it, in decimal units as Android shows sizes.
fn readable(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..999_950 => format!("{:.1} KB", bytes as f64 / 1e3),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

/// The rows and the index entry of one file that differs.
fn write_file<W: Write>(
    w: &mut Writer<W>,
    path: &str,
    old: Option<&Vec<u8>>,
    new: Option<&Vec<u8>>,
    bounds: &Bounds,
) -> io::Result<()> {
    let a = std::str::from_utf8(old.map_or(&[][..], Vec::as_slice));
    let b = std::str::from_utf8(new.map_or(&[][..], Vec::as_slice));
    let size = |side: Option<&Vec<u8>>| side.map_or(0, |bytes| bytes.len() as u64);
    w.start_file()?;
    let mut entry = IndexFile {
        shown: clean(path),
        change: match (old, new) {
            (None, _) => 0,
            (_, None) => 2,
            _ => 1,
        },
        added: 0,
        removed: 0,
        binary: a.is_err() || b.is_err(),
        first_chunk: 0,
        unreadable: false,
        marker: None,
    };
    let (Ok(a), Ok(b)) = (a, b) else {
        let row = match (old, new) {
            (None, Some(n)) => format!("Binary file {path}, {} bytes", n.len()),
            (Some(o), Some(n)) => {
                format!("Binary file {path}: {} → {} bytes", o.len(), n.len())
            }
            _ => format!("Binary file {path} removed"),
        };
        entry.first_chunk = w.line("context", "", &row)?;
        w.index.files.push(entry);
        return Ok(());
    };
    let needed = need(a).saturating_add(need(b));
    let sizes = format!("{path}, {} → {}", readable(size(old)), readable(size(new)));
    if needed > bounds.memory {
        let row = format!("Too large to compare on this phone: {sizes}");
        return w.left_out(entry, "context", &row);
    }
    let guard = bounds.guard.as_deref().filter(|_| needed > GUARD_FLOOR);
    // Nothing in the size of the files is allocated until the marker is there: the kill may come from that.
    let name = |dir| {
        let (old, new) = (old.map(Vec::as_slice), new.map(Vec::as_slice));
        (dir, marker_name(path, old, new))
    };
    let _under_way = match guard.map(name) {
        Some((dir, name)) if dir.join(&name).exists() => {
            entry.marker = Some(name);
            let row = format!("PiDroid closed while comparing this file: {sizes}");
            return w.left_out(entry, "closed", &row);
        }
        Some((dir, name)) => Marker::make(dir, &name),
        None => None,
    };
    entry.first_chunk = w.line("header", "--- a/", path)?;
    w.line("header", "+++ b/", path)?;
    let (a, b) = (a.tokenize_lines(), b.tokenize_lines());
    for ops in hunks(&a, &b) {
        w.line("hunk", "", &UnifiedHunkHeader::new(&ops).to_string())?;
        for change in ops.iter().flat_map(|op| op.iter_changes(&a, &b)) {
            let (kind, mark) = match change.tag() {
                ChangeTag::Insert => {
                    entry.added += 1;
                    ("added", "+")
                }
                ChangeTag::Delete => {
                    entry.removed += 1;
                    ("removed", "-")
                }
                ChangeTag::Equal => ("context", " "),
            };
            // A lone carriage return ends a line of source too.
            let line = change.value();
            let line = line.strip_suffix('\n').unwrap_or(line);
            let line = line.strip_suffix('\r').unwrap_or(line);
            w.line(kind, mark, line)?;
            if change.missing_newline() {
                w.note("\\ No newline at end of file")?;
            }
        }
    }
    w.index.files.push(entry);
    Ok(())
}

/// The name of the marker of comparing `old` and `new` as `path`.
pub(crate) fn marker_name(path: &str, old: Option<&[u8]>, new: Option<&[u8]>) -> String {
    digest_fields(FORMAT, None, [(path, old, new)])
}

/// A comparison under way: an empty file that goes when the comparison is over, and stays when the process dies.
struct Marker(PathBuf);

impl Marker {
    /// `None`, and the comparison unguarded, when the file cannot be made: that is no reason to show no diff.
    fn make(dir: &Path, name: &str) -> Option<Marker> {
        let path = dir.join(name);
        let made = std::fs::create_dir_all(dir).and_then(|()| File::create(&path));
        match made {
            Ok(_) => Some(Marker(path)),
            Err(e) => {
                log::warn!(target: "pidroid::review", "marking a comparison: {e}");
                None
            }
        }
    }
}

impl Drop for Marker {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.0) {
            log::warn!(target: "pidroid::review", "unmarking a comparison: {e}");
        }
    }
}

/// The hunks of the unified diff of the lines `a` and `b`, with three lines of context. A middle of more than
/// [`MAX_COMPARED_LINES`] is one replacement.
fn hunks<'a>(a: &'a [&'a str], b: &'a [&'a str]) -> Vec<Vec<DiffOp>> {
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let ends = a[prefix..].iter().rev().zip(b[prefix..].iter().rev());
    let suffix = ends.take_while(|(x, y)| x == y).count();
    let (old_len, new_len) = (a.len() - prefix - suffix, b.len() - prefix - suffix);
    if old_len + new_len <= MAX_COMPARED_LINES {
        return similar::TextDiff::configure()
            .diff_slices(a, b)
            .grouped_ops(3);
    }
    let equal = |old_index, new_index, len| DiffOp::Equal {
        old_index,
        new_index,
        len,
    };
    let replace = DiffOp::Replace {
        old_index: prefix,
        old_len,
        new_index: prefix,
        new_len,
    };
    let mut ops = vec![
        equal(0, 0, prefix),
        replace,
        equal(prefix + old_len, prefix + new_len, suffix),
    ];
    ops.retain(|op| !matches!(op, DiffOp::Equal { len: 0, .. }));
    similar::group_diff_ops(ops, 3)
}

/// Writes rows into chunks of at most [`CHUNK_ROWS`] rows and [`CHUNK_BYTES`] bytes. A run of removed and added rows is
/// held back until it ends, to start a chunk of its own if it does not fit the open one: the two are compared word by
/// word where they are drawn together. A run longer than a chunk is cut wherever the chunks end.
struct Writer<W> {
    out: W,
    /// Bytes of rows written.
    offset: u64,
    index: Index,
    chunk_start: u64,
    chunk_rows: usize,
    chunk_bytes: usize,
    /// The run held back: at most a chunk's worth.
    run: Vec<Row>,
    run_bytes: usize,
    /// The run is longer than a chunk, and its rows go straight out.
    long_run: bool,
}

impl<W: Write> Writer<W> {
    fn new(out: W) -> Self {
        Writer {
            out,
            offset: 0,
            index: Index::default(),
            chunk_start: 0,
            chunk_rows: 0,
            chunk_bytes: 0,
            run: Vec::new(),
            run_bytes: 0,
            long_run: false,
        }
    }

    /// Writes `mark` and `body` as one row, or as several when too long, and gives the chunk of the first.
    fn line(&mut self, kind: &'static str, mark: &str, body: &str) -> io::Result<u64> {
        let mut first = None;
        let (mut mark, mut rest) = (mark, body);
        loop {
            let room = MAX_ROW_CHARS - mark.len();
            let end = rest.char_indices().nth(room).map_or(rest.len(), |(i, _)| i);
            let (part, after) = rest.split_at(end);
            let row = Row {
                kind,
                text: format!("{mark}{}", clean(part)),
                continued: first.is_some(),
            };
            if matches!(kind, "added" | "removed") {
                self.change(row)?;
            } else {
                self.end_run()?;
                self.emit(row)?;
            }
            // Meaningless for a row of a run, which may be held back; only a file's first row is asked for, never one.
            first.get_or_insert(self.index.chunks.len() as u64);
            (mark, rest) = ("", after);
            if rest.is_empty() {
                return Ok(first.unwrap_or_default());
            }
        }
    }

    /// The entry of a file that is not compared, with the one row that says so.
    fn left_out(&mut self, mut entry: IndexFile, kind: &'static str, row: &str) -> io::Result<()> {
        entry.first_chunk = self.line(kind, "", row)?;
        entry.unreadable = true;
        self.index.unreadable += 1;
        self.index.files.push(entry);
        Ok(())
    }

    /// Each file starts a chunk, so going to a file's chunk shows its first row at the top.
    fn start_file(&mut self) -> io::Result<()> {
        self.end_run()?;
        self.close_chunk();
        Ok(())
    }

    /// A context row that does not break a run.
    fn note(&mut self, text: &str) -> io::Result<()> {
        let row = Row {
            kind: "context",
            text: text.into(),
            continued: false,
        };
        if self.long_run || !self.run.is_empty() {
            self.change(row)
        } else {
            self.emit(row)
        }
    }

    /// A row of a run.
    fn change(&mut self, row: Row) -> io::Result<()> {
        if self.long_run {
            return self.emit(row);
        }
        self.run_bytes += row.text.len();
        self.run.push(row);
        if self.run.len() > CHUNK_ROWS || self.run_bytes > CHUNK_BYTES {
            self.long_run = true;
            self.write_run()?;
        }
        Ok(())
    }

    fn end_run(&mut self) -> io::Result<()> {
        if self.chunk_rows + self.run.len() > CHUNK_ROWS
            || self.chunk_bytes + self.run_bytes > CHUNK_BYTES
        {
            self.close_chunk();
        }
        self.long_run = false;
        self.write_run()
    }

    fn write_run(&mut self) -> io::Result<()> {
        self.run_bytes = 0;
        for row in std::mem::take(&mut self.run) {
            self.emit(row)?;
        }
        Ok(())
    }

    fn emit(&mut self, row: Row) -> io::Result<()> {
        if self.chunk_rows == CHUNK_ROWS || self.chunk_bytes + row.text.len() > CHUNK_BYTES {
            self.close_chunk();
        }
        let (byte, _) = KINDS
            .iter()
            .find(|(_, kind)| *kind == row.kind)
            .expect("a row kind");
        let continued = if row.continued { b'>' } else { b' ' };
        self.out.write_all(&[*byte, continued])?;
        self.out.write_all(row.text.as_bytes())?;
        self.out.write_all(b"\n")?;
        self.offset += row.text.len() as u64 + 3;
        self.chunk_rows += 1;
        self.chunk_bytes += row.text.len();
        self.index.rows += 1;
        Ok(())
    }

    fn close_chunk(&mut self) {
        if self.chunk_rows > 0 {
            let chunk = (self.chunk_start, self.offset - self.chunk_start);
            self.index.chunks.push(chunk);
            (self.chunk_start, self.chunk_rows, self.chunk_bytes) = (self.offset, 0, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLENTY: u64 = u64::MAX;

    fn files(of: &[(&str, &str)]) -> Files {
        of.iter()
            .map(|(p, t)| (p.to_string(), t.as_bytes().to_vec()))
            .collect()
    }

    fn open(dir: &Path, old: &Files, new: &Files) -> Spool {
        Spool::open(dir, None, old, new, PLENTY).unwrap()
    }

    fn chunks(spool: &Spool) -> Vec<Vec<Row>> {
        (0..spool.summary().chunks)
            .map(|n| {
                let rows = spool.chunk(n).unwrap();
                assert!(!rows.is_empty() && rows.len() <= CHUNK_ROWS);
                assert!(rows.iter().map(|r| r.text.len()).sum::<usize>() <= CHUNK_BYTES);
                assert!(rows.iter().all(|r| r.text.chars().count() <= MAX_ROW_CHARS));
                rows
            })
            .collect()
    }

    fn rows(spool: &Spool) -> Vec<Row> {
        let rows: Vec<Row> = chunks(spool).into_iter().flatten().collect();
        assert_eq!(rows.len() as u64, spool.summary().rows);
        rows
    }

    fn row(kind: &'static str, text: &str) -> Row {
        Row {
            kind,
            text: text.into(),
            continued: false,
        }
    }

    fn is_change(r: &Row) -> bool {
        r.kind == "added" || r.kind == "removed"
    }

    #[test]
    fn a_size_reads_in_the_largest_unit_it_fills() {
        let read = [0, 999, 1_000, 999_949, 999_950, 1_843_201].map(readable);
        assert_eq!(
            read,
            ["0 B", "999 B", "1.0 KB", "999.9 KB", "1.0 MB", "1.8 MB"]
        );
    }

    #[test]
    fn a_change_reads_as_a_unified_diff() {
        let dir = tempfile::tempdir().unwrap();
        let old = files(&[("a.js", "one\ntwo\nthree"), ("same", "x\n")]);
        let new = files(&[("a.js", "one\n\tt\u{202E}wo\r\nthree\n"), ("same", "x\n")]);
        let spool = open(dir.path(), &old, &new);
        assert_eq!(
            rows(&spool),
            [
                row("header", "--- a/a.js"),
                row("header", "+++ b/a.js"),
                row("hunk", "@@ -1,3 +1,3 @@"),
                row("context", " one"),
                row("removed", "-two"),
                row("removed", "-three"),
                row("context", "\\ No newline at end of file"),
                row("added", "+ t\u{FFFD}wo"),
                row("added", "+three"),
            ]
        );
    }

    #[test]
    fn every_line_of_a_long_diff_is_in_some_chunk() {
        let dir = tempfile::tempdir().unwrap();
        let text = |p: char| (0..10_000).map(|i| format!("{p}{i}\n")).collect::<String>();
        let spool = open(
            dir.path(),
            &files(&[("a", &text('o'))]),
            &files(&[("a", &text('n'))]),
        );
        let got: std::collections::HashSet<String> =
            rows(&spool).into_iter().map(|r| r.text).collect();
        for i in 0..10_000 {
            assert!(got.contains(&format!("-o{i}")), "-o{i}");
            assert!(got.contains(&format!("+n{i}")), "+n{i}");
        }
        assert!(spool.chunk(spool.summary().chunks).unwrap().is_empty());
    }

    #[test]
    fn a_long_line_is_split_and_loses_nothing() {
        let dir = tempfile::tempdir().unwrap();
        // Not ASCII, so a row's characters and bytes differ.
        let line = "ab\u{e9}\u{1F600}".repeat(1 << 17);
        let spool = open(dir.path(), &Files::new(), &files(&[("a", &line)]));
        let added: Vec<Row> = rows(&spool)
            .into_iter()
            .filter(|r| r.kind == "added")
            .collect();
        assert!(added.len() > CHUNK_ROWS);
        assert!(added[0].text.starts_with("+ab"));
        assert!(!added[0].continued);
        assert!(added[1..].iter().all(|r| r.continued));
        assert!(!added[1].text.starts_with('+'));
        let whole: String = added.into_iter().map(|r| r.text).collect();
        assert_eq!(whole, format!("+{line}"));
        let entry = &spool.files(0)[0];
        assert_eq!((entry.added, entry.removed), (1, 0));
    }

    /// Replaced blocks of `run` lines of `width` characters, ten unchanged lines apart.
    fn no_run_is_cut(run: usize, width: usize) {
        let dir = tempfile::tempdir().unwrap();
        let text = |side: char| {
            let mut text = String::new();
            for b in 0..40 {
                for i in 0..10 {
                    text += &format!("same {b} {i}\n");
                }
                // Block sizes differ, so that runs meet a chunk's edge at many offsets.
                for i in 0..run - b % 7 {
                    text += &format!("{side} {b} {i} {}\n", "x".repeat(width));
                }
            }
            text
        };
        let spool = open(
            dir.path(),
            &files(&[("a", &text('o'))]),
            &files(&[("a", &text('n'))]),
        );
        let chunks = chunks(&spool);
        assert!(chunks.len() > 3);
        for pair in chunks.windows(2) {
            assert!(
                !(is_change(pair[0].last().unwrap()) && is_change(&pair[1][0])),
                "cut between {:?} and {:?}",
                pair[0].last(),
                pair[1][0]
            );
        }
    }

    #[test]
    fn a_change_run_that_fits_is_not_cut() {
        no_run_is_cut(30, 1);
        // The bytes bound the chunk, not the rows.
        no_run_is_cut(12, 1_900);
    }

    #[test]
    fn a_header_like_source_line_is_removed_not_header() {
        let dir = tempfile::tempdir().unwrap();
        let spool = open(
            dir.path(),
            &files(&[("x", "-- a/x\n")]),
            &files(&[("x", "++ b/x\n")]),
        );
        let got = rows(&spool);
        assert!(got.contains(&row("removed", "--- a/x")), "{got:?}");
        assert!(got.contains(&row("added", "+++ b/x")), "{got:?}");
    }

    #[test]
    fn a_binary_or_empty_file_has_its_rows_and_entry() {
        let dir = tempfile::tempdir().unwrap();
        let mut old = files(&[("gone", "g\n")]);
        old.insert("b".into(), vec![0xFF, 0]);
        old.insert("r".into(), vec![0xFF]);
        let mut new = files(&[("empty", "")]);
        new.insert("b".into(), vec![0xFF]);
        new.insert("n".into(), vec![0xFF; 3]);
        let spool = open(dir.path(), &old, &new);
        let got = rows(&spool);
        for text in [
            "Binary file b: 2 → 1 bytes",
            "Binary file n, 3 bytes",
            "Binary file r removed",
        ] {
            assert!(got.contains(&row("context", text)), "{got:?}");
        }
        assert!(got.contains(&row("header", "+++ b/empty")), "{got:?}");
        let entries: Vec<_> = spool
            .files(0)
            .into_iter()
            .map(|f| (f.shown, f.change, f.added, f.removed, f.binary))
            .collect();
        assert_eq!(
            entries,
            [
                ("b".to_string(), "changed", 0, 0, true),
                ("empty".to_string(), "added", 0, 0, false),
                ("gone".to_string(), "deleted", 0, 1, false),
                ("n".to_string(), "added", 0, 0, true),
                ("r".to_string(), "deleted", 0, 0, true),
            ]
        );
    }

    #[test]
    fn files_are_paged_and_name_their_first_chunk() {
        let dir = tempfile::tempdir().unwrap();
        let new: Files = (0..FILE_PAGE + 5)
            .map(|i| (format!("f{i:04}"), b"x\n".to_vec()))
            .collect();
        let spool = open(dir.path(), &Files::new(), &new);
        assert_eq!(spool.files(0).len(), FILE_PAGE);
        let rest = spool.files(FILE_PAGE as u64);
        assert_eq!(rest.len(), 5);
        assert!(spool.files(u64::MAX).is_empty());
        let chunks = chunks(&spool);
        for entry in rest {
            let header = row("header", &format!("--- a/{}", entry.shown));
            // A file starts its chunk, so a jump to the chunk lands on the file.
            assert_eq!(chunks[entry.first_chunk as usize][0], header);
        }
    }

    #[test]
    fn a_text_is_its_lines_cleaned_and_paged() {
        let dir = tempfile::tempdir().unwrap();
        let long = "\u{e9}".repeat(MAX_ROW_CHARS * 3);
        let text = format!("# a\tb\n\n-x\u{202E}y\n{long}\n{}last", "l\n".repeat(500));
        let spool = Spool::open_text(dir.path(), &text).unwrap();
        let got = rows(&spool);
        assert!(got.iter().all(|r| r.kind == "context"));
        assert_eq!(
            got[..3],
            [
                row("context", "# a b"),
                row("context", ""),
                row("context", "-x\u{FFFD}y")
            ]
        );
        assert_eq!(got[3..6].iter().filter(|r| r.continued).count(), 2);
        assert_eq!(got.last().unwrap().text, "last");
        assert_eq!(got.len(), 3 + 3 + 501);
        assert!(spool.summary().chunks > 1);
        assert!(spool.files(0).is_empty());
        assert_eq!(spool.summary().digest, text_digest(&text));
        // Not the name of a diff of anything.
        assert_ne!(
            text_digest(""),
            digest_of(Some(""), &Files::new(), &Files::new())
        );
    }

    #[test]
    fn the_preview_is_the_first_rows() {
        let dir = tempfile::tempdir().unwrap();
        let text: String = (0..1_000).map(|i| format!("{i}\n")).collect();
        let spool = open(dir.path(), &Files::new(), &files(&[("a", &text)]));
        let all = rows(&spool);
        assert_eq!(
            spool.preview(CHUNK_ROWS + 3).unwrap(),
            all[..CHUNK_ROWS + 3]
        );
        assert_eq!(spool.preview(5_000).unwrap(), all);
        assert!(spool.preview(0).unwrap().is_empty());
    }

    #[test]
    fn a_preview_of_long_rows_is_no_more_than_a_chunk_of_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let text = ("x".repeat(1_999) + "\n").repeat(100);
        let spool = open(dir.path(), &Files::new(), &files(&[("a", &text)]));
        let got = spool.preview(100).unwrap();
        assert!(got.iter().map(|r| r.text.len()).sum::<usize>() <= CHUNK_BYTES);
        assert!(got.len() > 20);
        assert_eq!(got, rows(&spool)[..got.len()]);
    }

    #[test]
    fn a_pair_over_memory_is_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let spool = Spool::open(
            dir.path(),
            None,
            &files(&[("a", "one\ntwo\n")]),
            &files(&[("a", "one\n")]),
            10,
        )
        .unwrap();
        assert_eq!(spool.summary().unreadable, 1);
        assert_eq!(
            rows(&spool),
            [row(
                "context",
                "Too large to compare on this phone: a, 8 B → 4 B"
            )]
        );
    }

    #[test]
    fn another_format_note_or_side_gives_another_digest() {
        let one = files(&[("a", "x")]);
        let base = digest(FORMAT, None, &one, &one);
        assert_eq!(base, digest(FORMAT, None, &one, &one));
        assert_eq!(base.len(), 64);
        assert_ne!(base, digest(FORMAT + 1, None, &one, &one));
        assert_ne!(base, digest(FORMAT, Some(""), &one, &one));
        assert_ne!(base, digest(FORMAT, None, &one, &files(&[("a", "y")])));
        assert_ne!(base, digest(FORMAT, None, &files(&[("a", "y")]), &one));
        assert_ne!(base, digest(FORMAT, None, &one, &files(&[("b", "x")])));
        // An empty file is not a missing one.
        assert_ne!(
            digest(FORMAT, None, &Files::new(), &files(&[("a", "")])),
            digest(FORMAT, None, &files(&[("a", "")]), &files(&[("a", "")]))
        );
    }

    /// Two files that share their first and last five lines. Their middles, `middle` lines a side, have every tenth
    /// line in common.
    fn sharing(middle: usize) -> (Files, Files) {
        let text = |side: &str| {
            let mut text: String = (0..5).map(|i| format!("head{i}\n")).collect();
            for i in 0..middle {
                match i % 10 {
                    5 => text += &format!("shared{i}\n"),
                    _ => text += &format!("{side}{i}\n"),
                }
            }
            (0..5).for_each(|i| text += &format!("tail{i}\n"));
            text
        };
        (files(&[("a", &text("o"))]), files(&[("a", &text("n"))]))
    }

    #[test]
    fn a_middle_within_the_bound_is_compared() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = sharing(MAX_COMPARED_LINES / 2);
        let spool = open(dir.path(), &old, &new);
        assert!(rows(&spool).contains(&row("context", " shared5")));
    }

    #[test]
    fn a_middle_over_the_bound_is_removed_then_added_whole() {
        let dir = tempfile::tempdir().unwrap();
        let middle = MAX_COMPARED_LINES / 2 + 1;
        let (old, new) = sharing(middle);
        let spool = open(dir.path(), &old, &new);
        let got = rows(&spool);
        let n = middle + 6;
        assert_eq!(got[2], row("hunk", &format!("@@ -3,{n} +3,{n} @@")));
        assert_eq!(
            got[3..6],
            [2, 3, 4].map(|i| row("context", &format!(" head{i}")))
        );
        let (removed, rest) = got[6..].split_at(middle);
        let (added, context) = rest.split_at(middle);
        assert!(removed.iter().all(|r| r.kind == "removed"));
        assert!(added.iter().all(|r| r.kind == "added"));
        assert_eq!(removed[5], row("removed", "-shared5"));
        assert_eq!(added[5], row("added", "+shared5"));
        assert_eq!(
            context,
            [0, 1, 2].map(|i| row("context", &format!(" tail{i}")))
        );
        let entry = &spool.files(0)[0];
        assert_eq!((entry.added, entry.removed), (middle as u64, middle as u64));
    }

    #[test]
    fn a_spool_is_read_through_the_file_it_opened() {
        let dir = tempfile::tempdir().unwrap();
        let spool = open(dir.path(), &Files::new(), &files(&[("a", "x\n")]));
        let before = rows(&spool);
        let path = dir.path().join(&spool.summary().digest);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(rows(&spool), before);
        std::fs::write(&path, "another").unwrap();
        assert_eq!(rows(&spool), before);
    }

    #[test]
    fn a_missing_spool_is_built_once_however_many_open_it() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let text: String = (0..20_000).map(|i| format!("{i}\n")).collect();
        let new = files(&[("a", &text)]);
        let barrier = std::sync::Barrier::new(8);
        let built: BTreeSet<u64> = std::thread::scope(|scope| {
            let opens: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        let spool = open(dir.path(), &Files::new(), &new);
                        let path = dir.path().join(&spool.summary().digest);
                        std::fs::metadata(path).unwrap().ino()
                    })
                })
                .collect();
            // Each build renames a new file into place, so one build leaves one file for all to see.
            opens.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(built.len(), 1, "{built:?}");
    }

    #[test]
    fn a_note_is_the_first_row() {
        let dir = tempfile::tempdir().unwrap();
        let new = files(&[("a", "x\n")]);
        let note = Some("Compared with\u{202E} 1.0.0.");
        let spool = Spool::open(dir.path(), note, &Files::new(), &new, PLENTY).unwrap();
        let got = rows(&spool);
        assert_eq!(got[0], row("context", "Compared with\u{FFFD} 1.0.0."));
        assert_eq!(got[1], row("header", "--- a/a"));
    }

    fn unreadable(old: &str, new: &str, memory: u64) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (files(&[("a", old)]), files(&[("a", new)]));
        let spool = Spool::open(dir.path(), None, &old, &new, memory).unwrap();
        assert_eq!(
            spool.summary().unreadable,
            spool.unreadable().count() as u64
        );
        spool.unreadable().map(str::to_owned).collect()
    }

    #[test]
    fn what_a_pair_needs_grows_with_its_lines_and_its_bytes() {
        let code = "x".repeat(49) + "\n";
        // 1,000 lines in 50 KB.
        assert!(unreadable("", &code.repeat(1_000), 200_000).is_empty());
        // As many lines as bytes.
        assert_eq!(unreadable("", &"\n".repeat(10_000), 200_000), ["a"]);
        assert_eq!(unreadable("", &"\r".repeat(10_000), 200_000), ["a"]);
        // One line: its bytes alone.
        assert!(unreadable("", &"x".repeat(100_000), 200_000).is_empty());
        assert_eq!(unreadable("", &"x".repeat(300_000), 200_000), ["a"]);
    }

    #[test]
    fn the_memory_budget_is_a_quarter_of_the_total() {
        let info = "MemTotal:        4000 kB\nMemFree: 9 kB\nMemAvailable:    1 kB\n";
        assert_eq!(budget_of(info), Some(1_024_000));
        assert_eq!(budget_of("MemFree: 9 kB\n"), None);
        assert!(memory_budget() > 0);
    }

    #[test]
    fn a_whole_spool_opens_by_its_digest() {
        let dir = tempfile::tempdir().unwrap();
        let spool = open(dir.path(), &Files::new(), &files(&[("a", "x\n")]));
        let digest = spool.summary().digest.clone();
        let again = Spool::at(dir.path(), &digest).unwrap();
        assert_eq!(again.summary(), spool.summary());
        assert_eq!(rows(&again), rows(&spool));
        std::fs::write(dir.path().join(&digest), "half").unwrap();
        assert!(Spool::at(dir.path(), &digest).is_err());
        assert!(Spool::at(dir.path(), &"0".repeat(64)).is_err());
        assert!(Spool::at(dir.path(), "../x").is_err());
    }

    #[test]
    fn one_spool_is_removed_by_its_digest() {
        let dir = tempfile::tempdir().unwrap();
        let one = open(dir.path(), &Files::new(), &files(&[("a", "x\n")]));
        let two = open(dir.path(), &Files::new(), &files(&[("a", "y\n")]));
        remove(dir.path(), &one.summary().digest);
        assert!(Spool::at(dir.path(), &one.summary().digest).is_err());
        assert!(!two.chunk(0).unwrap().is_empty());
        // Nothing there is fine.
        remove(dir.path(), &one.summary().digest);
        remove(dir.path(), "");
        assert!(dir.path().exists());
    }

    #[test]
    fn a_half_written_spool_is_made_again() {
        let dir = tempfile::tempdir().unwrap();
        let new = files(&[("a", &"line\n".repeat(500))]);
        let spool = open(dir.path(), &Files::new(), &new);
        let all = rows(&spool);
        let path = dir.path().join(&spool.summary().digest);
        let len = std::fs::metadata(&path).unwrap().len();
        for keep in [0, 7, len / 2, len - 1] {
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_len(keep)
                .unwrap();
            assert_eq!(rows(&open(dir.path(), &Files::new(), &new)), all, "{keep}");
        }
        std::fs::remove_file(&path).unwrap();
        assert!(spool.chunk(0).is_err());
        assert_eq!(rows(&open(dir.path(), &Files::new(), &new)), all);
    }

    #[test]
    fn clear_removes_spools() {
        let dir = tempfile::tempdir().unwrap();
        let spools = dir.path().join("diffs");
        let spool = open(&spools, &Files::new(), &files(&[("a", "x\n")]));
        open(&spools, &Files::new(), &files(&[("a", "y\n")]));
        assert_eq!(std::fs::read_dir(&spools).unwrap().count(), 2);
        clear(&spools);
        assert!(Spool::at(&spools, &spool.summary().digest).is_err());
        assert!(std::fs::read_dir(&spools).map_or(0, Iterator::count) == 0);
        // Nothing there is fine.
        clear(&dir.path().join("none"));
    }

    /// A new file of empty lines, over [`GUARD_FLOOR`] by the estimate.
    fn big() -> Files {
        files(&[("big", &"\n".repeat(290_000))])
    }

    fn guarded(guard: &Path) -> Bounds {
        Bounds::new(PLENTY, guard.to_owned())
    }

    fn entries(dir: &Path) -> Vec<String> {
        let Ok(found) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        found
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    fn mark(guard: &Path, path: &str, old: &Files, new: &Files) {
        std::fs::create_dir_all(guard).unwrap();
        let name = marker_name(
            path,
            old.get(path).map(Vec::as_slice),
            new.get(path).map(Vec::as_slice),
        );
        std::fs::write(guard.join(name), "").unwrap();
    }

    /// Notes the markers there are while the first row is written.
    struct Watching<'a> {
        guard: &'a Path,
        seen: Vec<String>,
    }

    impl Write for Watching<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.seen.is_empty() {
                self.seen = entries(self.guard);
            }
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_big_pair_is_marked_while_it_is_compared() {
        let dir = tempfile::tempdir().unwrap();
        let guard = dir.path().join("guard");
        let (old, new) = (Files::new(), big());
        let mut w = Writer::new(Watching {
            guard: &guard,
            seen: Vec::new(),
        });
        write_file(&mut w, "big", None, new.get("big"), &guarded(&guard)).unwrap();
        w.end_run().unwrap();
        assert_eq!(
            w.out.seen,
            [marker_name(
                "big",
                old.get("big").map(Vec::as_slice),
                new.get("big").map(Vec::as_slice)
            )]
        );
        assert!(entries(&guard).is_empty(), "removed after");
    }

    #[test]
    fn a_small_pair_is_not_marked_and_never_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let guard = dir.path().join("guard");
        let new = files(&[("a", "x\n")]);
        Spool::open(
            &dir.path().join("diffs"),
            None,
            &Files::new(),
            &new,
            guarded(&guard),
        )
        .unwrap();
        assert!(!guard.exists());
        mark(&guard, "a", &Files::new(), &new);
        let other = files(&[("a", "x\n"), ("b", "y\n")]);
        let spool = Spool::open(
            &dir.path().join("diffs"),
            None,
            &Files::new(),
            &other,
            guarded(&guard),
        )
        .unwrap();
        assert_eq!(spool.summary().unreadable, 0);
    }

    #[test]
    fn a_pair_the_process_died_comparing_is_left_out_until_retried() {
        let dir = tempfile::tempdir().unwrap();
        let (guard, diffs) = (dir.path().join("guard"), dir.path().join("diffs"));
        let new = big();
        mark(&guard, "big", &Files::new(), &new);
        let open = || Spool::open(&diffs, None, &Files::new(), &new, guarded(&guard)).unwrap();
        let spool = open();
        assert_eq!(
            rows(&spool),
            [row(
                "closed",
                "PiDroid closed while comparing this file: big, 0 B → 290.0 KB"
            )]
        );
        assert_eq!(spool.summary().unreadable, 1);
        assert_eq!(spool.unreadable().collect::<Vec<_>>(), ["big"]);
        assert!(spool.has_closed());
        assert_eq!(entries(&guard).len(), 1, "kept until the user asks");

        // The spool keeps the marker's name.
        let again = Spool::at(&diffs, &spool.summary().digest).unwrap();
        again.retry(&diffs, &guard);
        assert!(entries(&guard).is_empty());
        let spool = open();
        assert!(!spool.has_closed());
        assert_eq!(spool.summary().unreadable, 0);
        assert!(spool.summary().rows > 290_000);
        assert!(entries(&guard).is_empty());
    }

    #[test]
    fn a_marker_that_cannot_be_made_does_not_stop_the_comparison() {
        let dir = tempfile::tempdir().unwrap();
        let guard = dir.path().join("guard");
        std::fs::write(&guard, "a file, not a folder").unwrap();
        let spool = Spool::open(
            &dir.path().join("diffs"),
            None,
            &Files::new(),
            &big(),
            guarded(&guard),
        )
        .unwrap();
        assert_eq!(spool.summary().unreadable, 0);
    }
}
