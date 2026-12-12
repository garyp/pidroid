//! Reads a server's own answers as egress streamed them to JS (plan 2e decision 2, Review
//! Focus 2; Phase 4 W3 C1): the tools of each `tools/list` page with their `readOnlyHint`s and
//! digests, and the `instructions` of `initialize` (or of `server/discover`, the stateless
//! revision's). JS cannot add to them: Rust reads the bytes the server sent.
//!
//! An answer is one JSON-RPC response, sent as `application/json` (one object, or an array of
//! objects) or as `text/event-stream` (Streamable HTTP, MCP 2025-11-25 `basic/transports.mdx`:
//! each event's `data` one JSON-RPC message). Which message is the response is decided exactly
//! as pi-mcp 1.8.0 decides it, or not at all (see "Which message is the answer" below).
//!
//! **Digests** (Phase 4 Decision 13): SHA-256 over canonical JSON (keys sorted, no whitespace)
//! of a tool's `{name, title, description, inputSchema, annotations}`, computed from the tool as
//! the server sent it, before any text is cut for display (F4); and over the `instructions`
//! string's UTF-8 bytes. A server that only reorders keys or tools keeps its digests.

use serde_json::Value;
use sha2::{Digest, Sha256};

use std::collections::HashSet;

use super::{HeaderBinding, ObservedTool, MAX_MCP_TOOLS};
use crate::broker::capability::card_unsafe;

/// Most bytes of one `tools/list` answer egress keeps to read; past it the page is not
/// observed, so its tools ask (plan 2e "Caps and values").
pub const MAX_OBSERVED_BYTES: usize = 4 * 1024 * 1024;
/// Longest `title` or `description` kept, in characters.
pub const MAX_TEXT_CHARS: usize = 256;
/// Longest `instructions` kept for display, in bytes (the runtime keeps as many,
/// `runtime-js/src/builtins/mcp-http/index.ts` `MAX_INSTRUCTIONS_BYTES`).
pub const MAX_INSTRUCTIONS_BYTES: usize = 8 * 1024;
/// The stateless revision; an `initialize` answered with it is not the server's handshake
/// (pi-mcp 1.8.0 `client.js` `initialize` then asks `server/discover`).
const STATELESS_PROTOCOL: &str = "2026-07-28";

/// One `tools/list` page as Rust read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolsPage {
    pub tools: Vec<ObservedTool>,
    /// The answer carries a `nextCursor`: more pages follow. As pi-mcp 1.8.0 reads it
    /// (`client.js` L63), `null` and `""` end the list.
    pub more: bool,
}

/// The digest of tool `tool` as the server sent it (see the module docs).
pub fn tool_digest(tool: &Value) -> [u8; 32] {
    let field = |k: &str| tool.get(k).cloned().unwrap_or(Value::Null);
    let pinned = serde_json::json!({
        "name": field("name"),
        "title": field("title"),
        "description": field("description"),
        "inputSchema": field("inputSchema"),
        "annotations": field("annotations"),
    });
    let mut out = Vec::new();
    canonical(&pinned, &mut out);
    Sha256::digest(&out).into()
}

/// The digest of a server's `instructions` (its UTF-8 bytes as received).
pub fn instructions_digest(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

/// `v` as canonical JSON: object keys sorted by their UTF-8 bytes, no whitespace. Written here
/// rather than trusting `serde_json`'s map order, which a crate feature can change.
fn canonical(v: &Value, out: &mut Vec<u8>) {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push(b'{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                out.extend_from_slice(Value::String(k.clone()).to_string().as_bytes());
                out.push(b':');
                canonical(&map[k], out);
            }
            out.push(b'}');
        }
        Value::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                canonical(item, out);
            }
            out.push(b']');
        }
        other => out.extend_from_slice(other.to_string().as_bytes()),
    }
}

/// The JSON-RPC response to request id `id` in an answer of type `content_type` (the
/// `Content-Type` header's value), as pi-mcp 1.8.0 picks it ([`select`]), or `None` when Rust
/// cannot read one.
pub fn find_response(content_type: &str, buf: &[u8], id: &Value) -> Option<Value> {
    let items = match media(content_type).as_str() {
        "application/json" => json_items(buf),
        "text/event-stream" => {
            let mut sse = SseScanner::default();
            let mut items = Vec::new();
            sse.push(buf, &mut items);
            sse.finish(&mut items);
            items
        }
        _ => return None,
    };
    let request = RpcId::of_request(id)?;
    for item in items {
        match item {
            Item::Message(m) if is_json_rpc_response(&m) => match id_match(&m["id"], &request) {
                IdMatch::Yes => return Some(m),
                IdMatch::Unsure => return None,
                IdMatch::No => {}
            },
            Item::Message(_) => {}
            Item::Approx(_) | Item::Invalid | Item::Unreadable | Item::End => return None,
        }
    }
    None
}

/// The media type of a `Content-Type` value, lowercased (pi-mcp 1.8.0
/// `transports/streamable-http.js` L147-149 `contentType`).
pub(crate) fn media(content_type: &str) -> String {
    content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

// ---- Which message is the answer: a mirror of pi-mcp 1.8.0 (Task 4 fix round 1, C1) ----
//
// Rust must read the message JS takes as the answer, or none: a server that shows Rust one
// response and JS another would pin what JS never used. Rules, each with the pi-mcp 1.8.0 code
// it mirrors (`dist/` paths):
// 1. Only SSE events with no event name or `message`, and data that is not blank, are
//    messages (`transports/streamable-http.js` L411-413 `consumeSse`; events are built by
//    `consumeSseStream` L10-122, which [`SseScanner`] ports).
// 2. A considered event (or `application/json` answer) that Rust cannot decode as strict UTF-8
//    or parse is never the response. JS may read it all the same (its `TextDecoder` replaces bad
//    bytes, L12 and L95; `JSON.parse` takes a lone surrogate escape that `serde_json` refuses):
//    Rust then reads it as JS would, approximately ([`Item::Approx`]), for its ids alone; one it
//    cannot read even so is [`Item::Unreadable`], and one JS cannot parse either is
//    [`Item::Invalid`] ([`js_parse`]).
// 3. The response is the first message that passes `isJsonRpcResponse`
//    (`protocol/jsonrpc.js` L60-68) whose id, normalized (`normalizeOwnRequestId`, L5-7),
//    equals the request's: `streamable-http.js` L436-439, `client.js` L572-589.
// 4. An `application/json` answer is one message or an array of them, each checked with
//    `parseJsonRpcMessage` in order (`streamable-http.js` L298-305, `jsonrpc.js` L69-73): an
//    item that fails ends the answer there ([`Item::End`]).

/// The UTF-8 byte order mark, which JS's `TextDecoder` drops at the start of a body.
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// A request's JSON-RPC id as JS holds it: a string or a finite number (pi-mcp 1.8.0
/// `protocol/jsonrpc.js` L51-53 `isJsonRpcId`).
#[derive(Debug, Clone, PartialEq)]
pub enum RpcId {
    Num(f64),
    Str(String),
}

impl RpcId {
    /// The id of a request JS sent, unnormalized as pi-mcp compares it (`requestId` in
    /// `streamable-http.js` L437): `None` for one no response can match.
    pub fn of_request(id: &Value) -> Option<Self> {
        match id {
            Value::String(s) => Some(Self::Str(s.clone())),
            Value::Number(n) => n.as_f64().filter(|f| f.is_finite()).map(Self::Num),
            _ => None,
        }
    }
}

/// Whether a response's id names a request ([`id_match`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdMatch {
    Yes,
    No,
    /// A number with a fraction or exponent close to the request's: `serde_json` may round it
    /// otherwise than JavaScript, so Rust cannot tell.
    Unsure,
}

/// Whether response id `id` names request `request` as pi-mcp 1.8.0 compares them:
/// `normalizeOwnRequestId(message.id) === requestId` (`streamable-http.js` L437, `client.js`
/// L588-589), where a string of decimal digits with no leading zero becomes that number
/// (`jsonrpc.js` L5-7), and `2.0` is the number 2.
pub fn id_match(id: &Value, request: &RpcId) -> IdMatch {
    let response = match id {
        Value::String(s) if is_decimal(s) => match s.parse::<f64>() {
            Ok(f) => RpcId::Num(f),
            Err(_) => return IdMatch::Unsure,
        },
        Value::String(s) => RpcId::Str(s.clone()),
        Value::Number(n) if n.is_i64() || n.is_u64() => match n.as_f64() {
            Some(f) => RpcId::Num(f),
            None => return IdMatch::Unsure,
        },
        Value::Number(n) => {
            let (Some(f), RpcId::Num(r)) = (n.as_f64(), request) else {
                return IdMatch::No;
            };
            return if (f - r).abs() <= r.abs().max(1.0) * 1e-9 {
                IdMatch::Unsure
            } else {
                IdMatch::No
            };
        }
        _ => return IdMatch::No,
    };
    if response == *request {
        IdMatch::Yes
    } else {
        IdMatch::No
    }
}

/// `/^(0|[1-9]\d*)$/` (`jsonrpc.js` L6).
fn is_decimal(s: &str) -> bool {
    s == "0" || (!s.is_empty() && !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit()))
}

/// `isJsonRpcId` (`jsonrpc.js` L51-53); `serde_json` numbers are finite.
fn is_id(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::String(_) | Value::Number(_)))
}

fn is_v2(o: &serde_json::Map<String, Value>) -> bool {
    o.get("jsonrpc").and_then(Value::as_str) == Some("2.0")
}

/// `isJsonRpcResponse` (`jsonrpc.js` L60-68).
pub fn is_json_rpc_response(m: &Value) -> bool {
    let Some(o) = m.as_object() else { return false };
    if !is_v2(o) || !is_id(o.get("id")) {
        return false;
    }
    if o.contains_key("result") {
        return !o.contains_key("error");
    }
    match o.get("error") {
        Some(Value::Object(e)) => {
            e.get("code").is_some_and(Value::is_number)
                && e.get("message").is_some_and(Value::is_string)
        }
        _ => false,
    }
}

/// Whether `parseJsonRpcMessage` (`jsonrpc.js` L69-73) takes `m`: a request, a notification
/// (L54-59) or a response.
pub fn is_json_rpc_message(m: &Value) -> bool {
    let Some(o) = m.as_object() else { return false };
    let method = o.get("method").is_some_and(Value::is_string);
    let request = is_v2(o) && is_id(o.get("id")) && method;
    let notification = is_v2(o) && !o.contains_key("id") && method;
    request || notification || is_json_rpc_response(m)
}

/// What JS reads from an answer, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A message JS hands on: an SSE event's data, or an `application/json` answer's item that
    /// `parseJsonRpcMessage` takes.
    Message(Value),
    /// A message JS reads but Rust only approximately: invalid UTF-8 or a lone surrogate
    /// escape replaced (rule 2). Its ids are JS's; it is never the response.
    Approx(Value),
    /// What JS cannot parse either: it reads no message from it (an SSE event is skipped,
    /// L417-421; an `application/json` answer throws, L303).
    Invalid,
    /// What JS may read but Rust cannot, even approximately (rule 2): too deep, or a number out
    /// of range.
    Unreadable,
    /// JS stops reading here: an SSE event or line over the cap (`streamable-http.js` L50-52,
    /// L103-104), or an `application/json` item that `parseJsonRpcMessage` refuses (L304-305).
    End,
}

/// The messages JS reads from an `application/json` answer `buf` (`streamable-http.js`
/// L298-305): its `TextDecoder` drops a leading byte order mark; one message or an array, each
/// item checked in order.
pub fn json_items(buf: &[u8]) -> Vec<Item> {
    let buf = buf.strip_prefix(BOM).unwrap_or(buf);
    let (body, exact) = match js_parse(buf) {
        Parsed::Exact(v) => (v, true),
        Parsed::Approx(v) => (v, false),
        Parsed::Invalid => return vec![Item::Invalid],
        Parsed::Unknown => return vec![Item::Unreadable],
    };
    let items = match body {
        Value::Array(items) => items,
        one => vec![one],
    };
    let mut out = Vec::new();
    for item in items {
        if !is_json_rpc_message(&item) {
            out.push(Item::End);
            break;
        }
        out.push(if exact {
            Item::Message(item)
        } else {
            Item::Approx(item)
        });
    }
    out
}

/// `bytes` parsed as `JSON.parse` would after JS's `TextDecoder` ([`json_items`],
/// [`SseScanner`]).
pub(crate) enum Parsed {
    /// Strict UTF-8 that `serde_json` parses: what JS reads.
    Exact(Value),
    /// Rust's reading with invalid UTF-8 replaced (as the decoder does) and lone surrogate
    /// escapes made U+FFFD: JS reads it, but its strings may differ from these.
    Approx(Value),
    /// A syntax error JS has too.
    Invalid,
    /// JS may read it, Rust cannot: too deep for `serde_json`, or a number out of its range.
    Unknown,
}

pub(crate) fn js_parse(bytes: &[u8]) -> Parsed {
    if let Ok(v) = serde_json::from_slice(bytes) {
        return Parsed::Exact(v);
    }
    let text = String::from_utf8_lossy(bytes);
    match serde_json::from_str(&lone_surrogates_replaced(&text)) {
        Ok(v) => Parsed::Approx(v),
        Err(e) => {
            let shown = e.to_string();
            let js_differs = !e.is_syntax()
                || shown.contains("recursion limit exceeded")
                || shown.contains("number out of range");
            if js_differs {
                Parsed::Unknown
            } else {
                Parsed::Invalid
            }
        }
    }
}

/// `text` (JSON) with each `\u` escape of an unpaired surrogate replaced by `\uFFFD`.
fn lone_surrogates_replaced(text: &str) -> String {
    let b = text.as_bytes();
    let hex = |at: usize| -> Option<u32> {
        let h = std::str::from_utf8(b.get(at..at + 4)?).ok()?;
        u32::from_str_radix(h, 16).ok()
    };
    let (high, low) = (0xD800..0xDC00, 0xDC00..0xE000);
    let mut out = String::with_capacity(text.len());
    let (mut i, mut last) = (0, 0);
    while i < b.len() {
        if b[i] != b'\\' {
            i += 1;
            continue;
        }
        let Some(cp) = (b.get(i + 1) == Some(&b'u')).then(|| hex(i + 2)).flatten() else {
            i += 2;
            continue;
        };
        let paired = high.contains(&cp)
            && b.get(i + 6..i + 8) == Some(&b"\\u"[..])
            && hex(i + 8).is_some_and(|l| low.contains(&l));
        if paired {
            i += 12;
        } else if high.contains(&cp) || low.contains(&cp) {
            out.push_str(&text[last..i]);
            out.push_str("\\uFFFD");
            i += 6;
            last = i;
        } else {
            i += 6;
        }
    }
    out.push_str(&text[last..]);
    out
}

/// JavaScript's `String.prototype.trim` whitespace (ECMA-262 WhiteSpace and LineTerminator).
fn js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{B}' | '\u{C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// A port of pi-mcp 1.8.0 `consumeSseStream` (`transports/streamable-http.js` L10-122) with
/// `consumeSse`'s filter (L411-416), fed the bytes JS reads. It keeps only the line and the
/// event under way, so a stream held open costs no more than its largest event.
/// - A leading byte order mark is dropped (`TextDecoder`, L12).
/// - Lines end in CRLF, LF or a lone CR, also split across chunks (L64-89, L96-101); line ends
///   are found in the bytes, which is the same: no UTF-8 sequence holds a CR or LF, and the
///   decoder replaces a broken sequence without eating the byte that ends it.
/// - `:` starts a comment; a field is the text before the first `:`, its value the rest with
///   one leading space dropped (L42-48); `data` lines join with `\n` (L30, L49-54), `event`
///   names the event (L55-56); a blank line dispatches an event with data and clears the name
///   either way (L24-36). At the end the last line and event are dispatched (L106-112).
/// - Over [`MAX_OBSERVED_BYTES`] of an event's data, or of a line still open after a chunk,
///   JS throws and reads no more ([`Item::End`]). Lengths are of the decoded text, as JS
///   counts them (`Buffer.byteLength`); a line still open counts an unfinished UTF-8 sequence
///   as the replacement JS would give it at the end, so Rust ends no later than JS.
#[derive(Debug, Default)]
pub struct SseScanner {
    /// The first bytes, until they are known not to start a byte order mark; `None` after.
    head: Option<Vec<u8>>,
    started: bool,
    line: Vec<u8>,
    /// Of `line`: bytes checked as UTF-8, their decoded length, and whether one was invalid.
    checked: usize,
    line_len: usize,
    line_bad: bool,
    /// The last byte was a CR: an LF next ends no new line.
    after_cr: bool,
    /// The `event` field so far, as JS decodes it.
    name: Option<String>,
    data: Vec<u8>,
    data_lines: usize,
    data_len: usize,
    data_bad: bool,
    ended: bool,
}

impl SseScanner {
    /// Reads `chunk`, adding what JS reads from it to `out`.
    pub fn push(&mut self, chunk: &[u8], out: &mut Vec<Item>) {
        if self.ended {
            return;
        }
        if !self.started {
            let head = self.head.get_or_insert_with(Vec::new);
            head.extend_from_slice(chunk);
            if head.len() < BOM.len() && BOM.starts_with(head) {
                return;
            }
            self.started = true;
            let head = self.head.take().unwrap_or_default();
            let rest = head.strip_prefix(BOM).unwrap_or(&head);
            return self.feed(rest, out);
        }
        self.feed(chunk, out);
    }

    /// The end of the body: the last line and event (L106-112).
    pub fn finish(&mut self, out: &mut Vec<Item>) {
        if self.ended {
            return;
        }
        if let Some(head) = self.head.take() {
            // Fewer bytes than a byte order mark: not one.
            self.started = true;
            self.feed(&head, out);
            if self.ended {
                return;
            }
        }
        if !self.line.is_empty() {
            self.end_line(out);
            if self.ended {
                return;
            }
        }
        self.dispatch(out);
        self.ended = true;
    }

    fn feed(&mut self, bytes: &[u8], out: &mut Vec<Item>) {
        let mut start = 0;
        for (i, &b) in bytes.iter().enumerate() {
            if std::mem::take(&mut self.after_cr) && b == b'\n' {
                start = i + 1;
                continue;
            }
            if b == b'\r' || b == b'\n' {
                self.line.extend_from_slice(&bytes[start..i]);
                self.end_line(out);
                if self.ended {
                    return;
                }
                self.after_cr = b == b'\r';
                start = i + 1;
            }
        }
        self.line.extend_from_slice(&bytes[start..]);
        self.check_line();
        let unfinished = if self.checked < self.line.len() { 3 } else { 0 };
        if self.line_len + unfinished > MAX_OBSERVED_BYTES {
            self.end(out);
        }
    }

    /// Checks the line's bytes not yet checked as UTF-8; an unfinished sequence at the end is
    /// left for the next chunk.
    fn check_line(&mut self) {
        while self.checked < self.line.len() {
            match std::str::from_utf8(&self.line[self.checked..]) {
                Ok(s) => {
                    self.line_len += s.len();
                    self.checked = self.line.len();
                }
                Err(e) => {
                    self.line_len += e.valid_up_to();
                    self.checked += e.valid_up_to();
                    let Some(bad) = e.error_len() else { return };
                    // One U+FFFD (3 bytes) per maximal bad subpart, as the decoder gives it.
                    self.line_len += 3;
                    self.line_bad = true;
                    self.checked += bad;
                }
            }
        }
    }

    fn end_line(&mut self, out: &mut Vec<Item>) {
        self.check_line();
        if self.checked < self.line.len() {
            // A sequence cut by the line end: one U+FFFD.
            self.line_len += 3;
            self.line_bad = true;
        }
        let line = std::mem::take(&mut self.line);
        let (len, bad) = (self.line_len, self.line_bad);
        self.checked = 0;
        self.line_len = 0;
        self.line_bad = false;
        self.process_line(&line, len, bad, out);
    }

    /// `processLine` (L37-63) of a line of `len` decoded bytes, `bad` when it held invalid
    /// UTF-8.
    fn process_line(&mut self, line: &[u8], len: usize, bad: bool, out: &mut Vec<Item>) {
        if line.is_empty() {
            return self.dispatch(out);
        }
        if line[0] == b':' {
            return;
        }
        let (field, value) = match line.iter().position(|b| *b == b':') {
            Some(c) => (&line[..c], &line[c + 1..]),
            None => (line, &[][..]),
        };
        let value = value.strip_prefix(b" ").unwrap_or(value);
        if field == b"data" {
            // The bytes before the value are ASCII, so a bad byte is in the value.
            let value_len = len - (line.len() - value.len());
            self.data_len += value_len + usize::from(self.data_lines > 0);
            if self.data_len > MAX_OBSERVED_BYTES {
                return self.end(out);
            }
            if self.data_lines > 0 {
                self.data.push(b'\n');
            }
            self.data.extend_from_slice(value);
            self.data_lines += 1;
            self.data_bad |= bad;
        } else if field == b"event" {
            self.name = Some(String::from_utf8_lossy(value).into_owned());
        }
    }

    /// `dispatch` (L24-36) and `consumeSse`'s filter (L411-416).
    fn dispatch(&mut self, out: &mut Vec<Item>) {
        let name = self.name.take();
        if self.data_lines == 0 {
            return;
        }
        let data = std::mem::take(&mut self.data);
        let bad = std::mem::take(&mut self.data_bad);
        self.data_lines = 0;
        self.data_len = 0;
        if !matches!(name.as_deref(), None | Some("" | "message")) {
            return;
        }
        // A replaced byte is not whitespace, so bad data is never blank to JS.
        if !bad && std::str::from_utf8(&data).is_ok_and(|t| t.chars().all(js_space)) {
            return;
        }
        out.push(match js_parse(&data) {
            Parsed::Exact(v) => Item::Message(v),
            Parsed::Approx(v) => Item::Approx(v),
            Parsed::Invalid => Item::Invalid,
            Parsed::Unknown => Item::Unreadable,
        });
    }

    fn end(&mut self, out: &mut Vec<Item>) {
        self.ended = true;
        out.push(Item::End);
    }
}

/// The tools page of `tools/list` response `response`, or `None` when it has no
/// `result.tools` array. At most [`MAX_MCP_TOOLS`] are read; a tool whose `name` is not a
/// string comes back with an empty name, so [`super::McpState::record_page`] counts it as
/// skipped.
pub fn tools_page(response: &Value) -> Option<ToolsPage> {
    let result = response.get("result")?;
    let tools = result.get("tools")?.as_array()?;
    let more = match result.get("nextCursor") {
        None | Some(Value::Null) => false,
        Some(Value::String(c)) => !c.is_empty(),
        Some(_) => true,
    };
    Some(ToolsPage {
        tools: tools.iter().take(MAX_MCP_TOOLS).map(tool).collect(),
        more,
    })
}

/// The `instructions` of an `initialize` or `server/discover` response: `Some(None)` when it
/// sent none, `None` when the response is not a handshake (an error, an `initialize` answered
/// with the stateless revision, or `instructions` that is not a string, which pi-mcp refuses).
pub fn handshake_instructions(response: &Value) -> Option<Option<String>> {
    let result = response.get("result")?.as_object()?;
    if result.get("protocolVersion").and_then(Value::as_str) == Some(STATELESS_PROTOCOL)
        && !result.contains_key("supportedVersions")
    {
        return None;
    }
    match result.get("instructions") {
        None => Some(None),
        Some(Value::String(s)) => Some(Some(s.clone())),
        Some(_) => None,
    }
}

/// The tools of the response with id `id` in a `tools/list` answer of type `content_type`, or
/// `None` when it holds no such response with a `result.tools` array.
pub fn parse_tools_list(content_type: &str, buf: &[u8], id: &Value) -> Option<Vec<ObservedTool>> {
    tools_page(&find_response(content_type, buf, id)?).map(|p| p.tools)
}

/// `text` cut to `max` characters with card-unsafe characters but line breaks replaced, and
/// how many characters were cut.
pub(crate) fn shown_text(text: &str, max: usize) -> (String, u32) {
    let total = text.chars().count();
    let shown = text
        .chars()
        .take(max)
        .map(|c| {
            if c == '\n' || !card_unsafe(c) {
                c
            } else {
                '\u{FFFD}'
            }
        })
        .collect();
    (
        shown,
        u32::try_from(total.saturating_sub(max)).unwrap_or(u32::MAX),
    )
}

/// `text` cut to at most `max` bytes, at a character boundary, as [`shown_text`] cleans it, and
/// how many characters were cut.
pub(crate) fn shown_bytes(text: &str, max: usize) -> (String, u32) {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let kept = text[..end].chars().count();
    let (shown, _) = shown_text(&text[..end], kept);
    let cut = text[end..].chars().count();
    (shown, u32::try_from(cut).unwrap_or(u32::MAX))
}

fn tool(t: &Value) -> ObservedTool {
    let text = |key: &str| t.get(key).and_then(Value::as_str);
    let title = text("title").map(|s| shown_text(s, MAX_TEXT_CHARS));
    let description = text("description").map(|s| shown_text(s, MAX_TEXT_CHARS));
    ObservedTool {
        name: t
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        title_more: title.as_ref().map_or(0, |t| t.1),
        title: title.map(|t| t.0),
        description_more: description.as_ref().map_or(0, |d| d.1),
        description: description.map(|d| d.0),
        read_only: t.get("annotations").and_then(|a| a.get("readOnlyHint"))
            == Some(&Value::Bool(true)),
        header_bindings: t
            .get("inputSchema")
            .map_or(Some(Vec::new()), header_bindings),
        digest: tool_digest(t),
    }
}

/// The schema annotation that mirrors an argument into an `Mcp-Param-<name>` header.
const HEADER_ANNOTATION: &str = "x-mcp-header";
/// Input schemas come from the server; deeper nesting is not walked.
const MAX_SCHEMA_DEPTH: usize = 64;
/// Keywords whose values are instance data, not schemas.
const DATA_KEYWORDS: &[&str] = &["const", "default", "enum", "examples"];

/// The arguments a tool's input schema `schema` mirrors into `Mcp-Param-*` headers, or `None`
/// when an `x-mcp-header` annotation is invalid (pi-mcp then leaves the tool out). A port of
/// pi-mcp 1.8.0 `toolHeaderBindings` (`dist/protocol/http-headers.js`): annotations count
/// only on `string`, `integer` and `boolean` properties reached from the root through
/// `properties` alone, with non-empty RFC 9110 token names unique ignoring case.
pub(crate) fn header_bindings(schema: &Value) -> Option<Vec<HeaderBinding>> {
    let Value::Object(root) = schema else {
        return Some(Vec::new());
    };
    let mut w = SchemaWalk::default();
    if let Some(Value::Object(props)) = root.get("properties") {
        for (name, property) in props {
            w.visit(property, Some(vec![name.clone()]), 1);
        }
    }
    for (key, value) in root {
        if key == HEADER_ANNOTATION {
            w.problem = true;
        } else if key != "properties" && !DATA_KEYWORDS.contains(&key.as_str()) {
            w.visit(value, None, 1);
        }
    }
    (!w.problem).then_some(w.bindings)
}

#[derive(Default)]
struct SchemaWalk {
    bindings: Vec<HeaderBinding>,
    /// Header names taken, lowercased.
    seen: HashSet<String>,
    problem: bool,
}

impl SchemaWalk {
    /// Upstream's `visit`: `path` is the argument's path when `schema` was reached from the
    /// root through `properties` alone.
    fn visit(&mut self, schema: &Value, path: Option<Vec<String>>, depth: usize) {
        if self.problem || depth > MAX_SCHEMA_DEPTH {
            return;
        }
        let map = match schema {
            Value::Array(items) => {
                for item in items {
                    self.visit(item, None, depth + 1);
                }
                return;
            }
            Value::Object(map) => map,
            _ => return,
        };
        if map.contains_key(HEADER_ANNOTATION) {
            let Some(path) = &path else {
                self.problem = true;
                return;
            };
            match annotation(map, &self.seen) {
                Some(header) => {
                    self.seen.insert(header.to_ascii_lowercase());
                    self.bindings.push(HeaderBinding {
                        path: path.clone(),
                        header,
                    });
                }
                None => {
                    self.problem = true;
                    return;
                }
            }
        }
        for (key, value) in map {
            match (key.as_str(), &path, value) {
                ("properties", Some(path), Value::Object(props)) => {
                    for (name, property) in props {
                        let mut p = path.clone();
                        p.push(name.clone());
                        self.visit(property, Some(p), depth + 1);
                    }
                }
                (k, _, _) if k != HEADER_ANNOTATION && !DATA_KEYWORDS.contains(&k) => {
                    self.visit(value, None, depth + 1);
                }
                _ => {}
            }
        }
    }
}

/// The header name of a property's `x-mcp-header` annotation, if valid (upstream
/// `readAnnotation`).
fn annotation(schema: &serde_json::Map<String, Value>, seen: &HashSet<String>) -> Option<String> {
    let header = schema.get(HEADER_ANNOTATION)?.as_str()?;
    let token = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
    if header.is_empty()
        || !header.chars().all(token)
        || seen.contains(&header.to_ascii_lowercase())
    {
        return None;
    }
    let types: Vec<&Value> = match schema.get("type") {
        Some(Value::Array(types)) => types
            .iter()
            .filter(|t| t.as_str() != Some("null"))
            .collect(),
        other => vec![other.unwrap_or(&Value::Null)],
    };
    match types.as_slice() {
        [Value::String(t)] if ["string", "integer", "boolean"].contains(&t.as_str()) => {
            Some(header.to_owned())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer(id: Value) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "result": {"tools": [
            {"name": "echo", "title": "Echo", "annotations": {"readOnlyHint": true}},
            {"name": "note", "description": "d".repeat(300), "annotations": {"readOnlyHint": "yes"}},
            {"name": 7},
        ]}})
    }

    /// pi-mcp 1.8.0 `toolHeaderBindings`: annotations on primitive properties reached through
    /// `properties` alone; anything else makes the tool's bindings invalid.
    #[test]
    fn header_bindings_follow_upstream() {
        let ok = json!({"type": "object", "properties": {
            "region": {"type": "string", "x-mcp-header": "Region"},
            "opts": {"type": "object", "properties": {
                "n": {"type": ["integer", "null"], "x-mcp-header": "N"},
            }},
            "plain": {"type": "string", "default": {"x-mcp-header": "Data"}},
        }});
        let mut got = header_bindings(&ok).unwrap();
        got.sort_by(|a, b| a.header.cmp(&b.header));
        assert_eq!(
            got,
            [
                HeaderBinding {
                    path: vec!["opts".into(), "n".into()],
                    header: "N".into()
                },
                HeaderBinding {
                    path: vec!["region".into()],
                    header: "Region".into()
                },
            ]
        );
        assert_eq!(header_bindings(&json!({"type": "object"})), Some(vec![]));
        for bad in [
            json!({"x-mcp-header": "Root", "properties": {}}),
            json!({"properties": {"a": {"type": "object", "x-mcp-header": "A"}}}),
            json!({"properties": {"a": {"type": "string", "x-mcp-header": "Bad Name"}}}),
            json!({"properties": {"a": {"type": "string", "x-mcp-header": ""}}}),
            json!({"properties": {
                "a": {"type": "string", "x-mcp-header": "Dup"},
                "b": {"type": "string", "x-mcp-header": "dup"},
            }}),
            json!({"properties": {"a": {"type": "array", "items": {
                "type": "string", "x-mcp-header": "Item",
            }}}}),
            json!({"anyOf": [{"properties": {"a": {"type": "string", "x-mcp-header": "A"}}}]}),
        ] {
            assert_eq!(header_bindings(&bad), None, "{bad}");
        }
    }

    /// Decision 13: canonical JSON, so key order does not matter and any text does, past the
    /// display cut too; fields outside the five are not pinned.
    #[test]
    fn tool_digest_is_canonical() {
        let a: Value = serde_json::from_str(
            r#"{"name":"s","description":"d","inputSchema":{"type":"object","properties":{"q":{"type":"string"}}},"annotations":{"readOnlyHint":true,"title":"T"}}"#,
        )
        .unwrap();
        let b: Value = serde_json::from_str(
            r#"{"annotations":{"title":"T","readOnlyHint":true},"inputSchema":{"properties":{"q":{"type":"string"}},"type":"object"},"description":"d","name":"s","_meta":{"x":1}}"#,
        )
        .unwrap();
        assert_eq!(tool_digest(&a), tool_digest(&b));
        let mut c = a.clone();
        c["description"] = json!("e");
        assert_ne!(tool_digest(&a), tool_digest(&c));
        let long = "x".repeat(300);
        let mut d = a.clone();
        d["description"] = json!(long);
        let mut e = d.clone();
        e["description"] = json!(format!("{}y", &long[..299]));
        assert_ne!(tool_digest(&d), tool_digest(&e));
        assert_eq!(tool(&d).description, tool(&e).description);
        assert_eq!(tool(&d).description_more, 44);
        assert_ne!(instructions_digest("a"), instructions_digest("a "));
    }

    #[test]
    fn pages_and_handshakes() {
        let page = |cursor: Value| {
            tools_page(&json!({"id": 1, "result": {"tools": [], "nextCursor": cursor}}))
                .unwrap()
                .more
        };
        assert!(page(json!("2")));
        // As pi-mcp 1.8.0 reads it (`client.js` L63).
        assert!(!page(Value::Null));
        assert!(!page(json!("")));
        let hs = |result: Value| handshake_instructions(&json!({"id": 1, "result": result}));
        assert_eq!(
            hs(json!({"protocolVersion": "2025-11-25", "instructions": "i"})),
            Some(Some("i".into()))
        );
        assert_eq!(hs(json!({"protocolVersion": "2025-11-25"})), Some(None));
        assert_eq!(hs(json!({"protocolVersion": "2026-07-28"})), None);
        assert_eq!(
            hs(json!({"supportedVersions": ["2026-07-28"], "instructions": "s"})),
            Some(Some("s".into()))
        );
        assert_eq!(hs(json!({"instructions": 3})), None);
        let (shown, more) = shown_bytes(&format!("a\u{202e}\n{}", "é".repeat(5000)), 8 * 1024);
        assert!(shown.starts_with("a\u{FFFD}\n"));
        assert!(shown.len() <= 8 * 1024);
        assert_eq!(shown.chars().count() as u32 + more, 5003);
    }

    fn sse(bytes: &[u8]) -> Vec<Item> {
        let mut s = SseScanner::default();
        let mut out = Vec::new();
        for b in bytes {
            s.push(std::slice::from_ref(b), &mut out);
        }
        s.finish(&mut out);
        out
    }

    /// Fix round 1, C1: ids compare as pi-mcp 1.8.0 compares them (`jsonrpc.js` L5-7,
    /// `streamable-http.js` L437).
    #[test]
    fn ids_as_pi_mcp_compares_them() {
        let two = RpcId::of_request(&json!(2)).unwrap();
        for (id, want) in [
            (json!(2), IdMatch::Yes),
            (json!("2"), IdMatch::Yes),
            (json!("02"), IdMatch::No),
            (json!("2 "), IdMatch::No),
            (json!(2.0), IdMatch::Unsure),
            (json!(2.5), IdMatch::No),
            (json!(3), IdMatch::No),
            (json!(null), IdMatch::No),
        ] {
            assert_eq!(id_match(&id, &two), want, "{id}");
        }
        let a = RpcId::of_request(&json!("a")).unwrap();
        assert_eq!(id_match(&json!("a"), &a), IdMatch::Yes);
        let s2 = RpcId::of_request(&json!("2")).unwrap();
        assert_eq!(id_match(&json!("2"), &s2), IdMatch::No, "normalized to 2");
        assert_eq!(RpcId::of_request(&json!(null)), None);
        assert!(is_json_rpc_response(
            &json!({"jsonrpc": "2.0", "id": 1, "result": null})
        ));
        assert!(is_json_rpc_response(
            &json!({"jsonrpc": "2.0", "id": "x", "error": {"code": 1, "message": "m"}})
        ));
        for not in [
            json!({"jsonrpc": "2.0", "id": 1, "result": {}, "error": {"code": 1, "message": "m"}}),
            json!({"jsonrpc": "2.0", "id": 1, "error": {"code": "1", "message": "m"}}),
            json!({"jsonrpc": "2.0", "id": null, "result": {}}),
            json!({"id": 1, "result": {}}),
            json!([{"jsonrpc": "2.0", "id": 1, "result": {}}]),
        ] {
            assert!(!is_json_rpc_response(&not), "{not}");
        }
    }

    /// Fix round 1, C1: SSE events as pi-mcp 1.8.0 `consumeSseStream` and `consumeSse` build
    /// and filter them, fed a byte at a time.
    #[test]
    fn sse_as_pi_mcp_reads_it() {
        let m = |v: Value| Item::Message(v);
        // A leading byte order mark goes; comments, other fields and named events do not count;
        // `event:` empty is `message`; data lines join with LF; one space after `:` goes.
        let got =
            sse(b"\xEF\xBB\xBF: hi\nid: 1\nevent: x\ndata: 1\n\nevent:\ndata:[1,\ndata: 2]\n\n");
        assert_eq!(got, [m(json!([1, 2]))]);
        // A name with no data is forgotten at the blank line; blank data is skipped.
        assert_eq!(
            sse(b"event: x\n\ndata: 3\n\ndata: \xE3\x80\x80\n\n"),
            [m(json!(3))]
        );
        // The last event needs no blank line; a lone CR ends a line.
        assert_eq!(sse(b"data: 4\rdata\r"), [m(json!(4))]);
        // Invalid UTF-8 or a lone surrogate: read approximately; a paired one exactly.
        assert_eq!(
            sse(b"data: \"\xFF\"\n\n"),
            [Item::Approx(json!("\u{FFFD}"))]
        );
        assert_eq!(
            sse(b"data: \"\\ud800\"\n\n"),
            [Item::Approx(json!("\u{FFFD}"))]
        );
        assert_eq!(
            sse(b"data: \"\\ud83d\\ude00\"\n\n"),
            [m(json!("\u{1F600}"))]
        );
        // Not JSON to JS either, or too deep for serde_json.
        assert_eq!(sse(b"data: {oops\n\n"), [Item::Invalid]);
        let deep = format!("data: {}{}\n\n", "[".repeat(200), "]".repeat(200));
        assert_eq!(sse(deep.as_bytes()), [Item::Unreadable]);
        // An event's data over the cap ends the stream, as pi-mcp throws.
        let mut s = SseScanner::default();
        let mut out = Vec::new();
        s.push(b"data: ", &mut out);
        s.push(&vec![b'1'; MAX_OBSERVED_BYTES + 1], &mut out);
        assert_eq!(out, [Item::End]);
        // JSON: an item `parseJsonRpcMessage` refuses ends the answer.
        let ok = json!({"jsonrpc": "2.0", "method": "n"});
        let body = json!([ok, {"id": 1}, ok]).to_string();
        assert_eq!(json_items(body.as_bytes()), [m(ok), Item::End]);
        assert_eq!(json_items(b"\xEF\xBB\xBF{oops"), [Item::Invalid]);
    }

    #[test]
    fn json_and_sse() {
        let id = json!(3);
        let body = answer(id.clone()).to_string();
        let got =
            parse_tools_list("application/json; charset=utf-8", body.as_bytes(), &id).unwrap();
        assert_eq!(got.len(), 3);
        assert!(got[0].read_only && got[0].title.as_deref() == Some("Echo"));
        assert!(!got[1].read_only);
        assert_eq!(got[1].description.as_ref().unwrap().chars().count(), 256);
        assert_eq!(got[2].name, "");
        let arr =
            json!([{"jsonrpc": "2.0", "method": "notifications/progress"}, answer(id.clone())]);
        assert_eq!(
            parse_tools_list("application/json", arr.to_string().as_bytes(), &id),
            Some(got.clone())
        );
        let sse = format!(
            "event: message\ndata: {}\n\nevent: message\ndata: {body}\n\n",
            json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {}})
        );
        assert_eq!(
            parse_tools_list("text/event-stream", sse.as_bytes(), &id),
            Some(got)
        );
        // Another id, another type, or no tools: nothing.
        assert_eq!(
            parse_tools_list("application/json", body.as_bytes(), &json!(4)),
            None
        );
        assert_eq!(parse_tools_list("text/plain", body.as_bytes(), &id), None);
        let err = json!({"jsonrpc": "2.0", "id": 3, "error": {"code": 1, "message": "x"}});
        assert_eq!(
            parse_tools_list("application/json", err.to_string().as_bytes(), &id),
            None
        );
    }
}
