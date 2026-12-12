//! The two pages the listener answers the browser with (Copy): static HTML, no script (C12).

/// `PiDroid is signed in to <provider>. You can close this tab.`, with the link back to the app
/// (`pidroid://sign-in-done`, C18). `provider` is HTML-escaped.
pub fn success_page(provider: &str) -> String {
    page(&format!(
        "<p>PiDroid is signed in to {}. You can close this tab.</p>\n\
         <p><a href=\"pidroid://sign-in-done\">Return to PiDroid</a></p>",
        escape(provider)
    ))
}

/// `Sign-in did not finish. Return to PiDroid to try again.`
pub fn error_page() -> String {
    page("<p>Sign-in did not finish. Return to PiDroid to try again.</p>")
}

fn page(body: &str) -> String {
    format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>PiDroid</title></head>\n<body>\n{body}\n</body></html>\n"
    )
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}
