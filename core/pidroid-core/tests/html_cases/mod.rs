//! HTML pages shared by tests/html_text.rs and tests/web_fetch.rs: the spike's hostile shapes
//! (plan 1d Task 8b) and an ordinary article.
#![allow(dead_code)]

/// `unit` repeated to at most `n` bytes.
pub fn fill(unit: &str, n: usize) -> String {
    unit.repeat(n / unit.len())
}

/// An attribute flood behind a tag a pre-scan would misread (`esc1`, Task 8 review 3): about
/// `n` bytes of distinct attributes in one tag; html5ever checks each against the earlier ones.
pub fn attr_flood(n: usize) -> String {
    let mut x = String::from(r#"<a b= ="x><div c=">" "#);
    let mut i = 0u32;
    while x.len() < n - 10 {
        for d in [1, 26, 676, 17576] {
            x.push((b'a' + (i / d % 26) as u8) as char);
        }
        x.push(' ');
        i += 1;
    }
    x + ">x"
}

/// The hostile shapes of the spike, at `n` bytes: the attribute flood, 100k-deep `<div>`s (the
/// tree builder's scope checks are quadratic in the depth), 127 quotes around `pre` line breaks
/// (each line repeats every prefix) and a `<p>x` flood (html2text's memory per node).
pub fn hostile(n: usize) -> Vec<(&'static str, String)> {
    vec![
        ("esc1", attr_flood(n)),
        ("divs", fill("<div>x", n)),
        (
            "deeppre3",
            "<blockquote>".repeat(127) + "<pre>" + &fill("\n", n - 127 * 12 - 5),
        ),
        ("pflood", fill("<p>x", n)),
    ]
}

/// An ordinary article, repeated to about `n` bytes.
pub fn article(n: usize) -> String {
    const ARTICLE: &str = r##"<article><h1>The Danube &amp; the Rhine</h1>
<p class=byline>By <span class=author>A. Writer</span> &middot; <time>1 Nov 2026</time>
<p>The <b>Danube</b> flows through ten countries. It rises in the <a href="https://en.example/Black_Forest">Black Forest</a>.
<h2>Key facts</h2><ul><li>Length: 2,850 km<li>Countries: ten<li>Cities: <a href="/vienna">Vienna</a>, <a href=/budapest>Budapest</a></ul>
<table><tr><th>River<th>Length<tr><td>Danube<td>2,850<tr><td>Rhine<td>1,230</table>
<blockquote><p>A river is the report card for its watershed.</blockquote>
<script>for(var i=0;i<10;i++){console.log("<p>not text</p>")}</script></article>
"##;
    fill(ARTICLE, n)
}
