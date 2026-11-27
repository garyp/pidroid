//! HTML to plain text for the `web_fetch` built-in (plan 1d Task 8b): the html2text crate (which
//! parses with html5ever's tree builder) with PiDroid's look, and nothing else.
//!
//! **Where it runs.** Never inside the security boundary: html5ever and html2text have no
//! depth, size or time limits (html2text 0.17.4 `lib.rs`: `parse_html`, `dom_to_render_tree`,
//! `render_to_string` take the whole document), and hostile markup makes them quadratic in time
//! (attributes of one tag, open-element depth) or memory (deep prefixed blocks). So pidroid-core
//! runs this code in a process it can kill: a child process on desktop (pidroid-core's
//! `pidroid-html-text` binary, [`child_main`]) and Android's isolated `HtmlTextService`, which
//! loads this crate's own `libpidroid_html_text.so` (never `libpidroid_core.so`). This crate must
//! never depend on pidroid-core.
//!
//! **Look** (the plan's html-to-text options as far as html2text goes): no wrapping (a wide
//! render width with `allow_width_overflow`, so deep lists never fail `TooNarrow`), links as
//! `text [url]`, images skipped, scripts and styles dropped, `#` heading prefixes, `* ` and `1. `
//! list items, `> ` quotes, runs of blank lines reduced to one. Omitted end tags (`<li>`, `<p>`,
//! `<tr>`) are closed as HTML says, by html5ever's tree builder.
//!
//! **Wire format** ([`encode`], [`decode`]): the text, at most `max_out` bytes, then the byte
//! [`CUT_MARK`] when it was cut. `0xFF` never occurs in UTF-8, so the reader only needs to read
//! `max_out + 1` bytes.

use std::io::{Read, Write};

use html2text::render::{TaggedLine, TextDecorator};

/// The render width: wide enough that text is practically never wrapped.
const WIDTH: usize = 10_000;
/// The byte after a text that was cut at `max_out` (never valid in UTF-8).
pub const CUT_MARK: u8 = 0xFF;
/// The most HTML [`child_main`] reads: more than `web_fetch`'s 4 MiB body cap, so the parent's
/// input is never cut here.
pub const MAX_INPUT_BYTES: u64 = 8 << 20;

/// Converted text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    /// At most the `max_out` given, cut at a character boundary.
    pub text: String,
    /// The text was longer than `max_out`.
    pub cut: bool,
}

/// `html` (UTF-8; invalid bytes become U+FFFD) as plain text, cut to at most `max_out` bytes.
/// The caller decodes other charsets first (or says it did not). Unbounded in time and memory
/// on hostile pages: run it only where it can be killed (see the crate docs).
pub fn convert(html: &[u8], max_out: usize) -> Result<Text, html2text::Error> {
    let config = html2text::config::with_decorator(WebDecorator::default())
        .allow_width_overflow()
        .no_table_borders()
        .no_link_wrapping()
        .link_footnotes(false);
    let text = collapse(&config.string_from_read(html, WIDTH)?);
    Ok(cut_to(text, max_out))
}

/// `s` cut to at most `max` bytes at a character boundary.
fn cut_to(mut s: String, max: usize) -> Text {
    if s.len() <= max {
        return Text {
            text: s,
            cut: false,
        };
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s.truncate(end);
    Text { text: s, cut: true }
}

/// `text` on the wire: its bytes, then [`CUT_MARK`] if it was cut.
pub fn encode(text: &Text) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.text.len() + 1);
    out.extend_from_slice(text.text.as_bytes());
    if text.cut {
        out.push(CUT_MARK);
    }
    out
}

/// Reads [`encode`]'s output for a conversion with `max_out`. Fails on text longer than
/// `max_out` or that is not UTF-8 (the converter never writes either).
pub fn decode(mut bytes: Vec<u8>, max_out: usize) -> Result<Text, String> {
    let cut = bytes.last() == Some(&CUT_MARK);
    if cut {
        bytes.pop();
    }
    if bytes.len() > max_out {
        return Err(format!(
            "converter wrote {} bytes, over {max_out}",
            bytes.len()
        ));
    }
    let text = String::from_utf8(bytes).map_err(|e| format!("converter wrote bad UTF-8: {e}"))?;
    Ok(Text { text, cut })
}

/// The child process's `main`: `pidroid-html-text <max_out>` reads HTML from stdin (at most
/// [`MAX_INPUT_BYTES`]) and writes [`encode`]'s output to stdout. Exits 0 on success, 2 on a bad
/// argument, 3 when html2text fails (the message on stderr). The parent kills it at its deadline
/// and caps its memory; nothing here limits either.
pub fn child_main() -> std::process::ExitCode {
    use std::process::ExitCode;
    let max_out = match std::env::args().nth(1).map(|a| a.parse::<usize>()) {
        Some(Ok(n)) => n,
        _ => {
            eprintln!("usage: pidroid-html-text <max_out>");
            return ExitCode::from(2);
        }
    };
    let mut html = Vec::new();
    if let Err(e) = std::io::stdin()
        .take(MAX_INPUT_BYTES)
        .read_to_end(&mut html)
    {
        eprintln!("reading HTML: {e}");
        return ExitCode::from(3);
    }
    let text = match convert(&html, max_out) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(3);
        }
    };
    let mut out = std::io::stdout().lock();
    if let Err(e) = out.write_all(&encode(&text)).and_then(|_| out.flush()) {
        eprintln!("writing text: {e}");
        return ExitCode::from(3);
    }
    ExitCode::SUCCESS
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
        let url = url.trim();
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

#[cfg(target_os = "android")]
mod android;

#[cfg(test)]
mod tests {
    use super::*;

    fn text(html: &str) -> String {
        convert(html.as_bytes(), usize::MAX).unwrap().text
    }

    #[test]
    fn converts_plainly() {
        let t = text(
            "<html><head><title>T</title><style>p{color:red}</style><script>x()</script></head>\
             <body><h1>Hi &amp; bye</h1><p>One</p><p>Two<br>Three</p><p>A &amp; B &#x27;C&#x27;</p>\
             <img src=x.png alt=pic><a href=\"https://e.x/\">link</a> <a href=\"#top\">top</a></body></html>",
        );
        assert_eq!(
            t,
            "# Hi & bye\n\nOne\n\nTwo\nThree\n\nA & B 'C'\n\nlink [https://e.x/] top"
        );
        let long = "word ".repeat(100);
        assert_eq!(text(&format!("<p>{long}</p>")), long.trim_end());
    }

    /// Omitted end tags are closed as HTML says: 30 unclosed `<li>`s are 30 items, one per line;
    /// 140 unclosed `<p>`s are 140 paragraphs; 140 unclosed `<tr>`s are 140 rows.
    #[test]
    fn omitted_end_tags() {
        let li: String = (0..30).map(|i| format!("<li>item{i}\n")).collect();
        let t = text(&format!("<ul>{li}</ul>"));
        let want: Vec<String> = (0..30).map(|i| format!("* item{i}")).collect();
        assert_eq!(t, want.join("\n"));

        let p: String = (0..140).map(|i| format!("<p>para{i}\n")).collect();
        let want: Vec<String> = (0..140).map(|i| format!("para{i}")).collect();
        assert_eq!(text(&p), want.join("\n\n"));

        let tr: String = (0..140).map(|i| format!("<tr><td>r{i}<td>x\n")).collect();
        let t = text(&format!("<table>{tr}</table>"));
        let lines: Vec<&str> = t.lines().filter(|l| !l.trim().is_empty()).collect();
        assert_eq!(lines.len(), 140, "{t}");
        for (i, l) in lines.iter().enumerate() {
            let cells: Vec<&str> = l.split_whitespace().collect();
            assert_eq!(cells, [format!("r{i}").as_str(), "x"], "{l:?}");
        }
    }

    #[test]
    fn scripts_and_styles_dropped() {
        let t = text(
            "<script>var a = '<p>no</p>';</script><style>.x{}</style><noscript>ns</noscript>\
             <script/>secret()</script><p>shown",
        );
        assert!(
            !t.contains("no<") && !t.contains("secret") && !t.contains(".x"),
            "{t:?}"
        );
        assert!(t.ends_with("shown"), "{t:?}");
    }

    #[test]
    fn links() {
        assert_eq!(
            text("<a href=\" /x \">y</a> <a href=\"\">e</a> <a>n</a> <a href=#f>f</a>"),
            "y [/x] e n f"
        );
        assert_eq!(
            text("<p>see <a href=\"https://a.example/p?q=1&amp;r=2\">the <b>page</b></a>."),
            "see the page [https://a.example/p?q=1&r=2]."
        );
    }

    /// The caller decodes charsets: bytes are read as UTF-8, invalid ones replaced.
    #[test]
    fn bytes_read_as_utf8() {
        assert_eq!(
            convert(b"<p>caf\xc3\xa9 \xe9t\xe9", 100).unwrap().text,
            "café \u{fffd}t\u{fffd}"
        );
    }

    #[test]
    fn output_cut_at_char_boundary() {
        let t = convert("<p>aé".as_bytes(), 2).unwrap();
        assert_eq!(
            t,
            Text {
                text: "a".into(),
                cut: true
            }
        );
        let t = convert(b"<p>ab", 2).unwrap();
        assert_eq!(
            t,
            Text {
                text: "ab".into(),
                cut: false
            }
        );
    }

    #[test]
    fn wire_roundtrip() {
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
                cut: true,
            },
        ] {
            assert_eq!(decode(encode(&t), 3).unwrap(), t);
        }
        assert!(decode(b"abcd".to_vec(), 3).is_err());
        assert!(decode(vec![b'a', 0xC3], 3).is_err());
    }
}
