//! `vfs_grep_file`: the per-file search of the fs-search built-in's `grep` (plan 1d Task 7, F15).
//!
//! The agent chooses the pattern, so it runs here, on the `regex` crate (ripgrep's engine,
//! linear in the input: no catastrophic backtracking), not on QuickJS's backtracking `RegExp`,
//! which a pattern such as `(a+)+$` could hold past the CPU budget and poison the runtime. The
//! compiled program is bounded by `size_limit`/`dfa_size_limit`.
//!
//! As pi-coding-agent 1.12.0's `grep` (`dist/core/tools/grep.js`, `truncate.js`): the pattern
//! runs on the whole line, and only the text shown is cut, to [`GREP_MAX_LINE_LENGTH`] UTF-16
//! code units (never splitting a surrogate pair); only the line terminator is stripped; context
//! lines surround each match, a match inside the last allowed match's trailing context shows as
//! context, and only another match proves that the limit cut results off. A match past what the
//! head shows is shown in a window around it.
//!
//! A file is read line by line, so it may be of any size: the memory held is one line (up to
//! [`MAX_GREP_LINE_BYTES`]; a longer one is not searched and is reported) and the lines of
//! context. `/shared` files are the exception: the provider returns the whole file, so one over
//! [`shared::MAX_SHARED_READ`] is skipped, and so is one the `/shared` reader budget has no room
//! for beside the other reads. Binary files (a NUL in the first 8 KiB) are skipped.
//! An aborted call stops reading. The call reads the file through the same authorization as
//! `vfs_open_reader` (`fs:<mount>:read`).

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Cursor, Read};

use regex::{Regex, RegexBuilder};
use serde::Deserialize;
use serde_json::{json, Value};

use super::ops::open_nofollow;
use super::{parse_args, readers, shared, FsError, Resolved, Vfs};
use crate::broker::capability::FsOp;
use crate::host_args::{lenient, safe_uint};

/// The longest line searched, its terminator not counted. It protects the core process's
/// memory, as one line is held whole: searching a line of this length raises the peak RSS by
/// 32-36 MiB, or by 128 MiB when none of it is valid UTF-8 and it is searched as a copy with
/// replacement characters (measured on x86_64 Linux).
pub const MAX_GREP_LINE_BYTES: usize = 32 << 20;
/// Bytes first reserved and asked for when a `/shared` provider states size 0 (empty, or not
/// known), so such a file costs the reader budget little unless it turns out larger.
const UNSIZED_SHARED_READ: u64 = 64 << 10;
/// Bytes read between two looks at whether the call was aborted.
const ABORT_CHECK_BYTES: usize = 1 << 20;
/// Units a window of a line shows before its match.
const WINDOW_LEAD_UNITS: usize = 100;
/// pi-coding-agent 1.6.1 `truncate.js` `GREP_MAX_LINE_LENGTH`.
pub const GREP_MAX_LINE_LENGTH: usize = 500;
/// Most matches one call returns.
pub const MAX_GREP_MATCHES: u64 = 1000;
/// Most context lines on each side of a match.
pub const MAX_GREP_CONTEXT: u64 = 100;
/// Most UTF-8 bytes of line text one call returns; lines past it are counted, not returned.
pub const MAX_GREP_TEXT_BYTES: u64 = 64 * 1024;
/// The compiled program's and the lazy DFA's size limits.
const REGEX_SIZE_LIMIT: usize = 1 << 20;
const REGEX_DFA_SIZE_LIMIT: usize = 2 << 20;
/// Bytes checked for a NUL.
const BINARY_SNIFF: usize = 8 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GrepArgs {
    path: String,
    pattern: String,
    #[serde(default)]
    ignore_case: bool,
    #[serde(default)]
    literal: bool,
    #[serde(default, deserialize_with = "opt_uint")]
    context: Option<u64>,
    #[serde(deserialize_with = "safe_uint")]
    max_matches: u64,
    #[serde(default, deserialize_with = "opt_uint")]
    max_bytes: Option<u64>,
    #[serde(default, deserialize_with = "lenient")]
    call: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    abort_id: Option<String>,
}

fn opt_uint<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    crate::host_args::opt_safe_uint(d)
}

/// The regex for `pattern`: escaped when `literal`, case-insensitive when `ignore_case`;
/// `invalid` with "Invalid regex: …" when it does not compile within the size limits.
pub fn compile(pattern: &str, ignore_case: bool, literal: bool) -> Result<Regex, FsError> {
    let source = if literal {
        regex::escape(pattern)
    } else {
        pattern.to_owned()
    };
    RegexBuilder::new(&source)
        .case_insensitive(ignore_case)
        .size_limit(REGEX_SIZE_LIMIT)
        .dfa_size_limit(REGEX_DFA_SIZE_LIMIT)
        .build()
        .map_err(|e| FsError::invalid(format!("Invalid regex: {e}")))
}

/// The last compiled pattern: one `grep` calls this once per file with the same pattern.
static LAST: std::sync::Mutex<Option<(PatternKey, Regex)>> = std::sync::Mutex::new(None);

/// A pattern and its `ignoreCase` and `literal` flags.
type PatternKey = (String, bool, bool);

/// [`compile`], reusing the last pattern's program (a `Regex` clone shares it).
fn cached(pattern: &str, ignore_case: bool, literal: bool) -> Result<Regex, FsError> {
    let key = (pattern.to_owned(), ignore_case, literal);
    if let Some((k, re)) = LAST.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        if *k == key {
            return Ok(re.clone());
        }
    }
    let re = compile(pattern, ignore_case, literal)?;
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((key, re.clone()));
    Ok(re)
}

/// At most `max` UTF-16 code units of `text`, without splitting a surrogate pair (upstream
/// `sliceHead`); `true` when anything was cut.
pub fn cut_line(text: &str, max: usize) -> (&str, bool) {
    let mut units = 0;
    for (i, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > max {
            return (&text[..i], true);
        }
    }
    (text, false)
}

/// One returned line, 1-based.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrepLine {
    pub line: usize,
    pub text: String,
    pub is_match: bool,
    /// The line goes on after `text`.
    pub cut: bool,
    /// The line starts before `text`.
    pub cut_start: bool,
}

/// What [`search`] found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct GrepResult {
    /// Matches and context, in order, each line once, up to `max_bytes` of text.
    pub lines: Vec<GrepLine>,
    /// Matches returned (at most `max_matches`).
    pub matches: u64,
    /// Another match follows the last returned one: the limit cut results off.
    pub more: bool,
    /// Lines past `max_bytes` were left out.
    pub bytes_cut: bool,
    /// The first line that was too long to search.
    pub long_line: Option<usize>,
}

/// What one [`search`] looks for and returns.
struct Search<'a> {
    re: &'a Regex,
    context: usize,
    max_matches: u64,
    max_bytes: u64,
    max_line: usize,
}

/// The part of `line` shown for a match at `at` (byte offsets): the head when the match ends
/// within it, else a window starting up to [`WINDOW_LEAD_UNITS`] before the match. Without a
/// match, the head. Its text is written into `buf`, replacing what it holds.
fn shown(line: &str, at: Option<(usize, usize)>, mut buf: String) -> GrepLine {
    buf.clear();
    let (head, cut) = cut_line(line, GREP_MAX_LINE_LENGTH);
    let mut out = GrepLine {
        line: 0,
        text: buf,
        is_match: at.is_some(),
        cut,
        cut_start: false,
    };
    match at {
        Some((start, end)) if end > head.len() => {
            let mut from = start;
            let mut units = 0;
            for (i, ch) in line[..start].char_indices().rev() {
                units += ch.len_utf16();
                if units > WINDOW_LEAD_UNITS {
                    break;
                }
                from = i;
            }
            let (window, cut) = cut_line(&line[from..], GREP_MAX_LINE_LENGTH);
            out.text.push_str(window);
            out.cut = cut;
            out.cut_start = from > 0;
        }
        _ => out.text.push_str(head),
    }
    out
}

/// Adds `line` to `res` while the byte budget has room (upstream's `pushLine`, grep.js: keep
/// counting, stop storing past the cap).
fn emit(res: &mut GrepResult, bytes: &mut u64, max_bytes: u64, line: GrepLine) {
    *bytes += line.text.len() as u64 + 1;
    if *bytes > max_bytes {
        res.bytes_cut = true;
    } else {
        res.lines.push(line);
    }
}

/// Reads past the rest of a line, one piece at a time; `false` once `aborted`.
fn drain_line(reader: &mut impl BufRead, aborted: &dyn Fn() -> bool) -> io::Result<bool> {
    let mut piece = Vec::new();
    loop {
        if aborted() {
            return Ok(false);
        }
        piece.clear();
        let n = (&mut *reader)
            .take(ABORT_CHECK_BYTES as u64)
            .read_until(b'\n', &mut piece)?;
        if n == 0 || piece.ends_with(b"\n") {
            return Ok(true);
        }
    }
}

/// The lines of `reader` that the pattern matches, with `context` lines around each, stopping
/// after `max_matches` matches (and that match's trailing context) once another match shows
/// there are more; with `max_matches` 0, at the first match. `None` once `aborted`, which
/// is looked at before the first line and then every [`ABORT_CHECK_BYTES`].
fn search(
    mut reader: impl BufRead,
    s: &Search,
    aborted: &dyn Fn() -> bool,
) -> io::Result<Option<GrepResult>> {
    let mut res = GrepResult::default();
    let mut bytes = 0u64;
    let mut line = Vec::new();
    // Up to `context` lines before the next match that are not yet emitted, already cut.
    let mut before: VecDeque<GrepLine> = VecDeque::new();
    // Trailing context lines still to emit.
    let mut after = 0usize;
    let mut n = 0usize;
    let mut unchecked = ABORT_CHECK_BYTES;
    loop {
        if unchecked >= ABORT_CHECK_BYTES {
            if aborted() {
                return Ok(None);
            }
            unchecked = 0;
        }
        line.clear();
        // Two bytes past the bound, for a CRLF terminator: a line that fills them without
        // ending is too long.
        let read = (&mut reader)
            .take(s.max_line as u64 + 2)
            .read_until(b'\n', &mut line)?;
        if read == 0 {
            break;
        }
        unchecked += read;
        n += 1;
        let terminated = line.ends_with(b"\n");
        if terminated {
            line.pop();
        }
        let text = line.strip_suffix(b"\r").unwrap_or(&line);
        if text.len() > s.max_line {
            res.long_line.get_or_insert(n);
            after = after.saturating_sub(1);
            if !terminated && !drain_line(&mut reader, aborted)? {
                return Ok(None);
            }
        } else {
            let text = String::from_utf8_lossy(text);
            let at = s.re.find(&text).map(|m| (m.start(), m.end()));
            if at.is_some() && res.matches < s.max_matches {
                res.matches += 1;
                for l in before.drain(..).filter(|l| l.line + s.context >= n) {
                    emit(&mut res, &mut bytes, s.max_bytes, l);
                }
                let l = GrepLine {
                    line: n,
                    ..shown(&text, at, String::new())
                };
                emit(&mut res, &mut bytes, s.max_bytes, l);
                after = s.context;
            } else {
                res.more |= at.is_some();
                let l = |buf| GrepLine {
                    line: n,
                    ..shown(&text, None, buf)
                };
                if after > 0 {
                    after -= 1;
                    emit(&mut res, &mut bytes, s.max_bytes, l(String::new()));
                } else if s.context > 0 && res.matches < s.max_matches {
                    // The line that leaves the window gives its buffer to the one that enters.
                    let buf = if before.len() == s.context {
                        before.pop_front().map(|l| l.text)
                    } else {
                        None
                    };
                    before.push_back(l(buf.unwrap_or_default()));
                }
            }
        }
        if res.more && after == 0 {
            break;
        }
    }
    Ok(Some(res))
}

/// [`search`] of `src`, or `None` when it is binary; the inner `None` once `aborted`.
fn search_bytes(
    mut src: impl Read,
    s: &Search,
    aborted: &dyn Fn() -> bool,
) -> io::Result<Option<Option<GrepResult>>> {
    let mut head = Vec::new();
    (&mut src)
        .take(BINARY_SNIFF as u64)
        .read_to_end(&mut head)?;
    if head.contains(&0) {
        return Ok(None);
    }
    let reader = BufReader::with_capacity(64 * 1024, Cursor::new(head).chain(src));
    search(reader, s, aborted).map(Some)
}

/// What became of one file.
enum Searched {
    Large,
    /// The `/shared` reader budget has no room to read it.
    Busy,
    Binary,
    Aborted,
    Found(GrepResult),
}

impl From<Option<Option<GrepResult>>> for Searched {
    fn from(r: Option<Option<GrepResult>>) -> Self {
        match r {
            None => Self::Binary,
            Some(None) => Self::Aborted,
            Some(Some(r)) => Self::Found(r),
        }
    }
}

/// The whole `/shared` file at `r`, with its bytes reserved from the reader budget.
fn read_shared(
    vfs: &Vfs,
    r: &Resolved,
) -> Result<(Vec<u8>, Option<readers::MemoryReservation>), FsError> {
    // A file of stated size is read at that size. One stated as 0 is asked for a little at
    // first, and for the whole cap only when it is larger.
    let size = shared::file_stamp(vfs, r)?.1;
    let first = if size == 0 {
        UNSIZED_SHARED_READ
    } else {
        shared::MAX_SHARED_READ
    };
    let read = match shared::read(vfs, r, first, true) {
        Err(e) if size == 0 && shared::is_too_large(&e) => {
            shared::read(vfs, r, shared::MAX_SHARED_READ, true)
        }
        read => read,
    };
    read.map(|(bytes, _, reserved)| (bytes, reserved))
}

/// Searches the file `a` names.
fn search_file(vfs: &Vfs, a: &GrepArgs, s: &Search) -> Result<Searched, FsError> {
    let r = vfs.resolve(&a.path, FsOp::Read, a.call.as_deref())?;
    let aborted = || {
        a.abort_id
            .as_deref()
            .is_some_and(|id| vfs.broker.host_call_aborted(id))
    };
    let found = if r.shared().is_some() {
        // Its bytes stay reserved from the reader budget while they are read and searched.
        match read_shared(vfs, &r) {
            Ok((bytes, _reserved)) => search_bytes(bytes.as_slice(), s, &aborted),
            Err(e) if shared::is_too_large(&e) => return Ok(Searched::Large),
            Err(e) if readers::is_no_room(&e) => return Ok(Searched::Busy),
            Err(e) => return Err(e),
        }
    } else {
        let file = open_nofollow(std::fs::OpenOptions::new().read(true), r.disk()?, &r.vfs)?;
        let meta = file.metadata().map_err(|e| FsError::io(&r.vfs, &e))?;
        if meta.is_dir() {
            return Err(FsError::new(
                "is_directory",
                format!("{}: is a directory", r.vfs),
            ));
        }
        if !meta.is_file() {
            return Err(FsError::invalid(format!("{}: not a regular file", r.vfs)));
        }
        // Up to the length at open, so a file being appended to ends.
        search_bytes(file.take(meta.len()), s, &aborted)
    };
    found
        .map(Searched::from)
        .map_err(|e| FsError::io(&r.vfs, &e))
}

/// `vfs_grep_file {path, pattern, ignoreCase?, literal?, context?, maxMatches, maxBytes?, call?,
/// abortId?}` → `{skipped: "large" | "binary" | "busy"}` or `{lines: [{line, text, match, cut,
/// cutStart?}], matches, more, bytesCut, longLine?}`. `maxMatches` 0 asks only whether the file
/// matches (`more`). An abort of `abortId` ends the search with the error `aborted`.
pub(super) fn grep_file(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let a: GrepArgs = parse_args(args)?;
    if a.max_matches > MAX_GREP_MATCHES {
        return Err(FsError::invalid(format!(
            "maxMatches must be 0 to {MAX_GREP_MATCHES}"
        )));
    }
    // Compiled before the file is read: a bad pattern fails the same everywhere.
    let re = cached(&a.pattern, a.ignore_case, a.literal)?;
    let s = Search {
        re: &re,
        context: a.context.unwrap_or(0).min(MAX_GREP_CONTEXT) as usize,
        max_matches: a.max_matches,
        max_bytes: a
            .max_bytes
            .unwrap_or(MAX_GREP_TEXT_BYTES)
            .min(MAX_GREP_TEXT_BYTES),
        max_line: MAX_GREP_LINE_BYTES,
    };
    let res = match search_file(vfs, &a, &s)? {
        Searched::Large => return Ok(json!({ "skipped": "large" })),
        Searched::Binary => return Ok(json!({ "skipped": "binary" })),
        Searched::Busy => return Ok(json!({ "skipped": "busy" })),
        Searched::Aborted => {
            return Err(FsError::new(
                "aborted",
                "the search was stopped".to_string(),
            ))
        }
        Searched::Found(res) => res,
    };
    let lines: Vec<Value> = res
        .lines
        .iter()
        .map(|l| {
            let mut v = json!({"line": l.line, "text": l.text, "match": l.is_match, "cut": l.cut});
            if l.cut_start {
                v["cutStart"] = json!(true);
            }
            v
        })
        .collect();
    let mut out = json!({
        "lines": lines,
        "matches": res.matches,
        "more": res.more,
        "bytesCut": res.bytes_cut,
    });
    if let Some(line) = res.long_line {
        out["longLine"] = json!(line);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`search`] over `text` with the line bound `max_line`, never aborted.
    fn bounded(
        text: &str,
        re: &Regex,
        context: usize,
        max_matches: u64,
        max_bytes: u64,
        max_line: usize,
    ) -> GrepResult {
        let s = Search {
            re,
            context,
            max_matches,
            max_bytes,
            max_line,
        };
        search(text.as_bytes(), &s, &|| false).unwrap().unwrap()
    }

    fn grep_text(
        text: &str,
        re: &Regex,
        context: usize,
        max_matches: u64,
        max_bytes: u64,
    ) -> GrepResult {
        bounded(
            text,
            re,
            context,
            max_matches,
            max_bytes,
            MAX_GREP_LINE_BYTES,
        )
    }

    fn lines(r: &GrepResult) -> Vec<(usize, bool)> {
        r.lines.iter().map(|l| (l.line, l.is_match)).collect()
    }

    #[test]
    fn context_and_cut() {
        let long = format!("{}needle", "x".repeat(1990));
        let text = ["one", "two needle", "three", &long, "five", ""].join("\n");
        let re = compile("needle", false, false).unwrap();
        let r = grep_text(&text, &re, 1, 100, u64::MAX);
        // "needle" at the end of the long line is found, and shown in a window around it.
        assert_eq!(
            lines(&r),
            vec![(1, false), (2, true), (3, false), (4, true), (5, false)]
        );
        let l = &r.lines[3];
        assert_eq!(l.text, format!("{}needle", "x".repeat(100)));
        assert!(l.cut_start && !l.cut);
        let r = grep_text(
            &long,
            &compile("x", false, false).unwrap(),
            0,
            100,
            u64::MAX,
        );
        assert_eq!(r.lines[0].text.len(), 500);
        assert!(r.lines[0].cut && !r.lines[0].cut_start);
        // CRLF: only the terminator goes.
        let r = grep_text(
            "a\r\nb\r\n",
            &compile("a", false, false).unwrap(),
            0,
            9,
            u64::MAX,
        );
        assert_eq!(
            r.lines,
            vec![GrepLine {
                line: 1,
                text: "a".into(),
                is_match: true,
                cut: false,
                cut_start: false
            }]
        );
        // Overlapping windows: each line once, matches marked.
        let r = grep_text(
            "a\nb\na\n",
            &compile("a", false, false).unwrap(),
            1,
            9,
            u64::MAX,
        );
        assert_eq!(lines(&r), vec![(1, true), (2, false), (3, true)]);
    }

    #[test]
    fn surrogates_are_not_split() {
        let s = format!("{}😀", "a".repeat(499));
        assert_eq!(cut_line(&s, 500), (&s[..499], true));
        assert_eq!(cut_line("abc", 500), ("abc", false));
    }

    #[test]
    fn a_window_does_not_split_surrogates() {
        // The window's start falls inside one pair and its end inside another.
        let s = format!("{}bneedle{}", "😀".repeat(300), "😀".repeat(300));
        let r = grep_text(
            &s,
            &compile("needle", false, false).unwrap(),
            0,
            9,
            u64::MAX,
        );
        let l = &r.lines[0];
        // 100 units before the match hold "b" and 49 pairs; a 50th pair would not fit.
        let lead = format!("{}b", "😀".repeat(49));
        assert!(l.text.starts_with(&format!("{lead}needle")), "{}", l.text);
        assert_eq!(l.text.encode_utf16().count(), 499);
        assert!(l.cut && l.cut_start);
    }

    #[test]
    fn anchors_and_long_matches_see_the_whole_line() {
        let s = format!("{}end", "x".repeat(900));
        let r = grep_text(&s, &compile("end$", false, false).unwrap(), 0, 9, u64::MAX);
        assert_eq!(r.matches, 1);
        // A match longer than what is shown, from the start of the line: the head.
        let r = grep_text(&s, &compile("x+end", false, false).unwrap(), 0, 9, u64::MAX);
        assert!(r.lines[0].cut && !r.lines[0].cut_start);
    }

    #[test]
    fn a_line_too_long_is_reported_and_the_rest_searched() {
        let re = compile("m", false, false).unwrap();
        // Lines of 8 bytes fit, of 9 do not; the last line has no terminator.
        let text = "m\nmmmmmmmm\nmmmmmmmmm\nm\nxxxxxxxxxxxxxxxxxxxx\nm 345678";
        let r = bounded(text, &re, 0, 9, u64::MAX, 8);
        assert_eq!(lines(&r), vec![(1, true), (2, true), (4, true), (6, true)]);
        assert_eq!(r.long_line, Some(3));
        // In a match's context it leaves a gap, and counts as a line of it.
        let r = bounded("m\nxxxxxxxxxx\ny\nz\n", &re, 2, 9, u64::MAX, 8);
        assert_eq!(lines(&r), vec![(1, true), (3, false)]);
        let r = bounded("y\nxxxxxxxxxx\nz\nm\n", &re, 2, 9, u64::MAX, 8);
        assert_eq!(lines(&r), vec![(3, false), (4, true)]);
    }

    #[test]
    fn a_crlf_terminator_is_not_counted_in_a_lines_length() {
        let re = compile("m", false, false).unwrap();
        let text = "mmmmmmmm\r\nmmmmmmmmm\r\nm\r\nmmmmmmmm\r";
        let r = bounded(text, &re, 0, 9, u64::MAX, 8);
        assert_eq!(lines(&r), vec![(1, true), (3, true), (4, true)]);
        assert_eq!(r.long_line, Some(2));
        // A carriage return inside a line counts.
        let r = bounded("mmmmmmmm\rm\nm\n", &re, 0, 9, u64::MAX, 8);
        assert_eq!((lines(&r), r.long_line), (vec![(2, true)], Some(1)));
    }

    #[test]
    fn no_matches_wanted_stops_at_the_first_match() {
        let re = compile("needle", false, false).unwrap();
        let s = Search {
            re: &re,
            context: 0,
            max_matches: 0,
            max_bytes: 0,
            max_line: 64,
        };
        let endless = BufReader::new(Cycle(b"needle\n", 0));
        let r = search(endless, &s, &|| false).unwrap().unwrap();
        assert!(r.more && r.matches == 0 && r.lines.is_empty());
    }

    #[test]
    fn context_lines_are_kept_cut() {
        let long = "x".repeat(600);
        let text = format!("{long}\n{long}\n{long}\nm\n");
        let r = grep_text(&text, &compile("m", false, false).unwrap(), 2, 9, u64::MAX);
        assert_eq!(lines(&r), vec![(2, false), (3, false), (4, true)]);
        assert!(r.lines[0].cut && r.lines[0].text.len() == 500);
    }

    #[test]
    fn an_abort_ends_the_read_of_an_endless_file() {
        let re = compile("needle", false, false).unwrap();
        let s = Search {
            re: &re,
            context: 0,
            max_matches: 1,
            max_bytes: u64::MAX,
            max_line: 8,
        };
        // Endless lines, then one endless line.
        let lines = BufReader::new(Cycle(b"hay\n", 0));
        let one_line = BufReader::new(io::repeat(b'x'));
        for reader in [Box::new(lines) as Box<dyn BufRead>, Box::new(one_line)] {
            let looks = std::cell::Cell::new(0);
            let aborted = || {
                looks.set(looks.get() + 1);
                looks.get() > 3
            };
            assert_eq!(search(reader, &s, &aborted).unwrap(), None);
        }
    }

    /// Its bytes over and over.
    struct Cycle(&'static [u8], usize);

    impl Read for Cycle {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            for b in buf.iter_mut() {
                *b = self.0[self.1 % self.0.len()];
                self.1 += 1;
            }
            Ok(buf.len())
        }
    }

    #[test]
    fn literal_and_case() {
        let lit = compile("a.b", false, true).unwrap();
        assert!(!lit.is_match("axb") && lit.is_match("a.b"));
        assert!(compile("a.b", false, false).unwrap().is_match("axb"));
        assert!(compile("NEEDLE", true, false).unwrap().is_match("a needle"));
        let e = compile("(", false, false).unwrap_err();
        assert!(e.message.starts_with("Invalid regex:"), "{}", e.message);
    }

    #[test]
    fn limit_and_more() {
        let text = "m\n".repeat(5);
        let re = compile("m", false, false).unwrap();
        let r = grep_text(&text, &re, 0, 3, u64::MAX);
        assert_eq!(r.matches, 3);
        assert!(r.more);
        assert_eq!(lines(&r), vec![(1, true), (2, true), (3, true)]);
        // Exactly the limit: nothing proves more.
        let r = grep_text(&"m\n".repeat(3), &re, 0, 3, u64::MAX);
        assert!(!r.more);
        // A match in the last match's trailing context shows as context and proves more.
        let r = grep_text("m\nm\nx\n", &re, 1, 1, u64::MAX);
        assert_eq!(lines(&r), vec![(1, true), (2, false)]);
        assert!(r.more);
    }

    #[test]
    fn bytes_are_bounded() {
        let text = "needle\n".repeat(100);
        let re = compile("needle", false, false).unwrap();
        let r = grep_text(&text, &re, 0, 1000, 70);
        assert_eq!(r.lines.len(), 10);
        assert_eq!(r.matches, 100);
        assert!(r.bytes_cut);
    }

    #[test]
    fn huge_programs_are_refused() {
        let e = compile("\\w{1000}{1000}", false, false).unwrap_err();
        assert!(e.message.starts_with("Invalid regex:"), "{}", e.message);
    }
}
