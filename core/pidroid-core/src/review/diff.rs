//! The whole diff of two sets of files, spooled to a file as rows in chunks, so that a screen can show one of any length
//! a chunk at a time (`docs/superpowers/specs/2026-12-29-diffs-of-any-length.md` 4.1). It reads files and decides
//! nothing. Every row's text is untrusted and cleaned with [`clean`].
//!
//! A spool is a cache, named by the digest of its two sides. It holds the rows (a kind byte, the text and a newline
//! each), then the index as JSON, then the index's offset and [`MAGIC`]: a file that was not written whole does not end
//! in them.

#![cfg_attr(not(test), allow(dead_code))]

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use similar::ChangeTag;

use crate::ext::proposal::{clean, DIFF_TIMEOUT};

pub(crate) type Files = BTreeMap<String, Vec<u8>>;

/// The version of the rows, their cleaning and the spool's layout. It is part of the digest, so another build's spool is
/// never read.
const FORMAT: u32 = 1;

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

/// The memory that comparing a pair of files takes beyond the files themselves, as a multiple of their two sizes
/// together. It protects the app's memory. The worst measured, rounded up: 24.01, for 1 MiB of empty lines added (the
/// comparison keeps an entry for each line, so short lines cost most). Peak resident memory over that before
/// [`Spool::open`], release build on x86-64 Linux (glibc), generated files of 1, 4 and 16 MiB a side: empty lines added
/// 24, one in the middle of empty lines changed 20, short distinct lines 14 to 16, short repeating lines 10 to 11, lines
/// of code about 2, one line 0.2 or less. Not measured on a phone.
const MEMORY_FACTOR: u64 = 25;

/// One line of the diff, or a part of a long one. Its kind is `header`, `hunk`, `added`, `removed` or `context`. The
/// first row of an added or removed line starts with `+` or `-`; the rows that continue it have no mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub kind: &'static str,
    pub text: String,
}

/// The kinds of [`Row`], each with its byte in the spool.
const KINDS: [(u8, &str); 5] = [
    (b'h', "header"),
    (b'@', "hunk"),
    (b'+', "added"),
    (b'-', "removed"),
    (b' ', "context"),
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
    /// Files too large to compare in the memory there was.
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
}

pub(crate) struct Spool {
    path: PathBuf,
    summary: Summary,
    index: Index,
}

impl Spool {
    /// Opens the spool of these two sides under `dir`, making it first when it is missing or not whole. `memory` is the
    /// bytes available: a pair of files that does not fit them when compared is not compared, and a row says so.
    pub fn open(dir: &Path, old: &Files, new: &Files, memory: u64) -> io::Result<Spool> {
        let digest = digest(FORMAT, old, new);
        let path = dir.join(&digest);
        let index = match read_index(&path) {
            Ok(index) => index,
            Err(_) => {
                std::fs::create_dir_all(dir)?;
                // Renamed into place when whole; dropped, and so removed, on a failure.
                let mut temp = tempfile::NamedTempFile::new_in(dir)?;
                let index = write_spool(temp.as_file_mut(), old, new, memory)?;
                temp.persist(&path).map_err(|e| e.error)?;
                index
            }
        };
        let summary = Summary {
            digest,
            chunks: index.chunks.len() as u64,
            rows: index.rows,
            unreadable: index.unreadable,
        };
        Ok(Spool {
            path,
            summary,
            index,
        })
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
        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(offset))?;
        let mut bytes = Vec::new();
        file.take(len).read_to_end(&mut bytes)?;
        let damaged = || io::Error::new(io::ErrorKind::InvalidData, "damaged diff spool");
        if bytes.len() as u64 != len {
            return Err(damaged());
        }
        let text = String::from_utf8(bytes).map_err(|_| damaged())?;
        text.split_terminator('\n')
            .map(|line| {
                let (_, kind) = KINDS
                    .iter()
                    .find(|(byte, _)| line.as_bytes().first() == Some(byte))
                    .ok_or_else(damaged)?;
                Ok(Row {
                    kind,
                    text: line[1..].to_owned(),
                })
            })
            .collect()
    }

    /// The first `rows` rows.
    pub fn preview(&self, rows: usize) -> io::Result<Vec<Row>> {
        let mut out = Vec::new();
        for n in 0..self.summary.chunks {
            if out.len() >= rows {
                break;
            }
            out.extend(self.chunk(n)?);
        }
        out.truncate(rows);
        Ok(out)
    }
}

/// Removes every spool in `dir`, which holds nothing else.
pub(crate) fn clear(dir: &Path) {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            log::warn!(target: "pidroid::review", "removing the diff spools: {e}");
        }
        _ => {}
    }
}

/// SHA-256, in hex, over `format`, then each path with its old and new side, each length-prefixed. A side that has no
/// such file has a length no file has.
fn digest(format: u32, old: &Files, new: &Files) -> String {
    let mut sha = Sha256::new();
    sha.update(format.to_le_bytes());
    let mut field = |bytes: Option<&[u8]>| {
        sha.update(bytes.map_or(u64::MAX, |b| b.len() as u64).to_le_bytes());
        sha.update(bytes.unwrap_or_default());
    };
    for path in paths(old, new) {
        field(Some(path.as_bytes()));
        field(old.get(path).map(Vec::as_slice));
        field(new.get(path).map(Vec::as_slice));
    }
    crate::skills::hex(&sha.finalize())
}

/// The paths of either side, in order.
fn paths<'a>(old: &'a Files, new: &'a Files) -> BTreeSet<&'a String> {
    old.keys().chain(new.keys()).collect()
}

fn read_index(path: &Path) -> io::Result<Index> {
    let damaged = || io::Error::new(io::ErrorKind::InvalidData, "not a whole diff spool");
    let mut file = File::open(path)?;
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

fn write_spool(file: &mut File, old: &Files, new: &Files, memory: u64) -> io::Result<Index> {
    let mut w = Writer {
        out: BufWriter::new(file),
        offset: 0,
        index: Index::default(),
        chunk_start: 0,
        chunk_rows: 0,
        chunk_bytes: 0,
        run: Vec::new(),
        run_bytes: 0,
        long_run: false,
    };
    for path in paths(old, new) {
        let (o, n) = (old.get(path), new.get(path));
        if o != n {
            write_file(&mut w, path, o, n, memory)?;
        }
    }
    w.end_run()?;
    w.close_chunk();
    let index = w.index;
    serde_json::to_writer(&mut w.out, &index)?;
    w.out.write_all(&w.offset.to_le_bytes())?;
    w.out.write_all(MAGIC)?;
    w.out.flush()?;
    Ok(index)
}

/// The rows and the index entry of one file that differs.
fn write_file<W: Write>(
    w: &mut Writer<W>,
    path: &str,
    old: Option<&Vec<u8>>,
    new: Option<&Vec<u8>>,
    memory: u64,
) -> io::Result<()> {
    let a = std::str::from_utf8(old.map_or(&[][..], Vec::as_slice));
    let b = std::str::from_utf8(new.map_or(&[][..], Vec::as_slice));
    let size = |side: Option<&Vec<u8>>| side.map_or(0, |bytes| bytes.len() as u64);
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
    if (size(old) + size(new)).saturating_mul(MEMORY_FACTOR) > memory {
        let row = format!(
            "Too large to compare on this phone: {path}, {} → {} bytes",
            size(old),
            size(new)
        );
        entry.first_chunk = w.line("context", "", &row)?;
        w.index.unreadable += 1;
        w.index.files.push(entry);
        return Ok(());
    }
    entry.first_chunk = w.line("header", "--- a/", path)?;
    w.line("header", "+++ b/", path)?;
    let diff = similar::TextDiff::configure()
        .timeout(DIFF_TIMEOUT)
        .diff_lines(a, b);
    for hunk in diff.unified_diff().context_radius(3).iter_hunks() {
        w.line("hunk", "", &hunk.header().to_string())?;
        for change in hunk.iter_changes() {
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

    /// A context row that does not break a run.
    fn note(&mut self, text: &str) -> io::Result<()> {
        let row = Row {
            kind: "context",
            text: text.into(),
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
        self.out.write_all(&[*byte])?;
        self.out.write_all(row.text.as_bytes())?;
        self.out.write_all(b"\n")?;
        self.offset += row.text.len() as u64 + 2;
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
        Spool::open(dir, old, new, PLENTY).unwrap()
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
        }
    }

    fn is_change(r: &Row) -> bool {
        r.kind == "added" || r.kind == "removed"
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
            assert!(chunks[entry.first_chunk as usize].contains(&header));
        }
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
    fn a_pair_over_memory_is_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let spool = Spool::open(
            dir.path(),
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
                "Too large to compare on this phone: a, 8 → 4 bytes"
            )]
        );
    }

    #[test]
    fn another_format_or_side_gives_another_digest() {
        let one = files(&[("a", "x")]);
        let base = digest(FORMAT, &one, &one);
        assert_eq!(base, digest(FORMAT, &one, &one));
        assert_eq!(base.len(), 64);
        assert_ne!(base, digest(FORMAT + 1, &one, &one));
        assert_ne!(base, digest(FORMAT, &one, &files(&[("a", "y")])));
        assert_ne!(base, digest(FORMAT, &files(&[("a", "y")]), &one));
        assert_ne!(base, digest(FORMAT, &one, &files(&[("b", "x")])));
        // An empty file is not a missing one.
        assert_ne!(
            digest(FORMAT, &Files::new(), &files(&[("a", "")])),
            digest(FORMAT, &files(&[("a", "")]), &files(&[("a", "")]))
        );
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
        assert!(spool.chunk(0).is_err());
        assert!(std::fs::read_dir(&spools).map_or(0, Iterator::count) == 0);
        // Nothing there is fine.
        clear(&dir.path().join("none"));
    }
}
