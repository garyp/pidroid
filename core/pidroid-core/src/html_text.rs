//! HTML to plain text for the `web_fetch` built-in (plan 1d Task 8), in Rust, outside the
//! QuickJS CPU slice and heap: html5ever's tokenizer and the `html2text` crate (which parses with
//! html5ever's tree builder).
//!
//! The JS tool hands over at most [`MAX_HTML_BYTES`] of the response body; Rust decodes it as
//! UTF-8 (lossy), converts it on a blocking thread and returns at most `maxBytes` of text.
//!
//! **Bounded first** ([`outline`]). A tree builder is not linear on hostile markup: html5ever's
//! scope checks scan the stack of open elements (quadratic in the nesting depth; 512 KiB of
//! `<div>x` ran for over two minutes in a debug build), misnested formatting elements are
//! reconstructed again and again, and html2text renders recursively. So the page is first
//! tokenized with html5ever's own tokenizer (linear) and rewritten as a small, well-nested
//! document that html2text then converts:
//! - only text-structure elements are kept (`p`, `div`, `h1`–`h6`, `ul`, `ol`, `li`, `pre`,
//!   `blockquote`, `br`); sectioning, definition-list and table-row elements become `div`; table
//!   cells become a space; `hr` becomes a `---` paragraph; no formatting element (so html5ever's
//!   list of active formatting elements stays empty) and no table (no foster parenting) remains;
//! - links become their text then ` [href]` (fragment-only and empty hrefs are not shown);
//! - the content of `script`, `style`, `title`, `noscript`, `template`, `iframe` and the other
//!   raw-text elements is dropped; images and every attribute but `href` are dropped;
//! - every element it keeps is closed by its own close tag, at most [`MAX_DEPTH`] deep; deeper
//!   opens and close tags that match nothing open are dropped;
//! - at most [`MAX_ELEMENTS`] elements are written (a space stands in for later ones), and at
//!   most two line breaks or rules in a row, which bounds html2text's memory (about a kilobyte
//!   per node); each line break inside `pre` counts as an element too;
//! - prefixing containers (`blockquote`, `ul`, `ol`, `li`), whose prefix html2text repeats on every
//!   line inside them, nest at most [`MAX_PREFIX_DEPTH`] deep, which bounds the output to a few
//!   MB.
//!
//! Before the tokenizer, [`limit_tags`] cuts every tag to [`MAX_TAG_BYTES`]: html5ever checks
//! each attribute against the tag's earlier ones, quadratic in the attributes of one tag (one
//! `<div` with 100k attributes took 6 s in a release build). It does not follow the tokenizer's
//! states (a tag in a comment or raw text, an `=` that starts an unquoted value), so the tokenizer
//! itself is also bounded: it is fed [`TOKENIZE_CHUNK`] bytes at a time and stopped after
//! [`TOKENIZE_TIME`]; the page before that point is converted and `timeCut` says so. Only
//! pathological pages reach that limit, so only their output depends on the device's speed.
//!
//! The tree builder only ever closes elements implicitly (a `p` before a block, an `li` before an
//! `li`), never opens one, so its stack stays at most `MAX_DEPTH` deep and every scan is bounded.
//!
//! **Look** (the plan's html-to-text options as far as html2text goes): no wrapping (a wide
//! render width with `allow_width_overflow`, so deep lists never fail `TooNarrow`), links as
//! `text [url]`, images skipped, scripts and styles dropped, `#` heading prefixes, `* ` and `1. `
//! list items, `> ` quotes, runs of blank lines reduced to one.
//!
//! Host function:
//!
//! | Function | Arguments | Result |
//! |---|---|---|
//! | `html_text` | `{html: {$buf}, maxBytes}` | `{text, cut, nestingCut, timeCut}` |
//!
//! `cut` is true when the text was longer than `maxBytes` (cut at a character boundary);
//! `nestingCut` when tags deeper than [`MAX_DEPTH`] were dropped; `timeCut` when tokenizing ran
//! out of [`TOKENIZE_TIME`] and only the page before that point was converted.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::FutureExt;
use html2text::render::{TaggedLine, TextDecorator};
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::LocalName;
use html5ever::tokenizer::{
    BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};
use serde_json::{json, Value};

use crate::runtime::{HostFn, HostTable, Message};

/// The most HTML converted (F15).
pub const MAX_HTML_BYTES: usize = 512 * 1024;
/// The most text returned.
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;
/// The deepest element nesting kept.
pub const MAX_DEPTH: usize = 128;
/// The most elements written: html2text needs about a kilobyte per node, and a page of nothing but
/// `<p>x` would otherwise make a hundred thousand.
pub const MAX_ELEMENTS: usize = 16_384;
/// The most bytes of one tag the tokenizer sees: html5ever checks each new attribute against the
/// tag's earlier ones, which is quadratic in the attributes of one tag ([`limit_tags`]).
pub const MAX_TAG_BYTES: usize = 2048;
/// The deepest nesting of elements html2text prefixes every line of (`blockquote`, `ul`, `ol`,
/// `li`): each level repeats its prefix on every line, so their depth multiplies the output.
pub const MAX_PREFIX_DEPTH: usize = 16;
/// The wall time tokenizing one page may take. [`limit_tags`] bounds the tokenizer's quadratic
/// attribute check for tags it can see, but it does not follow the tokenizer's states (a tag
/// inside a comment or raw text, an `=` that starts an unquoted value), so the tokenizer is fed
/// [`TOKENIZE_CHUNK`] bytes at a time and stopped once this is spent. Only pathological pages
/// get near it, so only their output depends on the device's speed.
pub const TOKENIZE_TIME: Duration = Duration::from_millis(1500);
/// Bytes fed to the tokenizer between deadline checks; one chunk of the worst attribute flood
/// costs at most about 85 ms in a release build on a desktop (150 ms at 4 KiB).
pub const TOKENIZE_CHUNK: usize = 2048;
/// The render width: wide enough that text is practically never wrapped.
const WIDTH: usize = 10_000;

/// `html` (UTF-8, lossy; at most [`MAX_HTML_BYTES`] used) as plain text, and whether tags nested
/// deeper than [`MAX_DEPTH`] were dropped.
pub fn html_to_text(html: &[u8]) -> Converted {
    let deadline = Instant::now() + TOKENIZE_TIME;
    let html = String::from_utf8_lossy(&html[..html.len().min(MAX_HTML_BYTES)]);
    let (html, nesting_cut, time_cut) = outline_until(&limit_tags(&html), deadline);
    let config = html2text::config::with_decorator(WebDecorator::default())
        .allow_width_overflow()
        .no_table_borders()
        .no_link_wrapping()
        .link_footnotes(false);
    let text = match config.string_from_read(html.as_bytes(), WIDTH) {
        Ok(t) => collapse(&t),
        Err(e) => format!("[HTML could not be converted: {e}]"),
    };
    Converted {
        text,
        nesting_cut,
        time_cut,
    }
}

/// A converted page.
#[derive(Debug)]
pub struct Converted {
    pub text: String,
    /// Tags nested deeper than [`MAX_DEPTH`] (or prefixing containers deeper than
    /// [`MAX_PREFIX_DEPTH`]) were dropped.
    pub nesting_cut: bool,
    /// Tokenizing ran out of [`TOKENIZE_TIME`]: only the page before that point was converted.
    pub time_cut: bool,
}

/// What the outline does with an element.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// Kept under this name.
    Keep(&'static str),
    /// A line break, written as this markup (`<br>`).
    Void(&'static str),
    /// Replaced by this text-structure markup, nothing pushed (`hr`, table cells).
    Insert(&'static str),
    /// A link: its `href` follows its text.
    Link,
    /// Its content is raw text the tokenizer reads up to its close tag; dropped.
    DropRaw(RawKind),
    /// Dropped; its content stays.
    Unwrap,
}

fn role(name: &str) -> Role {
    match name {
        "p" | "div" | "ul" | "ol" | "li" | "pre" | "blockquote" | "h1" | "h2" | "h3" | "h4"
        | "h5" | "h6" => Role::Keep(match name {
            "p" => "p",
            "div" => "div",
            "ul" => "ul",
            "ol" => "ol",
            "li" => "li",
            "pre" => "pre",
            "blockquote" => "blockquote",
            "h1" => "h1",
            "h2" => "h2",
            "h3" => "h3",
            "h4" => "h4",
            "h5" => "h5",
            _ => "h6",
        }),
        "section" | "article" | "main" | "nav" | "header" | "footer" | "aside" | "figure"
        | "figcaption" | "form" | "fieldset" | "address" | "details" | "summary" | "center"
        | "dl" | "dt" | "dd" | "table" | "caption" | "tr" | "legend" | "menu" | "hgroup"
        | "search" | "dialog" | "body" => Role::Keep("div"),
        "br" => Role::Void("<br>"),
        "hr" => Role::Insert("<p>---</p>"),
        "td" | "th" => Role::Insert(" "),
        "a" => Role::Link,
        "script" => Role::DropRaw(RawKind::ScriptData),
        "style" | "xmp" | "iframe" | "noembed" | "noframes" | "noscript" | "template" => {
            Role::DropRaw(RawKind::Rawtext)
        }
        "title" | "textarea" => Role::DropRaw(RawKind::Rcdata),
        _ => Role::Unwrap,
    }
}

/// Whether html2text repeats a prefix of `name` on every line inside it.
fn prefixes(name: &str) -> bool {
    matches!(name, "blockquote" | "ul" | "ol" | "li")
}

/// `html` with every tag cut to its first [`MAX_TAG_BYTES`]: past that, the rest of the tag (its
/// later attributes) is dropped, an open quoted value is closed and the tag ends with `>`. One
/// linear pass over the bytes, reading tags as the tokenizer does: a tag starts at `<` (or `</`)
/// followed by an ASCII letter and ends at the first `>` outside a quoted attribute value; a
/// value is quoted when `"` or `'` follows its `=` (after optional whitespace). An unterminated
/// tag runs to the end (the tokenizer drops it anyway). Elsewhere (text, comments, raw text) the
/// pass may cut a long stretch that only looks like a tag; it only ever removes bytes there.
pub fn limit_tags(html: &str) -> String {
    let b = html.as_bytes();
    let mut out = String::with_capacity(html.len());
    let mut i = 0;
    let mut copied = 0;
    while i < b.len() {
        let starts = b[i] == b'<'
            && (b.get(i + 1).is_some_and(u8::is_ascii_alphabetic)
                || (b.get(i + 1) == Some(&b'/') && b.get(i + 2).is_some_and(u8::is_ascii_alphabetic)));
        if !starts {
            i += 1;
            continue;
        }
        // Scan the tag: `quote` is the open value's quote; `after_eq` an `=` was just read.
        let start = i;
        let mut j = i + 1;
        let mut quote: Option<u8> = None;
        let mut after_eq = false;
        // Where the tag was cut, with the quote open there.
        let mut cut: Option<(usize, Option<u8>)> = None;
        let end = loop {
            if j >= b.len() {
                break None;
            }
            if cut.is_none() && j - start >= MAX_TAG_BYTES {
                let mut at = j;
                while !html.is_char_boundary(at) {
                    at -= 1;
                }
                cut = Some((at, quote));
            }
            let c = b[j];
            match quote {
                Some(q) if c == q => quote = None,
                Some(_) => {}
                None if c == b'>' => break Some(j),
                None if after_eq && (c == b'"' || c == b'\'') => {
                    quote = Some(c);
                    after_eq = false;
                }
                None if c == b'=' => after_eq = true,
                None if c.is_ascii_whitespace() => {}
                None => after_eq = false,
            }
            j += 1;
        };
        match (cut, end) {
            (Some((at, open)), end) => {
                out.push_str(&html[copied..at]);
                if let Some(q) = open {
                    out.push(q as char);
                }
                out.push('>');
                // Past an unterminated tag there is nothing more.
                copied = end.map_or(b.len(), |e| e + 1);
                i = copied;
            }
            (None, Some(e)) => i = e + 1,
            (None, None) => i = b.len(),
        }
    }
    out.push_str(&html[copied..]);
    out
}

/// `text` escaped for HTML text content.
fn escape_into(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
}

#[derive(Default)]
struct Outline {
    out: String,
    /// The kept elements open, outermost first, by source name and the name written; at most
    /// [`MAX_DEPTH`].
    stack: Vec<(LocalName, &'static str)>,
    /// The links open, innermost last, with their shown `href` (`None`: not shown).
    links: Vec<Option<String>>,
    /// Inside a dropped raw-text element: its text is dropped.
    in_raw: bool,
    nesting_cut: bool,
    /// Elements written so far (opens, `br`, inserts); none past [`MAX_ELEMENTS`].
    elements: usize,
    /// Line breaks and rules written since the last text; more than two in a row are dropped.
    breaks: usize,
    /// How many kept elements open are `pre` (their text keeps its line breaks).
    pre: usize,
    /// How many kept elements open prefix their lines ([`prefixes`]); at most
    /// [`MAX_PREFIX_DEPTH`].
    prefixers: usize,
    /// Line breaks in a row in `pre` text.
    pre_breaks: usize,
}

impl Outline {
    /// Whether another element may be written; past [`MAX_ELEMENTS`] a space stands in for it.
    fn room(&mut self) -> bool {
        if self.elements < MAX_ELEMENTS {
            self.elements += 1;
            return true;
        }
        self.out.push(' ');
        false
    }

    /// Closes the innermost kept element.
    fn close_top(&mut self) {
        if let Some((_, n)) = self.stack.pop() {
            self.pre -= usize::from(n == "pre");
            self.prefixers -= usize::from(prefixes(n));
            self.out.push_str("</");
            self.out.push_str(n);
            self.out.push('>');
        }
    }

    /// Writes `markup`, a line break or rule, unless two already follow the last text.
    fn mark(&mut self, markup: &str) {
        if self.breaks < 2 && self.room() {
            self.breaks += 1;
            self.out.push_str(markup);
        }
    }
}

struct OutlineSink(RefCell<Outline>);

impl TokenSink for OutlineSink {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        let mut o = self.0.borrow_mut();
        match token {
            Token::CharacterTokens(t) => {
                if o.in_raw {
                } else if o.pre > 0 {
                    // Each line break in `pre` is a line of output: it counts as an element, and
                    // more than two in a row are dropped.
                    for c in t.chars() {
                        if c == '\n' {
                            if o.pre_breaks < 2 && o.room() {
                                o.pre_breaks += 1;
                                o.out.push('\n');
                            }
                            continue;
                        }
                        if !c.is_whitespace() {
                            o.breaks = 0;
                            o.pre_breaks = 0;
                        }
                        let mut buf = [0u8; 4];
                        escape_into(&mut o.out, c.encode_utf8(&mut buf));
                    }
                } else {
                    if !t.trim().is_empty() {
                        o.breaks = 0;
                    }
                    escape_into(&mut o.out, &t);
                }
            }
            Token::TagToken(tag) => {
                let role = role(&tag.name);
                if tag.kind == TagKind::EndTag {
                    o.in_raw = false;
                    match role {
                        Role::Keep(_) => {
                            if let Some(at) = o.stack.iter().rposition(|(n, _)| *n == tag.name) {
                                while o.stack.len() > at {
                                    o.close_top();
                                }
                            }
                        }
                        // As html5ever reads `</br>`.
                        Role::Void(markup) => o.mark(markup),
                        Role::Link => {
                            if let Some(Some(href)) = o.links.pop() {
                                o.out.push_str(" [");
                                escape_into(&mut o.out, &href);
                                o.out.push(']');
                            }
                        }
                        _ => {}
                    }
                    return TokenSinkResult::Continue;
                }
                match role {
                    Role::Keep(name) => {
                        let prefixer = prefixes(name);
                        if o.stack.len() >= MAX_DEPTH
                            || (prefixer && o.prefixers >= MAX_PREFIX_DEPTH)
                        {
                            o.nesting_cut = true;
                        } else if o.room() {
                            o.stack.push((tag.name.clone(), name));
                            o.pre += usize::from(name == "pre");
                            o.prefixers += usize::from(prefixer);
                            o.out.push('<');
                            o.out.push_str(name);
                            o.out.push('>');
                        }
                    }
                    Role::Void(markup) => o.mark(markup),
                    Role::Insert(" ") => o.out.push(' '),
                    Role::Insert(markup) => o.mark(markup),
                    Role::Link => {
                        let href = tag
                            .attrs
                            .iter()
                            .find(|a| &*a.name.local == "href")
                            .map(|a| a.value.trim().to_string())
                            .filter(|h| !h.is_empty() && !h.starts_with('#'));
                        // A link inside a link: the inner one is shown alone, as html5ever closes
                        // the outer one.
                        if o.links.len() < MAX_DEPTH {
                            o.links.push(href);
                        }
                    }
                    // `<script/>` too: HTML ignores the slash, so the content still follows.
                    Role::DropRaw(kind) => {
                        o.in_raw = true;
                        return TokenSinkResult::RawData(kind);
                    }
                    Role::Unwrap => {}
                }
            }
            Token::DoctypeToken(_)
            | Token::CommentToken(_)
            | Token::NullCharacterToken
            | Token::EOFToken
            | Token::ParseError(_) => {}
        }
        TokenSinkResult::Continue
    }
}

/// `html` rewritten as a small, well-nested document (see the module docs), and whether tags
/// nested deeper than [`MAX_DEPTH`] were dropped.
pub fn outline(html: &str) -> (String, bool) {
    let (out, nesting_cut, _) = outline_until(html, Instant::now() + Duration::from_secs(3600));
    (out, nesting_cut)
}

/// [`outline`], tokenizing [`TOKENIZE_CHUNK`] bytes at a time until `deadline`; past it, the
/// rest of the page is dropped (the third value says so).
pub fn outline_until(html: &str, deadline: Instant) -> (String, bool, bool) {
    let sink = OutlineSink(RefCell::new(Outline {
        out: String::with_capacity(html.len().min(MAX_HTML_BYTES) + 64),
        ..Outline::default()
    }));
    let tok = Tokenizer::new(sink, TokenizerOpts::default());
    let input = BufferQueue::default();
    let mut rest = html;
    let mut time_cut = false;
    while !rest.is_empty() {
        if Instant::now() >= deadline {
            time_cut = true;
            break;
        }
        let mut at = rest.len().min(TOKENIZE_CHUNK);
        while !rest.is_char_boundary(at) {
            at += 1;
        }
        input.push_back(StrTendril::from_slice(&rest[..at]));
        rest = &rest[at..];
        // The sink never returns `Script`, so each feed reads the whole chunk.
        let _ = tok.feed(&input);
    }
    tok.end();
    let mut o = tok.sink.0.into_inner();
    while !o.stack.is_empty() {
        o.close_top();
    }
    (o.out, o.nesting_cut, time_cut)
}

/// `text` with trailing spaces trimmed from each line, runs of blank lines reduced to one, and
/// leading and trailing blank lines dropped.
fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        out.push_str(line);
    }
    out
}

/// `s` cut to at most `max` bytes at a character boundary, and whether it was cut.
fn cut_to(mut s: String, max: usize) -> (String, bool) {
    if s.len() <= max {
        return (s, false);
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s.truncate(end);
    (s, true)
}

/// The `html_text` host function.
pub fn host_fns() -> HostTable {
    let f: HostFn = Arc::new(|m: Message| {
        async move {
            let args: Value = serde_json::from_str(&m.json)
                .map_err(|e| format!("BadHandle: bad html_text arguments: {e}"))?;
            let idx = args["html"]["$buf"]
                .as_u64()
                .ok_or("BadHandle: html_text takes {html: bytes, maxBytes}")?;
            let max = args["maxBytes"]
                .as_u64()
                .map_or(MAX_TEXT_BYTES, |n| (n as usize).min(MAX_TEXT_BYTES));
            let mut bufs = m.bufs;
            if idx as usize >= bufs.len() {
                return Err("BadHandle: html_text: no such buffer".to_string());
            }
            let html = std::mem::take(&mut bufs[idx as usize]);
            let c = tokio::task::spawn_blocking(move || html_to_text(&html))
                .await
                .map_err(|e| format!("BadHandle: html_text panicked: {e}"))?;
            let (text, cut) = cut_to(c.text, max);
            let reply = json!({
                "text": text,
                "cut": cut,
                "nestingCut": c.nesting_cut,
                "timeCut": c.time_cut,
            });
            Ok(Message::json(reply.to_string()))
        }
        .boxed()
    });
    HostTable::from([("html_text".to_string(), f)])
}

/// The plan's html-to-text look in html2text terms: links as `text [url]`, images dropped, no
/// emphasis marks, `#` heading prefixes, `* `/`1. ` list items, `> ` quotes.
#[derive(Clone, Debug, Default)]
struct WebDecorator {
    /// The URLs of the links being rendered, innermost last (`None`: not shown).
    links: Vec<Option<String>>,
}

impl TextDecorator for WebDecorator {
    type Annotation = ();

    fn decorate_link_start(&mut self, url: &str) -> (String, ()) {
        let shown = !url.is_empty() && !url.starts_with('#');
        self.links.push(shown.then(|| url.to_string()));
        (String::new(), ())
    }

    fn decorate_link_end(&mut self) -> String {
        match self.links.pop().flatten() {
            Some(url) => format!(" [{url}]"),
            None => String::new(),
        }
    }

    fn decorate_em_start(&self) -> (String, ()) {
        (String::new(), ())
    }

    fn decorate_em_end(&self) -> String {
        String::new()
    }

    fn decorate_strong_start(&self) -> (String, ()) {
        (String::new(), ())
    }

    fn decorate_strong_end(&self) -> String {
        String::new()
    }

    fn decorate_strikeout_start(&self) -> (String, ()) {
        (String::new(), ())
    }

    fn decorate_strikeout_end(&self) -> String {
        String::new()
    }

    fn decorate_code_start(&self) -> (String, ()) {
        (String::new(), ())
    }

    fn decorate_code_end(&self) -> String {
        String::new()
    }

    fn decorate_preformat_first(&self) {}

    fn decorate_preformat_cont(&self) {}

    fn decorate_image(&mut self, _src: &str, _title: &str) -> (String, ()) {
        (String::new(), ())
    }

    fn header_prefix(&self, level: usize) -> String {
        "#".repeat(level) + " "
    }

    fn quote_prefix(&self) -> String {
        "> ".to_string()
    }

    fn unordered_item_prefix(&self) -> String {
        "* ".to_string()
    }

    fn ordered_item_prefix(&self, i: i64) -> String {
        format!("{i}. ")
    }

    fn make_subblock_decorator(&self) -> Self {
        Self::default()
    }

    fn finalise(&mut self, _urls: Vec<String>) -> Vec<TaggedLine<()>> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_plainly() {
        let Converted {
            text: t,
            nesting_cut: cut,
            ..
        } = html_to_text(
            b"<html><head><title>T</title><style>p{color:red}</style><script>x()</script></head>\
              <body><h1>Hi &amp; bye</h1><p>One</p><p>Two<br>Three</p><p>A &amp; B &#x27;C&#x27;</p>\
              <img src=x.png alt=pic><a href=\"https://e.x/\">link</a> <a href=\"#top\">top</a></body></html>",
        );
        assert_eq!(
            t,
            "# Hi & bye\n\nOne\n\nTwo\nThree\n\nA & B 'C'\n\nlink [https://e.x/] top"
        );
        assert!(!cut);
        let long = "word ".repeat(100);
        let t = html_to_text(format!("<p>{long}</p>").as_bytes()).text;
        assert_eq!(t, long.trim_end());
    }

    #[test]
    fn outline_bounds_and_escapes() {
        let (o, cut) = outline("<div><b>1 &lt; 2 &amp; 3</b><img src=x><script>a<b</script></div></q>");
        assert_eq!(o, "<div>1 &lt; 2 &amp; 3</div>");
        assert!(!cut);
        let (o, cut) = outline(&"<div>".repeat(MAX_DEPTH + 5));
        assert!(cut);
        assert_eq!(o.matches("<div>").count(), MAX_DEPTH);
        assert_eq!(o.matches("</div>").count(), MAX_DEPTH);
        let (o, _) = outline("<table><tr><td>a<td>b</table><hr><a href=\"/x\">y</a>");
        assert_eq!(o, "<div><div> a b</div></div><p>---</p>y [/x]");
    }

    #[test]
    fn tags_limited() {
        let long = "x".repeat(MAX_TAG_BYTES);
        // Within the limit: unchanged.
        let html = format!("<a href=\"{}\">t</a> 1 < 2", &long[..100]);
        assert_eq!(limit_tags(&html), html);
        // Cut inside a quoted value: the quote and the tag are closed, later attributes dropped.
        let out = limit_tags(&format!("<a href=\"{long}\" b=c>t</a>"));
        assert_eq!(out.len(), MAX_TAG_BYTES + 2 + "t</a>".len());
        assert!(out.ends_with("x\">t</a>"), "{}", &out[out.len() - 20..]);
        // Unquoted, and `>` inside a quoted value does not end the tag.
        let out = limit_tags(&format!("<div a='>' {long}>t"));
        assert!(out.ends_with("x>t") && out.starts_with("<div a='>' x"));
        // An unterminated long tag: nothing after the cut.
        let out = limit_tags(&format!("x<div {long}"));
        assert_eq!(out.len(), MAX_TAG_BYTES + 2);
        // Cut at a character boundary.
        let out = limit_tags(&format!("<p {}>é", "é".repeat(MAX_TAG_BYTES)));
        assert!(out.ends_with(">é"));
    }

    #[test]
    fn self_closing_raw_text_dropped() {
        let t = html_to_text(b"<script/>secret()</script><style/>p{}</style><p>shown").text;
        assert_eq!(t, "shown");
    }

    /// The worst shapes found (Task 8 reviews): many attributes in one tag (html5ever checks each
    /// against the earlier ones), deep prefixing containers around `pre` line breaks (each line
    /// repeats every prefix), deep lists, misnesting, `<` floods. Each page converts within a few
    /// seconds even in a debug build, and its text stays within a few MB.
    #[test]
    fn hostile_pages_bounded() {
        let k = 512 * 1024;
        let fill = |s: &str| s.repeat(k / s.len());
        let attrs_after = |prefix: &str, close: bool| {
            let mut x = String::from(prefix);
            let mut i = 0u32;
            while x.len() < k - 10 {
                for d in [1, 26, 676, 17576] {
                    x.push((b'a' + (i / d % 26) as u8) as char);
                }
                x.push(' ');
                i += 1;
            }
            if close {
                x.push_str(">x");
            }
            x
        };
        let attrs = |close: bool| attrs_after("<div ", close);
        // Second review: tags `limit_tags` misreads (an `=` that starts an unquoted value, a tag
        // inside a comment, a tag inside raw text) so the attribute flood reaches the tokenizer;
        // the tokenizing deadline stops them.
        let escapes = [
            attrs_after(r#"<a b= ="x><div c=">" "#, true),
            attrs_after(r#"<!-- <a b=" --><div c=">" "#, true),
            attrs_after(r#"<script><a b="</script><div c=">" "#, true),
        ];
        for (i, page) in escapes.iter().enumerate() {
            let started = std::time::Instant::now();
            let c = html_to_text(page.as_bytes());
            let took = started.elapsed();
            assert!(took < TOKENIZE_TIME + Duration::from_secs(3), "escape {i} took {took:?}");
            assert!(c.time_cut, "escape {i}");
        }
        let pages = [
            attrs(true),
            attrs(false),
            "<blockquote>".repeat(127) + &fill("<pre>a\nb</pre>"),
            "<blockquote>".repeat(127) + "<pre>" + &fill("\n"),
            "<blockquote>".repeat(127) + "<pre>" + &fill("a\n"),
            "<ol><li>".repeat(63) + "<pre>" + &fill("a\n"),
            "<blockquote><ol><li>".repeat(43) + &fill("x<br>y "),
            "<ul><li>".repeat(64) + &fill("w<br>"),
            "<div>".repeat(100_000) + "x",
            fill("<b><i>x</b></i>"),
            fill("<"),
        ];
        for (i, page) in pages.iter().enumerate() {
            let started = std::time::Instant::now();
            let c = html_to_text(page.as_bytes());
            let took = started.elapsed();
            assert!(took < std::time::Duration::from_secs(5), "page {i} took {took:?}");
            assert!(c.text.len() < 4 << 20, "page {i}: {} bytes of text", c.text.len());
        }
    }

    #[test]
    fn cut_at_char_boundary() {
        assert_eq!(cut_to("aé".into(), 2), ("a".into(), true));
        assert_eq!(cut_to("ab".into(), 2), ("ab".into(), false));
    }
}
