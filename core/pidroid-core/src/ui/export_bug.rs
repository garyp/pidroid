//! The bug-report export of a conversation (the owner's request: "the whole conversation, not in
//! Markdown, but as unmodified raw data that can be helpful for debugging").
//!
//! It is built here, in the core, never in JS: one `.zip` of JSON Lines files, one per source
//! table, read straight from the data directory's databases (a read-only connection, one read
//! transaction each, so the running agent may keep writing):
//!
//! | File | Source |
//! |---|---|
//! | `harness/conversations.jsonl` | `harness.db` `conversations`: the thread and its subagents |
//! | `harness/entries.jsonl` | `entries`: every raw entry, tool results untruncated |
//! | `harness/tasks.jsonl` | `tasks`: tool calls, generations, compactions |
//! | `harness/submissions.jsonl` | `submissions` |
//! | `harness/documents.jsonl` | `documents` of the thread's and its tasks' scopes (`pi.agent`, `pi.live`, `pi.inbox`, …) |
//! | `harness/document_revisions.jsonl` | `document_revisions` of those documents |
//! | `harness/durable_schema.jsonl` | the Durable schema version |
//! | `policy/approvals.jsonl` | `policy.db` `approvals`: the cards and their answers, without the note PiDroid wrote on one |
//! | `policy/asks.jsonl` | `asks` of the thread: what waits for the user, without what a dialog showed or the user answered |
//! | `policy/grants.jsonl` | `grants` of the thread, and those an approval of it made |
//! | `policy/audit.jsonl` | `audit` rows naming the thread or one of its approvals |
//! | `policy/notices.jsonl` | `notices` naming the thread |
//! | `policy/reports.jsonl` | Durable's `reports` about the thread or its tasks |
//! | `surfaces/surfaces.jsonl` | `surfaces.db` `surfaces` pinned from the thread |
//! | `runtime/limits.jsonl` | [`crate::limit_log`]: the latest runtime limits hit, app-wide, without content |
//! | `runtime/processes.json` | [`crate::trusted_supervisor::record`], in builds that run the trusted process: it and Android's stops of PiDroid's processes, without content |
//! | `manifest.json` | the build (`build`: [`super::debug_info`]), what it holds, and what was redacted |
//!
//! Pi Durable's `SqliteStorage` schema (the tables above are all of it, `pi-durable` 1.8.0 and
//! 1.9.1 `dist/storage/sqlite/migrations.js`, version 3: `durable_metadata` and `record_ids`
//! only count ids and are global) is thread-scoped by `conversation_id`, and a
//! document by its `scope_kind` and `owner_id`; `session`-scope documents (PiDroid's conversation
//! list) hold every thread's title, so they stay out.
//!
//! Rows are written as stored: each column by its name, a JSON column (`record`, `content`,
//! `request_json`, `detail_json`, `json`, `components`, `data`) embedded verbatim when it is
//! valid single-line JSON, else as a string. Nothing is truncated or reformatted. The one
//! change is a secret: every value the sealed store holds (API keys, OAuth access and refresh
//! tokens, MCP tokens) is replaced by `[redacted]` wherever a row's text holds it, and each
//! place is listed in the manifest's `redacted` (the secret's name, never its value). A title
//! may be cut inside a secret, so [`redact_title`] also replaces what is left of one at its
//! end. The sealed file, `config/` and the VFS are never opened.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::conversation::MAX_TITLE_BYTES;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// The largest bug report, compressed, in bytes.
pub const MAX_BUG_REPORT_BYTES: u64 = 64 * 1024 * 1024;

/// The refusal past [`MAX_BUG_REPORT_BYTES`], as the UI words it.
pub(crate) const BUG_REPORT_LIMIT_TEXT: &str = "the bug report is over 64 MiB compressed";

/// What replaces a secret.
pub const REDACTED: &str = "[redacted]";

/// The shortest secret that is searched for: a shorter one would match ordinary text.
const MIN_SECRET_BYTES: usize = 6;

/// The shortest start of a secret that is redacted at the end of a cut title.
const MIN_CUT_PIECE_CHARS: usize = 8;

/// How far under [`MAX_TITLE_BYTES`] a title cut to it can end: a character that did not fit,
/// then trimmed spaces.
const CUT_SLACK_BYTES: usize = 8;

/// How many times a secret is JSON-escaped when searched for (0 through this).
const JSON_ESCAPE_DEPTH: usize = 3;

/// The manifest's format version.
const FORMAT_VERSION: i64 = 1;

/// Most rounds of finding subagent conversations (a thread's tree is far shallower).
const MAX_TREE_ROUNDS: usize = 64;

/// One bug report to write.
pub struct BugReport<'a> {
    /// The data directory's root.
    pub root: &'a Path,
    /// The listed conversation's id (decimal).
    pub conversation: &'a str,
    pub title: &'a str,
    pub context: &'a super::debug_info::HostInfo,
    /// The phone's local time, `yyyy-mm-dd hh:mm`.
    pub exported_at: &'a str,
    pub exported_at_ms: i64,
    /// Every secret value as `(name, value)`: never in the output.
    pub secrets: &'a [(String, String)],
    /// The largest compressed size ([`MAX_BUG_REPORT_BYTES`]; tests lower it).
    pub max_bytes: u64,
    /// Whether to include the process record ([`crate::trusted_supervisor::ENABLED`]).
    pub trusted_process: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BugReportError {
    /// The conversation is not in `harness.db`.
    #[error("no such conversation")]
    NoConversation,
    /// Over [`BugReport::max_bytes`] compressed.
    #[error("{BUG_REPORT_LIMIT_TEXT}")]
    TooLarge,
    #[error("{0}")]
    Failed(String),
}

fn failed(what: &str, e: impl std::fmt::Display) -> BugReportError {
    BugReportError::Failed(format!("Could not build the bug report ({what}): {e}"))
}

/// What a written bug report holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BugReportSummary {
    /// The `.zip`'s size.
    pub bytes: u64,
    /// The conversations in it: the thread first, then its subagents.
    pub conversations: Vec<String>,
}

/// The `.zip`'s file name: `<cleaned title> <date> bug report.zip`.
pub fn bug_report_file_name(title: &str, date: &str) -> String {
    format!(
        "{} {date} bug report.zip",
        super::export_md::name_title(title)
    )
}

/// A conversation title with every saved secret's value replaced by `[redacted]`, also the start
/// of a value at the end of a cut title (for the manifest, the file name and the share subject).
pub fn redact_title(secrets: &[(String, String)], title: &str) -> String {
    Redactor::new(secrets).apply_title(title).0
}

/// [`redact_text`] for a text that was cut off, by an ellipsis or not: the start of a secret at
/// its end is replaced too.
pub(crate) fn redact_cut_text(secrets: &[(String, String)], text: &str) -> String {
    Redactor::new(secrets).apply_cut(text).0
}

/// `text` with every saved secret's whole value replaced by `[redacted]`, in each form
/// [`forms`] searches for.
pub(crate) fn redact_text(secrets: &[(String, String)], text: &str) -> String {
    Redactor::new(secrets).apply(text).0
}

/// The share sheet's subject.
pub fn bug_report_subject(title: &str) -> String {
    format!(
        "PiDroid bug report: {}",
        super::export_md::name_title(title)
    )
}

/// The output file: it counts what it writes and refuses to grow past its cap.
struct Sink {
    file: File,
    pos: u64,
    cap: u64,
    over: Arc<AtomicBool>,
}

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.pos + buf.len() as u64 > self.cap {
            self.over.store(true, Ordering::SeqCst);
            return Err(std::io::Error::other("over the size limit"));
        }
        let n = self.file.write(buf)?;
        self.pos += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

impl Seek for Sink {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.pos = self.file.seek(to)?;
        Ok(self.pos)
    }
}

/// The secrets' search texts, longest first.
struct Redactor {
    needles: Vec<(String, String)>,
    /// The secrets under [`MIN_SECRET_BYTES`], by name: not searched for.
    too_short: Vec<String>,
}

/// `s` as it sits inside a JSON string (the quotes cut off).
fn json_inner(s: &str) -> String {
    let quoted = serde_json::to_string(s).unwrap_or_default();
    quoted[1..quoted.len().saturating_sub(1).max(1)].to_owned()
}

/// `s` percent-encoded, RFC 3986 unreserved characters kept; hex digits in `upper` or lower case.
fn percent_encode(s: &str, upper: bool) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else if upper {
            out.push_str(&format!("%{b:02X}"));
        } else {
            out.push_str(&format!("%{b:02x}"));
        }
    }
    out
}

/// The base64 characters that `value` alone decides when it sits inside a longer encoded value,
/// for each place it can start in a 3-byte group, in both alphabets. The characters it shares
/// with the bytes around it (under one byte of it at each end) are not among them.
fn embedded_base64(value: &str) -> Vec<String> {
    use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
    let mut out = Vec::with_capacity(6);
    for offset in 0..3 {
        let mut bytes = vec![0; offset];
        bytes.extend_from_slice(value.as_bytes());
        // Character `i` holds bits `6i..6i + 6`; the value's bits are `8 * offset..8 * len`.
        let (first, end) = ((offset * 8).div_ceil(6), bytes.len() * 8 / 6);
        for engine in [&STANDARD_NO_PAD, &URL_SAFE_NO_PAD] {
            if let Some(core) = engine.encode(&bytes).get(first..end) {
                out.push(core.to_owned());
            }
        }
    }
    out
}

/// Every form of secret `value` that stored text may hold: as is, percent-encoded, and base64
/// (standard and URL-safe, padded and not, alone or inside a longer value), each also
/// JSON-escaped one to three times (a value inside a string inside a string inside a string).
fn forms(value: &str) -> BTreeSet<String> {
    use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
    let mut base = vec![
        value.to_owned(),
        percent_encode(value, true),
        percent_encode(value, false),
        STANDARD.encode(value),
        STANDARD_NO_PAD.encode(value),
        URL_SAFE.encode(value),
        URL_SAFE_NO_PAD.encode(value),
    ];
    base.extend(embedded_base64(value));
    let mut all = BTreeSet::new();
    for form in base.drain(..) {
        let mut text = form;
        for _ in 0..=JSON_ESCAPE_DEPTH {
            all.insert(text.clone());
            text = json_inner(&text);
        }
    }
    all.retain(|n| n.len() >= MIN_SECRET_BYTES);
    all
}

impl Redactor {
    fn new(secrets: &[(String, String)]) -> Self {
        let mut needles = Vec::new();
        let mut too_short = Vec::new();
        for (name, value) in secrets {
            if value.len() < MIN_SECRET_BYTES {
                if !too_short.contains(name) {
                    too_short.push(name.clone());
                }
                continue;
            }
            for form in forms(value) {
                needles.push((name.clone(), form));
            }
        }
        // Longest first; equal texts side by side, so that each is searched for once.
        needles.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.1.cmp(&b.1)));
        needles.dedup_by(|a, b| a.1 == b.1);
        Self { needles, too_short }
    }

    /// `line` with every secret replaced; the names of those found.
    fn apply(&self, line: &str) -> (String, Vec<String>) {
        let mut out = line.to_owned();
        let mut hits = Vec::new();
        for (name, needle) in &self.needles {
            if out.contains(needle.as_str()) {
                out = out.replace(needle.as_str(), REDACTED);
                if !hits.contains(name) {
                    hits.push(name.clone());
                }
            }
        }
        (out, hits)
    }

    /// [`Self::apply`] for a title, or [`Self::apply_cut`] for one that may have been cut inside
    /// a secret. A title made from the first message is cut to 60 characters and ends with `…`;
    /// the runtime and the core cut others to [`MAX_TITLE_BYTES`].
    fn apply_title(&self, title: &str) -> (String, Vec<String>) {
        if !title.ends_with('…') && title.len() + CUT_SLACK_BYTES < MAX_TITLE_BYTES {
            return self.apply(title);
        }
        self.apply_cut(title)
    }

    /// [`Self::apply`] for a text that was cut off: what is left of a secret at its end, before
    /// an ellipsis if it has one, is replaced too. A text that ends with the public start of a
    /// key (a vendor's prefix) is redacted there as well: it can't be told from a cut key.
    fn apply_cut(&self, text: &str) -> (String, Vec<String>) {
        let (body, ellipsis) = match text.strip_suffix('…') {
            Some(body) => (body, "…"),
            None => (text, ""),
        };
        // The longest start of a search text that `body` ends with. It is looked for before any
        // replacement, so that a secret held inside the cut one does not split it.
        let mut cut: Option<(usize, &String)> = None;
        for (name, needle) in &self.needles {
            let longest = needle.len().min(body.len() + 1).saturating_sub(1);
            let found = (cut.map_or(0, |(n, _)| n) + 1..=longest).rev().find(|&n| {
                needle.is_char_boundary(n)
                    && needle[..n].chars().count() >= MIN_CUT_PIECE_CHARS
                    && body.ends_with(&needle[..n])
            });
            if let Some(n) = found {
                cut = Some((n, name));
            }
        }
        let Some((n, name)) = cut else {
            return self.apply(text);
        };
        // A whole secret that runs into the cut piece is redacted with it.
        let mut start = body.len() - n;
        let mut hits = vec![name.clone()];
        for (name, needle) in self.needles.iter() {
            for (at, _) in body.match_indices(needle.as_str()) {
                if at < start && at + needle.len() > start {
                    start = at;
                    if !hits.contains(name) {
                        hits.push(name.clone());
                    }
                }
            }
        }
        let (mut out, head_hits) = self.apply(&body[..start]);
        for name in head_hits {
            if !hits.contains(&name) {
                hits.push(name);
            }
        }
        out.push_str(REDACTED);
        out.push_str(ellipsis);
        (out, hits)
    }
}

/// One table's rows to write: where from, which rows, and which columns hold JSON.
struct Table<'a> {
    file: &'a str,
    sql: &'a str,
    json_columns: &'a [&'a str],
}

/// What the writer keeps for the manifest.
struct Written {
    files: Vec<Value>,
    redacted: Vec<Value>,
}

/// The ids selecting one thread: its conversations and tasks, as the JSON arrays a query
/// binds (`json_each`).
struct Scope {
    conversations: Vec<i64>,
    /// `["7", "9"]`: for `policy.db`, where ids are text.
    conversation_texts: String,
    conversation_ints: String,
    task_texts: String,
}

/// Writes the bug report of `r` to `out`. On any failure `out` is removed. Blocking.
pub fn write(r: &BugReport<'_>, out: &Path) -> Result<BugReportSummary, BugReportError> {
    let res = write_inner(r, out);
    if res.is_err() {
        let _ = std::fs::remove_file(out);
    }
    res
}

fn write_inner(r: &BugReport<'_>, out: &Path) -> Result<BugReportSummary, BugReportError> {
    let root: i64 = r
        .conversation
        .parse()
        .map_err(|_| BugReportError::NoConversation)?;
    let over = Arc::new(AtomicBool::new(false));
    let file = File::create(out).map_err(|e| failed("creating the file", e))?;
    let sink = Sink {
        file,
        pos: 0,
        cap: r.max_bytes,
        over: over.clone(),
    };
    let mut zip = ZipWriter::new(sink);
    let result = fill(r, root, &mut zip);
    let result = match result {
        Ok(summary) => zip.finish().map(|_| summary).map_err(|e| e.to_string()),
        Err(e) => Err(e),
    };
    match result {
        Ok(mut summary) => {
            summary.bytes = std::fs::metadata(out)
                .map_err(|e| failed("measuring the file", e))?
                .len();
            if summary.bytes > r.max_bytes {
                return Err(BugReportError::TooLarge);
            }
            Ok(summary)
        }
        Err(_) if over.load(Ordering::SeqCst) => Err(BugReportError::TooLarge),
        Err(e) if e == NO_CONVERSATION => Err(BugReportError::NoConversation),
        Err(e) => Err(BugReportError::Failed(e)),
    }
}

/// The marker [`fill`] returns for an unknown conversation (its errors are plain text).
const NO_CONVERSATION: &str = "no such conversation";

fn open_ro(path: &Path) -> Result<Option<Connection>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    // One snapshot for every table read from it.
    conn.execute_batch("BEGIN")
        .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    Ok(Some(conn))
}

fn fill(
    r: &BugReport<'_>,
    root: i64,
    zip: &mut ZipWriter<Sink>,
) -> Result<BugReportSummary, String> {
    let redactor = Redactor::new(r.secrets);
    let mut written = Written {
        files: Vec::new(),
        redacted: Vec::new(),
    };
    let sql = |e: rusqlite::Error| e.to_string();

    let harness = open_ro(&r.root.join("db").join("harness.db"))?
        .ok_or_else(|| NO_CONVERSATION.to_owned())?;
    let known: bool = harness
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)",
            [root],
            |r| r.get(0),
        )
        .map_err(sql)?;
    if !known {
        return Err(NO_CONVERSATION.to_owned());
    }
    let scope = scope_of(&harness, root)?;
    let conv = &scope.conversation_ints;

    // Documents of the thread's and its tasks' scopes (never `session`: the conversation list).
    let docs = "((scope_kind = 'conversation' AND owner_id IN (SELECT value FROM json_each(?1))) \
        OR (scope_kind = 'task' AND owner_id IN \
        (SELECT id FROM tasks WHERE conversation_id IN (SELECT value FROM json_each(?1)))))";
    let tables = [
        Table {
            file: "harness/conversations.jsonl",
            sql: "SELECT * FROM conversations WHERE id IN (SELECT value FROM json_each(?1)) ORDER BY id",
            json_columns: &["record"],
        },
        Table {
            file: "harness/entries.jsonl",
            sql: "SELECT * FROM entries WHERE conversation_id IN (SELECT value FROM json_each(?1)) ORDER BY id",
            json_columns: &["record"],
        },
        Table {
            file: "harness/tasks.jsonl",
            sql: "SELECT * FROM tasks WHERE conversation_id IN (SELECT value FROM json_each(?1)) ORDER BY id",
            json_columns: &["record"],
        },
        Table {
            file: "harness/submissions.jsonl",
            sql: "SELECT * FROM submissions WHERE conversation_id IN (SELECT value FROM json_each(?1)) ORDER BY id",
            json_columns: &["record"],
        },
    ];
    for t in &tables {
        dump(&harness, zip, t, &[conv], &redactor, &mut written)?;
    }
    let documents = format!("SELECT * FROM documents WHERE {docs} ORDER BY id");
    dump(
        &harness,
        zip,
        &Table {
            file: "harness/documents.jsonl",
            sql: &documents,
            json_columns: &["record"],
        },
        &[conv],
        &redactor,
        &mut written,
    )?;
    let revisions = format!(
        "SELECT * FROM document_revisions WHERE document_id IN \
         (SELECT id FROM documents WHERE {docs}) ORDER BY document_id, seq"
    );
    dump(
        &harness,
        zip,
        &Table {
            file: "harness/document_revisions.jsonl",
            sql: &revisions,
            json_columns: &["content"],
        },
        &[conv],
        &redactor,
        &mut written,
    )?;
    // Chord's migration table: the one version row, nothing of any thread.
    if harness
        .prepare("SELECT 1 FROM durable_schema LIMIT 1")
        .is_ok()
    {
        dump(
            &harness,
            zip,
            &Table {
                file: "harness/durable_schema.jsonl",
                sql: "SELECT * FROM durable_schema",
                json_columns: &[],
            },
            &[],
            &redactor,
            &mut written,
        )?;
    }
    let info = super::debug_info::collect(r.context, r.root);
    if let Some(policy) = open_ro(&r.root.join("policy").join("policy.db"))? {
        let c = &scope.conversation_texts;
        let t = &scope.task_texts;
        let mine = "(conversation IN (SELECT value FROM json_each(?1)) \
            OR thread IN (SELECT value FROM json_each(?1)) \
            OR task_id IN (SELECT value FROM json_each(?2)))";
        // Never `note`: the words PiDroid wrote on a card.
        let approvals = format!(
            "SELECT id, task_id, tool, request_json, attempt, created_ms, answer, scope, answered_ms, \
             agent_says, local_network, pinned_ip, uses_keys, conversation, thread, choices, covered, \
             input_digest FROM approvals WHERE {mine} ORDER BY created_ms, id"
        );
        // Never `surface_json` and `answer_json`: a typed answer can be a secret PiDroid does not know of.
        let asks = "SELECT seq, id, kind, state, task_id, conversation, created_ms FROM asks \
            WHERE conversation IN (SELECT value FROM json_each(?1)) \
            OR task_id IN (SELECT value FROM json_each(?2)) ORDER BY seq"
            .to_owned();
        let grants = format!(
            "SELECT * FROM grants WHERE conversation IN (SELECT value FROM json_each(?1)) \
             OR approval IN (SELECT id FROM approvals WHERE {mine}) ORDER BY id"
        );
        let audit = format!(
            "SELECT * FROM audit WHERE CAST(json_extract(detail_json, '$.conversation') AS TEXT) IN (SELECT value FROM json_each(?1)) \
             OR CAST(json_extract(detail_json, '$.thread') AS TEXT) IN (SELECT value FROM json_each(?1)) \
             OR CAST(json_extract(detail_json, '$.id') AS TEXT) IN (SELECT id FROM approvals WHERE {mine}) ORDER BY id"
        );
        // (file, query, JSON columns, how many of `?1`, `?2` it uses)
        let jobs = [
            ("policy/approvals.jsonl", approvals, &["request_json", "choices", "covered", "uses_keys"][..], 2),
            ("policy/asks.jsonl", asks, &[][..], 2),
            ("policy/grants.jsonl", grants, &["args_pin"][..], 2),
            ("policy/audit.jsonl", audit, &["detail_json"][..], 2),
            (
                "policy/notices.jsonl",
                "SELECT * FROM notices WHERE CAST(json_extract(detail_json, '$.conversationId') AS TEXT) IN (SELECT value FROM json_each(?1)) \
                 OR CAST(json_extract(detail_json, '$.conversation') AS TEXT) IN (SELECT value FROM json_each(?1)) ORDER BY id"
                    .to_owned(),
                &["detail_json"][..],
                1,
            ),
            (
                "policy/reports.jsonl",
                "SELECT * FROM reports WHERE CAST(json_extract(json, '$.conversationId') AS TEXT) IN (SELECT value FROM json_each(?1)) \
                 OR CAST(json_extract(json, '$.taskId') AS TEXT) IN (SELECT value FROM json_each(?2)) ORDER BY id"
                    .to_owned(),
                &["json"][..],
                2,
            ),
        ];
        for (file, sql, json_columns, n) in &jobs {
            dump(
                &policy,
                zip,
                &Table {
                    file,
                    sql,
                    json_columns,
                },
                &[c, t][..*n],
                &redactor,
                &mut written,
            )?;
        }
    }
    if let Some(surfaces) = open_ro(&r.root.join("db").join(crate::surfaces::SURFACES_DB))? {
        dump(
            &surfaces,
            zip,
            &Table {
                file: "surfaces/surfaces.jsonl",
                sql: "SELECT * FROM surfaces WHERE conversation_id IN (SELECT value FROM json_each(?1)) ORDER BY position, id",
                json_columns: &["components", "data"],
            },
            &[&scope.conversation_texts],
            &redactor,
            &mut written,
        )?;
    }

    add_limits(r.root, zip, &mut written)?;
    if r.trusted_process {
        add_processes(r.root, zip, &mut written)?;
    }

    let conversations: Vec<String> = scope.conversations.iter().map(|c| c.to_string()).collect();
    let (title, title_hits) = redactor.apply_title(r.title);
    for name in title_hits {
        written
            .redacted
            .push(json!({"file": "manifest.json", "secret": name}));
    }
    let manifest = json!({
        "format": "pidroid-bug-report",
        "formatVersion": FORMAT_VERSION,
        "build": super::debug_info::to_json(&info),
        "exportedAt": r.exported_at,
        "exportedAtMs": r.exported_at_ms,
        "threadId": r.conversation,
        "title": title,
        "conversationIds": conversations,
        "files": written.files,
        "redacted": written.redacted,
        "notRedacted": redactor
            .too_short
            .iter()
            .map(|n| json!({"secret": n, "reason": "too short"}))
            .collect::<Vec<_>>(),
        "notes": [
            "Each line of a .jsonl file is one stored row, by column name; JSON columns are embedded as JSON when the stored text is valid single-line JSON, else as strings. Blobs are {\"$blob\": base64}.",
            "A value of a stored secret (API key, OAuth token, MCP token) is replaced by [redacted]; each place is listed under redacted by the secret's name. The sealed secrets file is never read.",
            "Only the secrets saved now are known: a key that was changed or removed, or text pasted into the conversation, may still appear. A secret shorter than 6 bytes is not searched for (notRedacted). Values are also searched for percent-encoded, base64 and JSON-escaped (up to three levels).",
            "Not included: documents of session scope (the conversation list), other conversations, attachments and files, config, telemetry.",
        ],
    });
    let text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    // What the host says of the build is text too.
    let (text, _) = redactor.apply(&text);
    start(zip, "manifest.json")?;
    zip.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(BugReportSummary {
        bytes: 0,
        conversations: conversations_of(&scope),
    })
}

/// Writes the process record, when there is one.
fn add_processes(
    root: &Path,
    zip: &mut ZipWriter<Sink>,
    written: &mut Written,
) -> Result<(), String> {
    const NAME: &str = "runtime/processes.json";
    let text = match std::fs::read(crate::trusted_supervisor::record::path(root)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{NAME}: {e}")),
    };
    start(zip, NAME)?;
    zip.write_all(&text).map_err(|e| e.to_string())?;
    written
        .files
        .push(json!({"path": NAME, "rows": 1, "bytes": text.len()}));
    Ok(())
}

/// Writes the runtime-limit record, when there is one.
fn add_limits(root: &Path, zip: &mut ZipWriter<Sink>, written: &mut Written) -> Result<(), String> {
    const NAME: &str = "runtime/limits.jsonl";
    let text = match std::fs::read(root.join(crate::limit_log::FILE)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{NAME}: {e}")),
    };
    start(zip, NAME)?;
    zip.write_all(&text).map_err(|e| e.to_string())?;
    let rows = text.iter().filter(|b| **b == b'\n').count();
    written
        .files
        .push(json!({"path": NAME, "rows": rows, "bytes": text.len()}));
    Ok(())
}

fn conversations_of(scope: &Scope) -> Vec<String> {
    scope.conversations.iter().map(|c| c.to_string()).collect()
}

fn start(zip: &mut ZipWriter<Sink>, name: &str) -> Result<(), String> {
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o644);
    zip.start_file(name, opts).map_err(|e| e.to_string())
}

/// The thread `root` and every conversation under it (a subagent's, owned by it or by one of
/// its tasks), with the ids of their tasks.
fn scope_of(harness: &Connection, root: i64) -> Result<Scope, String> {
    let sql = |e: rusqlite::Error| e.to_string();
    let mut ids: Vec<i64> = vec![root];
    for _ in 0..MAX_TREE_ROUNDS {
        let json = serde_json::to_string(&ids).map_err(|e| e.to_string())?;
        let mut stmt = harness
            .prepare(
                "SELECT id FROM conversations WHERE owner_conversation_id IN (SELECT value FROM json_each(?1)) \
                 OR owner_task_id IN (SELECT id FROM tasks WHERE conversation_id IN (SELECT value FROM json_each(?1))) \
                 ORDER BY id",
            )
            .map_err(sql)?;
        let found: Vec<i64> = stmt
            .query_map([&json], |r| r.get(0))
            .map_err(sql)?
            .collect::<Result<_, _>>()
            .map_err(sql)?;
        let known: BTreeSet<i64> = ids.iter().copied().collect();
        let fresh: Vec<i64> = found.into_iter().filter(|i| !known.contains(i)).collect();
        if fresh.is_empty() {
            break;
        }
        ids.extend(fresh);
    }
    let ints = serde_json::to_string(&ids).map_err(|e| e.to_string())?;
    let mut stmt = harness
        .prepare("SELECT id FROM tasks WHERE conversation_id IN (SELECT value FROM json_each(?1)) ORDER BY id")
        .map_err(sql)?;
    let tasks: Vec<String> = stmt
        .query_map([&ints], |r| r.get::<_, i64>(0).map(|i| i.to_string()))
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    let texts: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
    Ok(Scope {
        conversation_texts: serde_json::to_string(&texts).map_err(|e| e.to_string())?,
        conversation_ints: ints,
        task_texts: serde_json::to_string(&tasks).map_err(|e| e.to_string())?,
        conversations: ids,
    })
}

/// Writes `t`'s rows (the query bound to `params`, in order, as `?1`, `?2`) to its file.
fn dump(
    conn: &Connection,
    zip: &mut ZipWriter<Sink>,
    t: &Table<'_>,
    params: &[&String],
    redactor: &Redactor,
    written: &mut Written,
) -> Result<(), String> {
    let sql = |e: rusqlite::Error| format!("{}: {e}", t.file);
    let mut stmt = conn.prepare(t.sql).map_err(sql)?;
    let names: Vec<String> = stmt.column_names().map(|n| n.to_string()).collect();
    let bound: Vec<&dyn rusqlite::ToSql> =
        params.iter().map(|p| *p as &dyn rusqlite::ToSql).collect();
    let mut rows = stmt.query(bound.as_slice()).map_err(sql)?;
    start(zip, t.file)?;
    let (mut count, mut bytes) = (0u64, 0u64);
    while let Some(row) = rows.next().map_err(sql)? {
        let mut cells = Vec::with_capacity(names.len());
        for i in 0..names.len() {
            cells.push(row.get_ref(i).map_err(sql)?);
        }
        count += 1;
        let line = row_line(&names, &cells, t.json_columns, false);
        let (mut line, mut hits) = redactor.apply(&line);
        if !hits.is_empty() && serde_json::from_str::<serde::de::IgnoredAny>(&line).is_err() {
            // The secret was a bare JSON value: embed the JSON columns as strings instead.
            (line, hits) = redactor.apply(&row_line(&names, &cells, t.json_columns, true));
        }
        for name in hits {
            written
                .redacted
                .push(json!({"file": t.file, "line": count, "secret": name}));
        }
        line.push('\n');
        bytes += line.len() as u64;
        zip.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    }
    written
        .files
        .push(json!({"path": t.file, "rows": count, "bytes": bytes}));
    Ok(())
}

/// One row as a JSON object line. A JSON column is embedded verbatim when it is valid and on
/// one line (and `as_text` is off), else as a string.
fn row_line(
    names: &[String],
    cells: &[ValueRef<'_>],
    json_columns: &[&str],
    as_text: bool,
) -> String {
    let mut line = String::from("{");
    for (i, (name, cell)) in names.iter().zip(cells).enumerate() {
        if i > 0 {
            line.push(',');
        }
        line.push_str(&serde_json::to_string(name).unwrap_or_default());
        line.push(':');
        match cell {
            ValueRef::Null => line.push_str("null"),
            ValueRef::Integer(n) => line.push_str(&n.to_string()),
            ValueRef::Real(f) => match serde_json::Number::from_f64(*f) {
                Some(n) => line.push_str(&n.to_string()),
                None => line.push_str("null"),
            },
            ValueRef::Text(bytes) => {
                let text = String::from_utf8_lossy(bytes);
                let embed = !as_text
                    && json_columns.contains(&name.as_str())
                    && !text.contains(['\n', '\r'])
                    && serde_json::from_str::<&serde_json::value::RawValue>(&text).is_ok();
                if embed {
                    line.push_str(&text);
                } else {
                    line.push_str(&serde_json::to_string(&*text).unwrap_or_default());
                }
            }
            ValueRef::Blob(bytes) => {
                line.push_str(&json!({ "$blob": STANDARD.encode(bytes) }).to_string());
            }
        }
    }
    line.push('}');
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::debug_info::HostInfo;
    use std::io::Read;

    /// Pi Durable's `SqliteStorage` schema, version 3 (pi-durable `dist/storage/sqlite/migrations.js`).
    const DURABLE: &str = r#"
        CREATE TABLE durable_schema (singleton INTEGER PRIMARY KEY, version INTEGER NOT NULL);
        INSERT INTO durable_schema VALUES (1, 3);
        CREATE TABLE conversations (id INTEGER PRIMARY KEY, owner_conversation_id INTEGER, owner_task_id INTEGER, record TEXT NOT NULL);
        CREATE TABLE entries (id INTEGER PRIMARY KEY, conversation_id INTEGER NOT NULL, head INTEGER, commit_seq INTEGER NOT NULL, record TEXT NOT NULL);
        CREATE TABLE tasks (id INTEGER PRIMARY KEY, conversation_id INTEGER NOT NULL, kind TEXT NOT NULL, status TEXT NOT NULL, abort_requested INTEGER NOT NULL, background INTEGER NOT NULL, record TEXT NOT NULL);
        CREATE TABLE submissions (id INTEGER PRIMARY KEY, conversation_id INTEGER NOT NULL, request_id TEXT, status TEXT NOT NULL, record TEXT NOT NULL);
        CREATE TABLE documents (id INTEGER PRIMARY KEY, kind TEXT NOT NULL, family INTEGER NOT NULL, key_value TEXT NOT NULL, scope_kind TEXT NOT NULL, owner_id INTEGER NOT NULL, created_at INTEGER NOT NULL, retired_at INTEGER, record TEXT NOT NULL);
        CREATE TABLE document_revisions (document_id INTEGER NOT NULL, seq INTEGER NOT NULL, kind TEXT NOT NULL, version INTEGER NOT NULL, content TEXT NOT NULL, PRIMARY KEY (document_id, seq));
    "#;

    const TOOL_RESULT: &str = r#"{"role":"toolResult","content":[{"type":"text","text":"line one\nline two, untruncated"}],"id":"c1"}"#;
    const KEY: &str = "sk-live-0123456789abcdef";
    const REFRESH: &str = "rt_refresh_9876543210";
    const NUMERIC: &str = "4815162342";
    /// A secret with a quote and a backslash in it.
    const QUOTED: &str = "pa\"ss\\word-12345";
    /// A secret that is percent-encoded in a URL and base64-encoded in a header.
    const URLKEY: &str = "key/with+chars=9876";

    struct Fixture {
        dir: tempfile::TempDir,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("db")).unwrap();
        std::fs::create_dir_all(root.join("policy")).unwrap();
        let h = Connection::open(root.join("db/harness.db")).unwrap();
        h.execute_batch(DURABLE).unwrap();
        // Thread 2 (a subagent, 4, owned by its task 20), thread 3 (another thread).
        h.execute_batch(&format!(
            r#"
            INSERT INTO conversations VALUES (2, NULL, NULL, '{{"title":"mine"}}');
            INSERT INTO conversations VALUES (3, NULL, NULL, '{{"title":"OTHER-THREAD-SECRET-TITLE"}}');
            INSERT INTO conversations VALUES (4, NULL, 20, '{{"title":"sub"}}');
            INSERT INTO tasks VALUES (20, 2, 'pi.tool', 'terminal', 0, 0, '{{"name":"bash"}}');
            INSERT INTO tasks VALUES (30, 3, 'pi.tool', 'terminal', 0, 0, '{{"name":"other-task"}}');
            INSERT INTO entries VALUES (100, 2, 1, 1, '{TOOL_RESULT}');
            INSERT INTO entries VALUES (101, 2, NULL, 2, '{{"role":"user","text":"my key is {KEY} and {NUMERIC}"}}');
            INSERT INTO entries VALUES (102, 4, NULL, 3, '{{"role":"user","text":"subagent"}}');
            INSERT INTO entries VALUES (200, 3, NULL, 4, '{{"role":"user","text":"OTHER-THREAD-TEXT"}}');
            INSERT INTO submissions VALUES (50, 2, 'req-1', 'done', '{{"id":50}}');
            INSERT INTO submissions VALUES (51, 3, 'req-2', 'done', '{{"id":51}}');
            INSERT INTO documents VALUES (60, 'pi.agent', 0, 'k', 'conversation', 2, 1, NULL, '{{"model":"m"}}');
            INSERT INTO documents VALUES (61, 'pi.agent', 0, 'k', 'conversation', 3, 1, NULL, '{{"model":"OTHER-DOC"}}');
            INSERT INTO documents VALUES (62, 'pidroid.conversations', 0, 'k', 'session', 1, 1, NULL, '{{"items":["OTHER-THREAD-SECRET-TITLE"]}}');
            INSERT INTO documents VALUES (63, 'pi.live', 0, 'k', 'task', 20, 1, NULL, '{{"live":true}}');
            INSERT INTO document_revisions VALUES (60, 1, 'base', 1, '{{"model":"m"}}');
            INSERT INTO document_revisions VALUES (61, 1, 'base', 1, '{{"model":"OTHER-DOC"}}');
            "#
        ))
        .unwrap();
        drop(h);
        // The trusted stores, with their real schemas.
        drop(crate::policy::PolicyStore::open(&root.join("policy/policy.db")).unwrap());
        let p = Connection::open(root.join("policy/policy.db")).unwrap();
        p.execute_batch(&format!(
            r#"
            INSERT INTO approvals(id, task_id, tool, request_json, attempt, created_ms, conversation, thread, note)
              VALUES ('apr_mine', '20', 'bash', '{{"verb":"net","args":"{KEY}"}}', 0, 1, '2', '2', '["CARD-NOTE"]');
            INSERT INTO approvals(id, task_id, tool, request_json, attempt, created_ms, conversation, thread)
              VALUES ('apr_other', '30', 'bash', '{{"verb":"OTHER-APPROVAL"}}', 0, 1, '3', '3');
            INSERT INTO asks(id, kind, state, task_id, conversation, surface_json, answer_json)
              VALUES ('20:1', 'dialog', 'answered', '20', '2', '{{"title":"SHOWN"}}', '{{"name":"TYPED"}}'),
                ('30:1', 'dialog', 'waiting', '30', '3', '{{"title":"OTHER-DIALOG"}}', NULL);
            INSERT INTO audit(at_ms, kind, detail_json) VALUES (1, 'ApprovalRequested', '{{"id":"apr_mine","conversation":"2"}}');
            INSERT INTO audit(at_ms, kind, detail_json) VALUES (2, 'ApprovalRequested', '{{"id":"apr_other","conversation":"3"}}');
            INSERT INTO audit(at_ms, kind, detail_json) VALUES (3, 'Budget', '{{"metric":"global"}}');
            INSERT INTO reports(at_ms, kind, json) VALUES (1, 'task_failed', '{{"taskId":20,"error":"mine"}}');
            INSERT INTO reports(at_ms, kind, json) VALUES (2, 'task_failed', '{{"taskId":30,"error":"OTHER-REPORT"}}');
            INSERT INTO notices(at_ms, kind, detail_json) VALUES (1, 'RunFailed', '{{"conversationId":"2"}}');
            INSERT INTO notices(at_ms, kind, detail_json) VALUES (2, 'RunFailed', '{{"conversationId":"3","x":"OTHER-NOTICE"}}');
            "#
        ))
        .unwrap();
        drop(p);
        drop(crate::surfaces::SurfaceStore::open(&root.join("db")).unwrap());
        let s = Connection::open(root.join("db/surfaces.db")).unwrap();
        s.execute_batch(
            r#"
            INSERT INTO surfaces VALUES ('srf_a', 0, 'c', '[{"id":"root"}]', '{}', 1, 'k', '2');
            INSERT INTO surfaces VALUES ('srf_b', 1, 'c', '[{"id":"OTHER-SURFACE"}]', '{}', 1, 'k', '3');
            "#,
        )
        .unwrap();
        Fixture { dir }
    }

    #[test]
    fn redact_cut_text_replaces_the_start_of_a_value_at_the_end() {
        let secrets = vec![("k".to_owned(), "sk-abcdef123456".to_owned())];
        for (text, want) in [
            // Short, and with no ellipsis: nothing about it but the caller's word says it was cut.
            ("use sk-abcdef12", "use [redacted]"),
            ("use sk-abcdef12…", "use [redacted]…"),
            ("use sk-abcdef123456", "use [redacted]"),
            ("sk-abcdef12 is it", "sk-abcdef12 is it"),
            ("plain", "plain"),
        ] {
            assert_eq!(redact_cut_text(&secrets, text), want, "{text}");
        }
        // A title is one only near the length titles are cut at.
        assert_eq!(redact_title(&secrets, "use sk-abcdef12"), "use sk-abcdef12");
    }

    #[test]
    fn redact_text_replaces_whole_values_only() {
        let secrets = vec![("k".to_owned(), "sk-abcdef123456".to_owned())];
        assert_eq!(
            redact_text(&secrets, "a sk-abcdef123456 b sk-abcdef"),
            "a [redacted] b sk-abcdef"
        );
    }

    fn secrets() -> Vec<(String, String)> {
        vec![
            ("provider-key".into(), KEY.into()),
            ("mcp-oauth".into(), "a-short".into()),
            ("mcp-oauth (refresh token)".into(), REFRESH.into()),
            ("numeric".into(), NUMERIC.into()),
            ("tiny".into(), "abc".into()),
            ("quoted".into(), QUOTED.into()),
            ("urlkey".into(), URLKEY.into()),
        ]
    }

    fn host() -> HostInfo {
        HostInfo {
            version_name: "1.2.3".into(),
            version_code: 42,
            platform: "Android test".into(),
        }
    }

    fn build(
        f: &Fixture,
        conversation: &str,
        max: u64,
    ) -> (Result<BugReportSummary, BugReportError>, std::path::PathBuf) {
        let out = f.dir.path().join("report.zip");
        let secrets = secrets();
        let r = write(
            &BugReport {
                root: f.dir.path(),
                conversation,
                title: "My thread",
                context: &host(),
                exported_at: "2026-12-11 09:30",
                exported_at_ms: 1_765_000_000_000,
                secrets: &secrets,
                max_bytes: max,
                trusted_process: false,
            },
            &out,
        );
        (r, out)
    }

    /// Every file's decompressed text, by name.
    fn read_zip(path: &Path) -> std::collections::BTreeMap<String, String> {
        let mut z = zip::ZipArchive::new(File::open(path).unwrap()).unwrap();
        let mut out = std::collections::BTreeMap::new();
        for i in 0..z.len() {
            let mut f = z.by_index(i).unwrap();
            let mut text = String::new();
            f.read_to_string(&mut text).unwrap();
            out.insert(f.name().unwrap().to_string(), text);
        }
        out
    }

    fn lines(files: &std::collections::BTreeMap<String, String>, name: &str) -> Vec<Value> {
        files[name]
            .lines()
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{name}: {l}: {e}")))
            .collect()
    }

    #[test]
    fn holds_the_process_record() {
        let files = report_beside_a_process_record(true);
        assert_eq!(files["runtime/processes.json"], "{\"restarts\":1}");
        assert!(files["manifest.json"].contains("runtime/processes.json"));
    }

    #[test]
    fn leaves_out_the_process_record_in_a_build_without_the_process() {
        let files = report_beside_a_process_record(false);
        assert!(!files.contains_key("runtime/processes.json"));
        assert!(!files["manifest.json"].contains("processes.json"));
    }

    /// A report's files, with a process record beside the data directory.
    fn report_beside_a_process_record(
        trusted_process: bool,
    ) -> std::collections::BTreeMap<String, String> {
        let f = fixture();
        // The record sits beside the data directory, so the data directory is one level down.
        let data = f.dir.path().join("pidroid");
        std::fs::create_dir(&data).unwrap();
        for dir in ["db", "policy"] {
            std::fs::rename(f.dir.path().join(dir), data.join(dir)).unwrap();
        }
        let record = "{\"restarts\":1}";
        std::fs::write(crate::trusted_supervisor::record::path(&data), record).unwrap();
        let out = f.dir.path().join("report.zip");
        let secrets = secrets();
        let report = BugReport {
            root: &data,
            conversation: "2",
            title: "My thread",
            context: &host(),
            exported_at: "2026-12-11 09:30",
            exported_at_ms: 1_765_000_000_000,
            secrets: &secrets,
            max_bytes: MAX_BUG_REPORT_BYTES,
            trusted_process,
        };
        write(&report, &out).unwrap();
        read_zip(&out)
    }

    #[test]
    fn holds_the_runtime_limit_record() {
        let f = fixture();
        let record = "{\"limit\":\"heap\",\"call\":\"submit\"}\n";
        std::fs::write(f.dir.path().join(crate::limit_log::FILE), record).unwrap();
        let (res, out) = build(&f, "2", MAX_BUG_REPORT_BYTES);
        res.unwrap();
        let files = read_zip(&out);
        assert_eq!(files["runtime/limits.jsonl"], record);
        assert!(files["manifest.json"].contains("runtime/limits.jsonl"));
    }

    #[test]
    fn holds_exactly_the_threads_rows_unmodified() {
        let f = fixture();
        let (res, out) = build(&f, "2", MAX_BUG_REPORT_BYTES);
        let summary = res.unwrap();
        assert_eq!(summary.conversations, vec!["2", "4"]);
        let files = read_zip(&out);
        let names: Vec<&str> = files.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            [
                "harness/conversations.jsonl",
                "harness/document_revisions.jsonl",
                "harness/documents.jsonl",
                "harness/durable_schema.jsonl",
                "harness/entries.jsonl",
                "harness/submissions.jsonl",
                "harness/tasks.jsonl",
                "manifest.json",
                "policy/approvals.jsonl",
                "policy/asks.jsonl",
                "policy/audit.jsonl",
                "policy/grants.jsonl",
                "policy/notices.jsonl",
                "policy/reports.jsonl",
                "surfaces/surfaces.jsonl",
            ]
        );
        // One thread: nothing of the others, anywhere.
        for (name, text) in &files {
            assert!(
                !text.contains("OTHER"),
                "{name} holds another thread's data"
            );
        }
        let ids = |name: &str, col: &str| -> Vec<i64> {
            lines(&files, name)
                .iter()
                .map(|r| r[col].as_i64().unwrap())
                .collect()
        };
        assert_eq!(ids("harness/conversations.jsonl", "id"), [2, 4]);
        assert_eq!(ids("harness/entries.jsonl", "id"), [100, 101, 102]);
        assert_eq!(ids("harness/tasks.jsonl", "id"), [20]);
        assert_eq!(ids("harness/submissions.jsonl", "id"), [50]);
        assert_eq!(ids("harness/documents.jsonl", "id"), [60, 63]);
        assert_eq!(ids("harness/document_revisions.jsonl", "document_id"), [60]);
        assert_eq!(lines(&files, "policy/approvals.jsonl").len(), 1);
        // Every column of the card's row but the note PiDroid wrote on it.
        let row = &lines(&files, "policy/approvals.jsonl")[0];
        let held: BTreeSet<&str> = row
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let p = Connection::open(f.dir.path().join("policy/policy.db")).unwrap();
        let columns = p.prepare("SELECT * FROM approvals").unwrap();
        let mut stored: BTreeSet<&str> = columns.column_names().into_iter().collect();
        assert!(stored.remove("note"));
        assert_eq!(held, stored);
        assert!(!files["policy/approvals.jsonl"].contains("CARD-NOTE"));
        assert_eq!(
            files["policy/asks.jsonl"].trim_end(),
            r#"{"seq":1,"id":"20:1","kind":"dialog","state":"answered","task_id":"20","conversation":"2","created_ms":null}"#
        );
        assert_eq!(lines(&files, "policy/audit.jsonl").len(), 1);
        assert_eq!(lines(&files, "policy/reports.jsonl").len(), 1);
        assert_eq!(lines(&files, "policy/notices.jsonl").len(), 1);
        assert_eq!(lines(&files, "surfaces/surfaces.jsonl").len(), 1);
        // The row is as stored: the tool result's text, with its newline escape, untruncated.
        let entry = files["harness/entries.jsonl"].lines().next().unwrap();
        assert!(entry.contains(TOOL_RESULT), "{entry}");
        let row: Value = serde_json::from_str(entry).unwrap();
        assert_eq!(
            row["record"]["content"][0]["text"],
            "line one\nline two, untruncated"
        );
        // Another conversation is refused.
        assert_eq!(
            build(&f, "999", MAX_BUG_REPORT_BYTES).0.unwrap_err(),
            BugReportError::NoConversation
        );
    }

    #[test]
    fn manifest_names_the_build_and_its_files() {
        let f = fixture();
        let (res, out) = build(&f, "2", MAX_BUG_REPORT_BYTES);
        res.unwrap();
        let m: Value = serde_json::from_str(&read_zip(&out)["manifest.json"]).unwrap();
        assert_eq!(m["threadId"], "2");
        assert_eq!(m["exportedAt"], "2026-12-11 09:30");
        assert_eq!(m["build"]["appVersionName"], "1.2.3");
        assert_eq!(m["build"]["appVersionCode"], 42);
        assert_eq!(m["build"]["platform"], "Android test");
        assert_eq!(m["build"]["harnessSchema"], 3);
        assert_eq!(m["build"]["gitCommit"], crate::ui::debug_info::GIT_COMMIT);
        let commit = m["build"]["gitCommit"].as_str().unwrap();
        assert!(!commit.is_empty());
        assert!(commit == "unknown" || commit.len() >= 40, "{commit}");
        let listed: Vec<&str> = m["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["path"].as_str().unwrap())
            .collect();
        assert!(listed.contains(&"harness/entries.jsonl"));
        assert_eq!(m["files"][1]["rows"].as_i64().is_some(), true);
    }

    /// No secret value is in the zip: not in any file's text, not in the zip's own bytes.
    #[test]
    fn no_secret_enters_the_zip() {
        let f = fixture();
        let (res, out) = build(&f, "2", MAX_BUG_REPORT_BYTES);
        res.unwrap();
        let files = read_zip(&out);
        let raw = std::fs::read(&out).unwrap();
        for (_, value) in secrets()
            .iter()
            .filter(|(_, v)| v.len() >= MIN_SECRET_BYTES)
        {
            for (name, text) in &files {
                assert!(!text.contains(value.as_str()), "{name} holds a secret");
            }
            assert!(!raw.windows(value.len()).any(|w| w == value.as_bytes()));
        }
        // Every line is still JSON, also where the secret was a bare number.
        for (name, text) in files.iter().filter(|(n, _)| n.ends_with(".jsonl")) {
            for l in text.lines() {
                serde_json::from_str::<Value>(l).unwrap_or_else(|e| panic!("{name}: {l}: {e}"));
            }
        }
        let entry = files["harness/entries.jsonl"].lines().nth(1).unwrap();
        assert!(
            entry.contains("my key is [redacted] and [redacted]"),
            "{entry}"
        );
        // The manifest lists where, by the secret's name (never its value).
        let m: Value = serde_json::from_str(&files["manifest.json"]).unwrap();
        let red = m["redacted"].as_array().unwrap();
        assert!(red
            .iter()
            .any(|r| r["file"] == "harness/entries.jsonl" && r["secret"] == "provider-key"));
        assert!(red
            .iter()
            .any(|r| r["file"] == "policy/approvals.jsonl" && r["secret"] == "provider-key"));
        assert!(red.iter().any(|r| r["secret"] == "numeric"));
    }

    /// A secret inside JSON inside a JSON string, in a URL, and base64-encoded is redacted, and
    /// a secret under the minimum is listed in the manifest as not searched for.
    #[test]
    fn nested_escaped_and_encoded_forms_are_redacted() {
        let f = fixture();
        let h = Connection::open(f.dir.path().join("db/harness.db")).unwrap();
        let inner = json!({"k": QUOTED}).to_string();
        let tool_text = json!({"role": "toolResult", "text": inner}).to_string();
        let url = format!("https://x.example/?key={}", percent_encode(URLKEY, true));
        let basic = STANDARD.encode(URLKEY);
        let twice = json!({"role": "toolResult", "text": json!({"inner": tool_text}).to_string()})
            .to_string();
        for (id, rec) in [
            (110, tool_text),
            (111, json!({"url": url}).to_string()),
            (112, json!({"auth": basic}).to_string()),
            (113, twice),
        ] {
            h.execute(
                "INSERT INTO entries VALUES (?1, 2, NULL, 9, ?2)",
                rusqlite::params![id, rec],
            )
            .unwrap();
        }
        drop(h);
        let (res, out) = build(&f, "2", MAX_BUG_REPORT_BYTES);
        res.unwrap();
        let files = read_zip(&out);
        let entries = &files["harness/entries.jsonl"];
        for secret in [QUOTED, URLKEY] {
            for form in forms(secret) {
                assert!(
                    !entries.contains(&form),
                    "a form of {secret} is in the entries: {form}"
                );
            }
        }
        for l in entries.lines() {
            serde_json::from_str::<Value>(l).unwrap();
        }
        // The nested text parses back, with the redaction where the secret was.
        let row: Value =
            serde_json::from_str(entries.lines().find(|l| l.contains("\"id\":110")).unwrap())
                .unwrap();
        let text: Value = serde_json::from_str(row["record"]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text["k"], "[redacted]");
        let m: Value = serde_json::from_str(&files["manifest.json"]).unwrap();
        assert_eq!(
            m["notRedacted"],
            json!([{"secret": "tiny", "reason": "too short"}])
        );
        assert!(m["notes"].to_string().contains("changed or removed"));
    }

    /// A key inside a longer base64 value (a Basic header's `user:key`) is redacted wherever it
    /// starts in the 3-byte groups, in both alphabets; other base64 text is left as it is.
    #[test]
    fn a_key_inside_longer_base64_is_redacted_at_every_alignment() {
        use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
        // Bytes that make the two alphabets differ.
        const WIDE: &str = "k>>>???~~~0123456789";
        let secrets = vec![("provider-key".to_owned(), WIDE.to_owned())];
        for key_before in ["", "u", "us", "usr"] {
            for after in ["", ":", ":x", ":xy"] {
                let blob = format!("{key_before}{WIDE}{after}");
                for encoded in [
                    STANDARD.encode(&blob),
                    STANDARD_NO_PAD.encode(&blob),
                    URL_SAFE_NO_PAD.encode(&blob),
                ] {
                    let out = redact_title(&secrets, &format!("Basic {encoded}"));
                    let (head, tail) = out
                        .split_once(REDACTED)
                        .unwrap_or_else(|| panic!("{key_before:?} {after:?}: {out} keeps the key"));
                    // What is left is the neighbours' characters and the ones they share with
                    // the key: at most one 4-character group beyond the neighbours'.
                    let kept = head.len() - "Basic ".len() + tail.len();
                    assert!(
                        kept <= (key_before.len() + after.len()) * 4 / 3 + 5,
                        "{key_before:?} {after:?}: {out}"
                    );
                }
            }
        }
        let other = format!("Basic {}", STANDARD.encode("user:not a saved key at all"));
        assert_eq!(redact_title(&secrets, &other), other);
    }

    /// A title cut inside a key keeps no part of it of 8 characters or more, however it was cut.
    #[test]
    fn a_key_cut_off_at_the_end_of_a_title_is_redacted() {
        let secrets = secrets();
        // The automatic title: the first line cut to 59 characters, then an ellipsis.
        for kept in 8..KEY.len() {
            let lead = "x".repeat(58 - kept);
            let title = format!("{lead} {}…", &KEY[..kept]);
            assert_eq!(
                redact_title(&secrets, &title),
                format!("{lead} [redacted]…"),
                "{title}"
            );
        }
        // A renamed or reported title: cut to 200 bytes, no ellipsis.
        let lead = "y".repeat(MAX_TITLE_BYTES - 12);
        let title = format!("{lead} {}", &KEY[..11]);
        assert_eq!(redact_title(&secrets, &title), format!("{lead} [redacted]"));
        // A cut inside an encoded form.
        let encoded = STANDARD.encode(format!("user:{KEY}"));
        let title = format!("Authorization: Basic {}…", &encoded[..24]);
        assert_eq!(
            redact_title(&secrets, &title),
            "Authorization: Basic dXNlcjp[redacted]…"
        );
        // A secret held inside another does not hide what is left of the cut one.
        let both = vec![
            ("outer".to_owned(), KEY.to_owned()),
            ("inner".to_owned(), KEY[10..18].to_owned()),
        ];
        assert_eq!(
            redact_title(&both, &format!("use {}…", &KEY[..22])),
            "use [redacted]…"
        );
        // Without an ellipsis, a title counts as cut from 8 bytes under the limit.
        for (len, cut) in [(MAX_TITLE_BYTES - 9, false), (MAX_TITLE_BYTES - 8, true)] {
            let title = format!("{} {}", "z".repeat(len - 11), &KEY[..10]);
            assert_eq!(
                redact_title(&secrets, &title).contains(REDACTED),
                cut,
                "{len}"
            );
        }
        // Unchanged: fewer than 8 characters of a key, a title that was not cut, no key.
        for title in [
            format!("about {}…", &KEY[..7]),
            format!("about {}", &KEY[..12]),
            "A long title with no key in it at all…".to_owned(),
        ] {
            assert_eq!(redact_title(&secrets, &title), title);
        }
    }

    /// The cut title reaches neither the manifest nor, through [`redact_title`], the file name
    /// and the share subject.
    #[test]
    fn a_cut_title_is_redacted_in_the_manifest_file_name_and_subject() {
        let f = fixture();
        let secrets = secrets();
        let title = format!("use {}…", &KEY[..14]);
        let redacted = redact_title(&secrets, &title);
        for text in [
            bug_report_file_name(&redacted, "2026-12-11"),
            bug_report_subject(&redacted),
        ] {
            assert!(!text.contains(&KEY[..8]), "{text}");
        }
        let out = f.dir.path().join("report.zip");
        write(
            &BugReport {
                root: f.dir.path(),
                conversation: "2",
                title: &title,
                context: &host(),
                exported_at: "2026-12-11 09:30",
                exported_at_ms: 1_765_000_000_000,
                secrets: &secrets,
                max_bytes: MAX_BUG_REPORT_BYTES,
                trusted_process: false,
            },
            &out,
        )
        .unwrap();
        let m: Value = serde_json::from_str(&read_zip(&out)["manifest.json"]).unwrap();
        assert_eq!(m["title"], "use [redacted]…");
        assert!(m["redacted"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["file"] == "manifest.json" && r["secret"] == "provider-key"));
    }

    #[test]
    fn refuses_over_the_cap_and_leaves_no_file() {
        let f = fixture();
        let h = Connection::open(f.dir.path().join("db/harness.db")).unwrap();
        // Incompressible-ish text, so the compressed size is large.
        let mut x: u64 = 88172645463325252;
        let noise: String = (0..200_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                char::from(b'a' + (x % 26) as u8)
            })
            .collect();
        h.execute(
            "INSERT INTO entries VALUES (103, 2, NULL, 9, ?1)",
            [format!("{{\"text\":\"{noise}\"}}")],
        )
        .unwrap();
        drop(h);
        let (res, out) = build(&f, "2", 50_000);
        assert_eq!(res.unwrap_err(), BugReportError::TooLarge);
        assert!(!out.exists());
        // The same thread fits under the real cap.
        assert!(build(&f, "2", MAX_BUG_REPORT_BYTES).0.is_ok());
    }
}
