//! Requests (Phase 6 design "Requests", "Card copy", P2, P3): the schema's wire type, the
//! per-root closed argument sets, the canonical argument text, default modes by family root, the
//! card's line and fields, and a grant's sentence and status.
use std::path::{Path, PathBuf};

use pidroid_core::broker::capability::{default_mode, Defaults, Mode};
use pidroid_core::broker::card::{
    card_description, card_details, card_what, grant_sentence, grant_status,
};
use pidroid_core::broker::path::{self, Match, ResourcePath, Verb};
use pidroid_core::broker::{wire, Grant, GrantScope, Request};
use serde_json::{json, value::RawValue, Value};

fn defaults() -> Defaults {
    Defaults {
        model_providers: std::sync::RwLock::new(std::sync::Arc::new(vec!["anthropic".into()])),
        read_only_mcp_tools: std::sync::RwLock::new(vec![(
            "github".into(),
            "search_issues".into(),
        )]),
        ..Defaults::default()
    }
}

fn p(s: &str) -> ResourcePath {
    path::parse(s).unwrap_or_else(|e| panic!("{s}: {e:?}"))
}

fn req(verb: Verb, path: &str, args: Option<Value>) -> Result<Request, String> {
    Request::new(verb, p(path), args).map_err(|e| e.to_string())
}

/// A request from its wire JSON.
fn convert(json: &str) -> Result<Request, String> {
    let w: wire::Request = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Request::try_from(w).map_err(|e| e.to_string())
}

fn examples(dir: &str) -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../schema/tests/examples")
        .join(dir);
    let mut out: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    out.sort();
    assert!(!out.is_empty(), "no examples in {}", dir.display());
    out
}

/// The schema examples: every valid one converts and reads as a sentence; every invalid one is
/// refused, by the wire type or by `Request::new`.
#[test]
fn examples_roundtrip() {
    for f in examples("valid") {
        let r = convert(&std::fs::read_to_string(&f).unwrap())
            .unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        let line = card_description(&r, None);
        assert!(
            !line.is_empty() && !line.contains('{'),
            "{}: {line:?}",
            f.display()
        );
    }
    for f in examples("invalid") {
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(convert(&text).is_err(), "{} was accepted", f.display());
    }
}

/// Each root's arguments are a closed set: an unknown key is refused; a `net` page's `url` must
/// be on its path and its method must fit the verb; an origin path takes no arguments.
#[test]
fn request_closed_keys() {
    // fs, model, ui: no arguments.
    assert!(req(Verb::Read, "/fs/files/a.md", Some(json!({"x": 1}))).is_err());
    assert!(req(Verb::Call, "/model/anthropic", Some(json!({"x": 1}))).is_err());
    assert!(req(Verb::Write, "/ui/surfaces", Some(json!({"x": 1}))).is_err());
    assert!(req(Verb::Read, "/fs/files/a.md", Some(json!({}))).is_ok());
    // net: {method, url}, nothing else.
    let page = "/net/https/example.a/v1";
    assert!(req(
        Verb::Read,
        page,
        Some(json!({"method": "GET", "url": "https://a.example/v1", "x": 1}))
    )
    .is_err());
    // The url's path differs from the request's.
    assert!(req(
        Verb::Read,
        page,
        Some(json!({"method": "GET", "url": "https://a.example/v2"}))
    )
    .is_err());
    assert!(req(
        Verb::Read,
        page,
        Some(json!({"method": "GET", "url": "https://b.example/v1"}))
    )
    .is_err());
    // POST is call, not read.
    assert!(req(
        Verb::Read,
        page,
        Some(json!({"method": "POST", "url": "https://a.example/v1"}))
    )
    .is_err());
    let ok = req(
        Verb::Call,
        page,
        Some(json!({"method": "post", "url": "https://a.example/v1?q=1"})),
    )
    .unwrap();
    assert_eq!(ok.method(), Some("POST"));
    assert_eq!(ok.url(), Some("https://a.example/v1?q=1"));
    // A page with no arguments is refused; an origin path with arguments too.
    assert!(req(Verb::Read, page, None).is_err());
    assert!(req(Verb::Read, "/net/https/example.a/", None).is_ok());
    assert!(req(
        Verb::Read,
        "/net/https/example.a/",
        Some(json!({"method": "GET", "url": "https://b.example/"}))
    )
    .is_err());
    // device: the source's declared arguments, `op` included.
    assert!(req(
        Verb::Call,
        "/device/share",
        Some(json!({"op": "share", "text": "hi", "x": 1}))
    )
    .is_err());
    assert!(req(Verb::Call, "/device/share", Some(json!({"text": "hi"}))).is_err());
    assert!(req(
        Verb::Read,
        "/device/share",
        Some(json!({"op": "share", "text": "hi"}))
    )
    .is_err());
    // Verbs per root.
    assert!(req(Verb::Call, "/fs/files/a.md", None).is_err());
    assert!(req(Verb::Write, "/net/https/example.a/", None).is_err());
    assert!(req(Verb::Read, "/mcp/s/t", None).is_err());
    assert!(req(Verb::Read, "/model/anthropic", None).is_err());
    assert!(req(Verb::Read, "/ui/surfaces", None).is_err());
    // The wire type: no other field, args an object.
    assert!(convert(r#"{"verb":"read","path":"/fs/files/a.md","extra":true}"#).is_err());
    assert!(convert(r#"{"verb":"call","path":"/mcp/s/t","args":3}"#).is_err());
    assert!(convert(r#"{"verb":"delete","path":"/fs/files/a.md"}"#).is_err());
}

/// P3: every root but `mcp` stores its arguments canonically (keys sorted, compact); `mcp` keeps
/// the source text, compacted, and refuses a repeated key.
#[test]
fn args_text_canonical() {
    let d = convert(
        r#"{"verb":"call","path":"/device/notify","args":{"title":"T","op":"post","text":"x"}}"#,
    )
    .unwrap();
    assert_eq!(d.args_text(), r#"{"op":"post","text":"x","title":"T"}"#);
    let n = req(
        Verb::Read,
        "/net/https/example.a/x",
        Some(json!({"url": "https://a.example/x", "method": "get"})),
    )
    .unwrap();
    assert_eq!(
        n.args_text(),
        r#"{"method":"GET","url":"https://a.example/x"}"#
    );
    assert_eq!(
        req(Verb::Read, "/fs/files/a", None).unwrap().args_text(),
        "{}"
    );

    let raw = |s: &str| RawValue::from_string(s.to_owned()).unwrap();
    let m = Request::mcp("docs", "echo", &raw(r#"{ "b": 1, "a": 2 }"#)).unwrap();
    assert_eq!(m.args_text(), r#"{"b":1,"a":2}"#);
    assert_eq!(m.to_string(), "call /mcp/docs/echo");
    assert!(Request::mcp("docs", "echo", &raw(r#"{"a":1,"a":2}"#)).is_err());
    assert!(Request::mcp("docs", "echo", &raw("[1]")).is_err());
    // Built from a value (the gate's declaration), the arguments serialize as given.
    let w = convert(r#"{"verb":"call","path":"/mcp/docs/echo","args":{"q":"x"}}"#).unwrap();
    assert_eq!(w.args_text(), r#"{"q":"x"}"#);
}

/// Values "Default modes": by family root and verb.
#[test]
fn default_modes_by_family_root() {
    use Mode::*;
    let d = defaults();
    let mode = |verb: Verb, path: &str, args: Option<Value>| {
        default_mode(&req(verb, path, args).unwrap(), &d)
    };
    let fs = [
        ("/fs/workspace/a", Allow, Allow),
        ("/fs/files/a", Allow, Ask),
        ("/fs/inbox/a", Allow, Deny),
        ("/fs/resources/a", Allow, Deny),
        ("/fs/shared/docs/a", Ask, Ask),
        ("/fs/extensions/x/1.0.0/a", Allow, Deny),
    ];
    for (path, read, write) in fs {
        assert_eq!(mode(Verb::Read, path, None), read, "read {path}");
        assert_eq!(mode(Verb::Write, path, None), write, "write {path}");
    }
    // A mount root decides as the mount.
    assert_eq!(mode(Verb::Write, "/fs/inbox", None), Deny);
    assert_eq!(mode(Verb::Read, "/fs/shared", None), Ask);
    // net: ask for read and call.
    assert_eq!(mode(Verb::Read, "/net/https/example.a/", None), Ask);
    assert_eq!(
        mode(
            Verb::Call,
            "/net/https/example.a/x",
            Some(json!({"method": "POST", "url": "https://a.example/x"}))
        ),
        Ask
    );
    // model: allow with a route, else deny.
    assert_eq!(mode(Verb::Call, "/model/anthropic", None), Allow);
    assert_eq!(mode(Verb::Call, "/model/openai", None), Deny);
    // mcp: ask, unless the server annotates the tool read-only (and the user did not opt out).
    assert_eq!(mode(Verb::Call, "/mcp/github/create_issue", None), Ask);
    assert_eq!(mode(Verb::Call, "/mcp/github/search_issues", None), Allow);
    // ui: allow.
    assert_eq!(mode(Verb::Write, "/ui/surfaces", None), Allow);
    // schedules: ask, for write only.
    let args = Some(json!({"label": "Stretch", "when": "in 2h"}));
    assert_eq!(mode(Verb::Write, "/schedules/42", args), Ask);
    assert!(req(Verb::Read, "/schedules/42", None).is_err());
    assert!(req(Verb::Call, "/schedules/42", None).is_err());
    // device: the source's declared default.
    let device =
        |path: &str, args: Value| default_mode(&req(Verb::Call, path, Some(args)).unwrap(), &d);
    assert_eq!(
        device(
            "/device/notify",
            json!({"op": "post", "title": "T", "text": "x"})
        ),
        Allow
    );
    assert_eq!(
        device("/device/share", json!({"op": "share", "text": "x"})),
        Ask
    );
    assert_eq!(
        device(
            "/device/open",
            json!({"op": "open", "url": "https://a.example/"})
        ),
        Ask
    );
}

/// Values "Card copy": the line after "`<tool>` wants to", the tool's range, the bold part's
/// range, and the detail fields.
#[test]
fn card_lines() {
    let what = |r: &Request| card_what("t", r, None);
    let check = |r: Request, line: &str, bold: Option<&str>, details: &[(&str, &str)]| {
        let w = what(&r);
        assert_eq!(w.text, format!("t wants to {line}"));
        assert_eq!(&w.text[w.tool.clone()], "t");
        assert_eq!(
            w.host.map(|h| w.text[h].to_owned()).as_deref(),
            bold,
            "{line}"
        );
        let got = card_details(&r, None);
        let want: Vec<(String, String)> = details
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect();
        assert_eq!(got, want, "{line}");
    };
    check(
        req(Verb::Read, "/fs/files/notes/a.md", None).unwrap(),
        "read /files/notes/a.md",
        Some("/files/notes/a.md"),
        &[],
    );
    check(
        req(Verb::Write, "/fs/workspace/b", None).unwrap(),
        "change or delete files at /workspace/b",
        Some("/workspace/b"),
        &[],
    );
    check(
        req(Verb::Write, "/fs/files/photos/*", None).unwrap(),
        "change or delete files at /files/photos/*",
        Some("/files/photos/*"),
        &[],
    );
    check(
        req(Verb::Write, "/fs/files/photos/", None).unwrap(),
        "delete or move everything in /files/photos",
        Some("/files/photos"),
        &[],
    );
    check(
        Request::net("GET", "https://www.example.com/a?q=1").unwrap(),
        "open a page on www.example.com",
        Some("www.example.com"),
        &[("url", "https://www.example.com/a?q=1")],
    );
    check(
        Request::net("post", "https://api.example.com:8443/v1").unwrap(),
        "send requests that can change things at api.example.com:8443",
        Some("api.example.com:8443"),
        &[
            ("method", "POST"),
            ("url", "https://api.example.com:8443/v1"),
        ],
    );
    check(
        convert(r#"{"verb":"call","path":"/mcp/docs/search","args":{"q":"x"}}"#).unwrap(),
        "call the tool search on the MCP server docs",
        None,
        &[("arguments", r#"{"q":"x"}"#)],
    );
    check(
        Request::model("anthropic").unwrap(),
        "send requests to the model provider anthropic, which may cost money",
        None,
        &[],
    );
    check(Request::surface(), "update its surface", None, &[]);
    check(
        Request::device(
            "/device/share",
            json!({"op": "share", "path": "/files/a.pdf"}),
        )
        .unwrap(),
        "share a file or text with another app",
        None,
        &[("path", "/files/a.pdf")],
    );
    check(
        Request::device(
            "/device/share",
            json!({"op": "share", "title": "T", "text": "hi"}),
        )
        .unwrap(),
        "share a file or text with another app",
        None,
        &[("title", "T"), ("text", "hi")],
    );
    check(
        Request::device(
            "/device/notify",
            json!({"op": "post", "title": "Done", "text": "x"}),
        )
        .unwrap(),
        "post a notification",
        None,
        &[("title", "Done"), ("text", "x")],
    );
    check(
        Request::device("/device/open", json!({"op": "open", "url": "tel:123"})).unwrap(),
        "open a link in another app",
        None,
        &[("url", "tel:123")],
    );
    // A tool named like the host: the bold range is Rust's, after the tool's.
    let r = Request::net("GET", "https://a.example/").unwrap();
    let w = card_what("a.example", &r, None);
    assert_eq!(w.text, "a.example wants to open a page on a.example");
    assert_eq!(w.host, Some(34..43));
    // Copy: a hop pinned to a device on the local network names it with its address.
    let ip: std::net::IpAddr = "192.168.1.5".parse().unwrap();
    let r = Request::net("GET", "http://router.local/admin").unwrap();
    let w = card_what("t", &r, Some(ip));
    assert_eq!(
        w.text,
        "t wants to open a page on a device on your local network: router.local (192.168.1.5)"
    );
    assert_eq!(&w.text[w.host.unwrap()], "router.local (192.168.1.5)");
    assert_eq!(
        card_details(&r, Some(ip)),
        vec![(
            "url".to_owned(),
            "http://router.local/admin (192.168.1.5)".to_owned()
        )]
    );
    let r = Request::net("PUT", "http://router.local/admin").unwrap();
    assert_eq!(
        card_what("t", &r, Some(ip)).text,
        "t wants to send requests that can change things at a device on your local network: router.local (192.168.1.5)"
    );
    // The notification's sentence: the line, capitalized.
    assert_eq!(
        card_description(&req(Verb::Write, "/fs/files/a.md", None).unwrap(), None),
        "Change or delete files at /files/a.md"
    );
}

/// The card's MCP `arguments`: compact, cut at 2000 characters with `… (<n> characters)`,
/// card-unsafe characters replaced.
#[test]
fn card_shows_arguments_cut() {
    let args = |v: Value| {
        let r = Request::new(Verb::Call, p("/mcp/docs/search"), Some(v)).unwrap();
        let f = card_details(&r, None);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].0, "arguments");
        f[0].1.clone()
    };
    let long = args(json!({ "q": "a".repeat(5000) }));
    assert!(long.ends_with("… (5008 characters)"), "{long}");
    assert_eq!(
        long.chars().count(),
        2000 + "… (5008 characters)".chars().count()
    );
    assert_eq!(args(json!({ "q": "a\u{202E}b" })), "{\"q\":\"a\u{FFFD}b\"}");
    assert_eq!(args(json!({})), "{}");
}

fn grant(verb: Verb, path: &str, matching: Match, mode: Mode, scope: GrantScope) -> Grant {
    Grant {
        id: 1,
        verb,
        path: p(path),
        matching,
        args_pin: None,
        mode,
        scope,
        conversation: None,
        label: None,
        created_ms: 0,
        expires_ms: None,
        consumed: false,
        approval: None,
    }
}

/// Values "Settings": a grant's sentence (the design's examples and each root's rows) and its
/// status line.
#[test]
fn grant_sentences() {
    use GrantScope::Always;
    use Match::{Exact, Prefix};
    use Mode::Allow;
    let s = |verb, path, m| grant_sentence(&grant(verb, path, m, Allow, Always));
    // The design's examples.
    assert_eq!(
        s(Verb::Read, "/fs/files/notes", Prefix),
        "Read files in /files/notes and below"
    );
    assert_eq!(
        s(Verb::Read, "/net/https/com.example.www/", Prefix),
        "Open pages on www.example.com"
    );
    assert_eq!(
        s(Verb::Read, "/net/https/com.example", Prefix),
        "Open pages on example.com and its subdomains"
    );
    // fs.
    assert_eq!(
        s(Verb::Read, "/fs/files/notes/a.md", Exact),
        "Read /files/notes/a.md"
    );
    assert_eq!(s(Verb::Read, "/fs/files", Prefix), "Read all of /files");
    assert_eq!(
        s(Verb::Read, "/fs/shared/docs", Prefix),
        "Read all of /shared/docs"
    );
    assert_eq!(
        s(Verb::Write, "/fs/files/a.md", Exact),
        "Change or delete /files/a.md"
    );
    assert_eq!(
        s(Verb::Write, "/fs/files/notes", Prefix),
        "Change or delete files in /files/notes and below"
    );
    // net.
    assert_eq!(
        s(Verb::Read, "/net/https/com.example/a", Exact),
        "Open the page https://example.com/a"
    );
    assert_eq!(
        s(Verb::Call, "/net/https:8443/com.example.api/v1", Exact),
        "Send requests that can change things at https://api.example.com:8443/v1"
    );
    assert_eq!(
        s(Verb::Call, "/net/https/com.example.api/", Prefix),
        "Send requests that can change things at api.example.com"
    );
    // A prefix grant below the site root names its path, never the whole host (final review
    // M1).
    assert_eq!(
        s(Verb::Read, "/net/https/com.example/docs/a", Prefix),
        "Open pages at https://example.com/docs/a and below"
    );
    assert_eq!(
        s(Verb::Call, "/net/https:8443/com.example.api/v1/", Prefix),
        "Send requests that can change things at https://api.example.com:8443/v1/ and below"
    );
    // mcp, model, ui.
    assert_eq!(
        s(Verb::Call, "/mcp/docs/search", Prefix),
        "Call the tool search on the MCP server docs"
    );
    assert_eq!(
        s(Verb::Call, "/model/anthropic", Prefix),
        "Send requests to the model provider anthropic, which may cost money"
    );
    assert_eq!(s(Verb::Write, "/ui/surfaces", Prefix), "Update its surface");
    // device.
    assert_eq!(
        s(Verb::Call, "/device/notify", Prefix),
        "Post notifications"
    );
    assert_eq!(
        s(Verb::Call, "/device/open/https/com.example/", Prefix),
        "Open links on example.com in other apps"
    );
    // A prefix below the site root names its path, as `net` does (P26).
    assert_eq!(
        s(Verb::Call, "/device/open/https/com.example/docs/a", Prefix),
        "Open links at https://example.com/docs/a and below in other apps"
    );
    assert_eq!(
        s(Verb::Call, "/device/open/https/com.example/docs/", Prefix),
        "Open links at https://example.com/docs/ and below in other apps"
    );
    assert_eq!(
        s(Verb::Call, "/device/open/https/com.example", Prefix),
        "Open links on example.com in other apps"
    );
    assert_eq!(
        s(Verb::Call, "/device/open/tel/123", Exact),
        "Open the link tel:123 in another app"
    );

    // Status: mode and scope; 1 hour with its local end time.
    let status = |mode, scope, expires: Option<u64>| {
        let mut g = grant(Verb::Read, "/fs/files", Prefix, mode, scope);
        g.expires_ms = expires;
        grant_status(&g, 1_000, 3600)
    };
    assert_eq!(status(Allow, Always, None), "Allow · Always");
    assert_eq!(
        status(Mode::Deny, GrantScope::Conversation, None),
        "Deny · This conversation"
    );
    assert_eq!(status(Mode::Ask, GrantScope::Once, None), "Ask · Once");
    // An extension's own permission: "This conversation" would read as the conversation asked for.
    let mut own = grant(
        Verb::Read,
        "/ext/demo/items",
        Prefix,
        Allow,
        GrantScope::Conversation,
    );
    assert_eq!(grant_status(&own, 1_000, 3600), "Allow · In this chat");
    own.scope = GrantScope::Always;
    assert_eq!(grant_status(&own, 1_000, 3600), "Allow · Always");
    // 13:05 UTC is 14:05 at +1 hour.
    let at = (13 * 3600 + 5 * 60) * 1000;
    assert_eq!(
        status(Allow, GrantScope::OneHour, Some(at)),
        "Allow · 1 hour · until 14:05"
    );
    assert_eq!(
        status(Allow, GrantScope::OneHour, Some(500)),
        "Allow · 1 hour · expired"
    );
}
