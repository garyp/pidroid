//! `vfs_grep_file`: the per-file search of the fs-search built-in's `grep` (plan 1d Task 7, F15).
//!
//! The agent chooses the pattern, so it runs here, on the `regex` crate (ripgrep's engine,
//! linear in the input: no catastrophic backtracking), not on QuickJS's backtracking `RegExp`,
//! which a pattern such as `(a+)+$` could hold past the CPU budget and poison the runtime. The
//! compiled program is bounded by `size_limit`/`dfa_size_limit`.
//!
//! As pi-coding-agent 1.6.1's `grep` (`dist/core/tools/grep.js`, `truncate.js`): each line is
//! cut to [`GREP_MAX_LINE_LENGTH`] UTF-16 code units (never splitting a surrogate pair,
//! `sliceHead`), here *before* the pattern runs on it; only the line terminator is stripped;
//! context lines surround each match, a match inside the last allowed match's trailing context
//! shows as context, and only another match proves that the limit cut results off. Files over
//! [`MAX_GREP_FILE`] and binary files (a NUL in the first 8 KiB) are skipped. The call reads the
//! file through the same authorization as `vfs_open_reader` (`fs:<mount>:read`).

use std::io::Read;

use regex::{Regex, RegexBuilder};
use serde::Deserialize;
use serde_json::{json, Value};

use super::ops::open_nofollow;
use super::{parse_args, shared, FsError, Vfs};
use crate::broker::capability::FsOp;
use crate::host_args::{lenient, safe_uint};

/// Files larger than this are skipped.
pub const MAX_GREP_FILE: u64 = 1024 * 1024;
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
    pub cut: bool,
}

/// What [`grep_text`] found.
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
}

/// The lines of `text` that `re` matches, cut first, with `context` lines around each, stopping
/// after `max_matches` matches (and that match's trailing context).
pub fn grep_text(
    text: &str,
    re: &Regex,
    context: usize,
    max_matches: u64,
    max_bytes: u64,
) -> GrepResult {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let line_at = |i: usize| {
        let raw = lines[i];
        cut_line(raw.strip_suffix('\r').unwrap_or(raw), GREP_MAX_LINE_LENGTH)
    };
    // Matches up to the limit; one more proves that the limit cut results off.
    let mut matched: Vec<usize> = Vec::new();
    let mut more = false;
    for i in 0..lines.len() {
        if re.is_match(line_at(i).0) {
            if matched.len() as u64 == max_matches {
                more = true;
                break;
            }
            matched.push(i);
        }
    }
    let mut res = GrepResult {
        matches: matched.len() as u64,
        more,
        ..GrepResult::default()
    };
    let mut bytes = 0u64;
    // The next line not yet emitted (0-based): overlapping windows emit each line once. A match
    // past the limit inside the last match's trailing context is not in `matched`, so it shows
    // as context (as upstream).
    let mut next = 0;
    for (k, &i) in matched.iter().enumerate() {
        let end = (i + 1 + context).min(lines.len());
        for j in next.max(i.saturating_sub(context))..end {
            let is_match = j == i || matched[k..].binary_search(&j).is_ok();
            let (t, cut) = line_at(j);
            // As upstream's `pushLine` (grep.js): keep counting, stop storing past the cap.
            bytes += t.len() as u64 + 1;
            if bytes > max_bytes {
                res.bytes_cut = true;
                continue;
            }
            res.lines.push(GrepLine {
                line: j + 1,
                text: t.to_owned(),
                is_match,
                cut,
            });
        }
        next = next.max(end);
    }
    res
}

/// The file's bytes, or `None` when it is over [`MAX_GREP_FILE`].
fn read_file(vfs: &Vfs, a: &GrepArgs) -> Result<(String, Option<Vec<u8>>), FsError> {
    let r = vfs.resolve(&a.path, FsOp::Read, a.call.as_deref())?;
    if r.shared().is_some() {
        const TOO_LARGE: &str = "too_large";
        return match shared::read(vfs, &r, |size| {
            if size > MAX_GREP_FILE {
                Err(FsError::new(TOO_LARGE, ""))
            } else {
                Ok(())
            }
        }) {
            Ok((bytes, _, ())) if bytes.len() as u64 > MAX_GREP_FILE => Ok((r.vfs, None)),
            Ok((bytes, _, ())) => Ok((r.vfs, Some(bytes))),
            Err(e) if e.code == TOO_LARGE => Ok((r.vfs, None)),
            // Larger than any `/shared` read: too large here too.
            Err(e) if e.message.starts_with("LimitExceeded") => Ok((r.vfs, None)),
            Err(e) => Err(e),
        };
    }
    let file = open_nofollow(
        std::fs::OpenOptions::new().read(true),
        r.disk()?,
        &r.vfs,
    )?;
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
    if meta.len() > MAX_GREP_FILE {
        return Ok((r.vfs, None));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    // One byte more than the cap tells a file that grew past it.
    file.take(MAX_GREP_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| FsError::io(&r.vfs, &e))?;
    if bytes.len() as u64 > MAX_GREP_FILE {
        return Ok((r.vfs, None));
    }
    Ok((r.vfs, Some(bytes)))
}

/// `vfs_grep_file {path, pattern, ignoreCase?, literal?, context?, maxMatches, maxBytes?, call?}`
/// → `{skipped: "large" | "binary"}` or `{lines: [{line, text, match, cut}], matches, more,
/// bytesCut}`.
pub(super) fn grep_file(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let a: GrepArgs = parse_args(args)?;
    if a.max_matches == 0 || a.max_matches > MAX_GREP_MATCHES {
        return Err(FsError::invalid(format!(
            "maxMatches must be 1 to {MAX_GREP_MATCHES}"
        )));
    }
    let context = a.context.unwrap_or(0).min(MAX_GREP_CONTEXT) as usize;
    let max_bytes = a
        .max_bytes
        .unwrap_or(MAX_GREP_TEXT_BYTES)
        .min(MAX_GREP_TEXT_BYTES);
    // Compiled before the file is read: a bad pattern fails the same everywhere.
    let re = cached(&a.pattern, a.ignore_case, a.literal)?;
    let (_, bytes) = read_file(vfs, &a)?;
    let Some(bytes) = bytes else {
        return Ok(json!({ "skipped": "large" }));
    };
    if bytes[..bytes.len().min(BINARY_SNIFF)].contains(&0) {
        return Ok(json!({ "skipped": "binary" }));
    }
    let text = String::from_utf8_lossy(&bytes);
    let res = grep_text(&text, &re, context, a.max_matches, max_bytes);
    let lines: Vec<Value> = res
        .lines
        .iter()
        .map(|l| json!({"line": l.line, "text": l.text, "match": l.is_match, "cut": l.cut}))
        .collect();
    Ok(json!({
        "lines": lines,
        "matches": res.matches,
        "more": res.more,
        "bytesCut": res.bytes_cut,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(r: &GrepResult) -> Vec<(usize, bool)> {
        r.lines.iter().map(|l| (l.line, l.is_match)).collect()
    }

    #[test]
    fn context_and_cut() {
        let long = format!("{}needle", "x".repeat(1990));
        let text = ["one", "two needle", "three", &long, "five", ""].join("\n");
        let re = compile("needle", false, false).unwrap();
        let r = grep_text(&text, &re, 1, 100, u64::MAX);
        // "needle" at the end of the long line was cut off before matching.
        assert_eq!(lines(&r), vec![(1, false), (2, true), (3, false)]);
        let r = grep_text(&long, &compile("x", false, false).unwrap(), 0, 100, u64::MAX);
        assert_eq!(r.lines[0].text.len(), 500);
        assert!(r.lines[0].cut);
        // CRLF: only the terminator goes.
        let r = grep_text("a\r\nb\r\n", &compile("a", false, false).unwrap(), 0, 9, u64::MAX);
        assert_eq!(r.lines, vec![GrepLine { line: 1, text: "a".into(), is_match: true, cut: false }]);
        // Overlapping windows: each line once, matches marked.
        let r = grep_text("a\nb\na\n", &compile("a", false, false).unwrap(), 1, 9, u64::MAX);
        assert_eq!(lines(&r), vec![(1, true), (2, false), (3, true)]);
    }

    #[test]
    fn surrogates_are_not_split() {
        let s = format!("{}😀", "a".repeat(499));
        assert_eq!(cut_line(&s, 500), (&s[..499], true));
        assert_eq!(cut_line("abc", 500), ("abc", false));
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
