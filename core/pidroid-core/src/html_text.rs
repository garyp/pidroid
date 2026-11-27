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
//!   per node).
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
//! | `html_text` | `{html: {$buf}, maxBytes}` | `{text, cut, nestingCut}` |
//!
//! `cut` is true when the text was longer than `maxBytes` (cut at a character boundary);
//! `nestingCut` when tags deeper than [`MAX_DEPTH`] were dropped.

use std::cell::RefCell;
use std::sync::Arc;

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
/// The render width: wide enough that text is practically never wrapped.
const WIDTH: usize = 10_000;

/// `html` (UTF-8, lossy; at most [`MAX_HTML_BYTES`] used) as plain text, and whether tags nested
/// deeper than [`MAX_DEPTH`] were dropped.
pub fn html_to_text(html: &[u8]) -> (String, bool) {
    let html = String::from_utf8_lossy(&html[..html.len().min(MAX_HTML_BYTES)]);
    let (html, nesting_cut) = outline(&html);
    let config = html2text::config::with_decorator(WebDecorator::default())
        .allow_width_overflow()
        .no_table_borders()
        .no_link_wrapping()
        .link_footnotes(false);
    let text = match config.string_from_read(html.as_bytes(), WIDTH) {
        Ok(t) => collapse(&t),
        Err(e) => format!("[HTML could not be converted: {e}]"),
    };
    (text, nesting_cut)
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
                if !o.in_raw {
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
                                    if let Some((_, n)) = o.stack.pop() {
                                        o.out.push_str("</");
                                        o.out.push_str(n);
                                        o.out.push('>');
                                    }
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
                        if o.stack.len() >= MAX_DEPTH {
                            o.nesting_cut = true;
                        } else if o.room() {
                            o.stack.push((tag.name.clone(), name));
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
                    Role::DropRaw(kind) => {
                        if !tag.self_closing {
                            o.in_raw = true;
                            return TokenSinkResult::RawData(kind);
                        }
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
    let sink = OutlineSink(RefCell::new(Outline {
        out: String::with_capacity(html.len().min(MAX_HTML_BYTES) + 64),
        ..Outline::default()
    }));
    let tok = Tokenizer::new(sink, TokenizerOpts::default());
    let input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(html));
    // The sink never returns `Script`, so one feed reads everything.
    let _ = tok.feed(&input);
    tok.end();
    let mut o = tok.sink.0.into_inner();
    while let Some((_, n)) = o.stack.pop() {
        o.out.push_str("</");
        o.out.push_str(n);
        o.out.push('>');
    }
    (o.out, o.nesting_cut)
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
            let (text, nesting_cut) = tokio::task::spawn_blocking(move || html_to_text(&html))
                .await
                .map_err(|e| format!("BadHandle: html_text panicked: {e}"))?;
            let (text, cut) = cut_to(text, max);
            let reply = json!({ "text": text, "cut": cut, "nestingCut": nesting_cut });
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
        let (t, cut) = html_to_text(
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
        let (t, _) = html_to_text(format!("<p>{long}</p>").as_bytes());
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
    fn cut_at_char_boundary() {
        assert_eq!(cut_to("aé".into(), 2), ("a".into(), true));
        assert_eq!(cut_to("ab".into(), 2), ("ab".into(), false));
    }
}
