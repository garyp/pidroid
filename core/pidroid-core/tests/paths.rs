//! Resource paths, verbs and matching (Phase 6a Task 1; design "Paths", "Matching", B2, B3,
//! B14, B39): the shared vectors in `core/schema/tests/path-vectors.json`, which the runtime's TS
//! helpers also pass (`runtime-js/test/paths.test.mjs`).

use pidroid_core::broker::path::{self, covers, Match, ResourcePath, Root, Verb};
use proptest::prelude::*;
use serde_json::Value;

const VECTORS: &str = include_str!("../../schema/tests/path-vectors.json");

fn vectors() -> Value {
    serde_json::from_str(VECTORS).expect("path-vectors.json is JSON")
}

fn rows<'a>(v: &'a Value, key: &str) -> &'a Vec<Value> {
    v[key].as_array().expect("an array of rows")
}

fn url(s: &str) -> Option<url::Url> {
    url::Url::parse(s).ok()
}

/// A build row's input through its builder: `None` where the builder refuses it.
fn build(row: &Value) -> Option<ResourcePath> {
    let input = &row["input"];
    let text = || input.as_str().expect("a string input");
    match row["kind"].as_str().expect("a kind") {
        "fs" => path::fs(text()).ok(),
        "fsContents" => path::fs_contents(text()).ok(),
        "net" => path::net(&url(text())?).ok(),
        "netOrigin" => path::net_origin(&url(text())?).ok(),
        "netDomain" => path::net_domain(&url(text())?),
        "mcp" => path::mcp(
            input[0].as_str().expect("server"),
            input[1].as_str().expect("tool"),
        )
        .ok(),
        "model" => path::model(text()).ok(),
        "schedules" => path::schedules(text()).ok(),
        "deviceOpen" => path::device_open(text()).ok(),
        kind => panic!("unknown kind {kind}"),
    }
}

/// Every canonical path the vectors name: build outputs, grants and requests.
fn vector_paths() -> Vec<ResourcePath> {
    let v = vectors();
    let mut out: Vec<ResourcePath> = Vec::new();
    for row in rows(&v, "build") {
        if let Some(p) = row["path"].as_str() {
            out.push(path::parse(p).unwrap());
        }
    }
    for row in rows(&v, "ext") {
        if let Some(p) = row["path"].as_str() {
            out.push(path::parse(p).unwrap());
        }
    }
    for row in rows(&v, "covers").iter().chain(rows(&v, "extCovers")) {
        for key in ["grant", "request"] {
            if let Ok(p) = path::parse(row[key].as_str().unwrap()) {
                out.push(p);
            }
        }
    }
    out.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    out.dedup();
    out
}

#[test]
fn build_vectors() {
    let v = vectors();
    for row in rows(&v, "build") {
        let built = build(row);
        if row["error"] == Value::Bool(true) {
            assert!(built.is_none(), "{row}: expected an error, got {built:?}");
            continue;
        }
        let want = row["path"].as_str().expect("a path or an error");
        let built = built.unwrap_or_else(|| panic!("{row}: refused"));
        assert_eq!(built.as_str(), want, "{row}");
        assert_eq!(path::parse(want).as_ref(), Ok(&built), "{row}: parse");
    }
}

/// An `ext` row's path through its builder: `None` where the builder refuses it.
fn build_ext(row: &Value) -> Option<ResourcePath> {
    let input = &row["input"];
    let ext = input[0].as_str().expect("an extension");
    let segments: Vec<&str> = input[1]
        .as_array()
        .expect("segments")
        .iter()
        .map(|s| s.as_str().expect("a segment"))
        .collect();
    match input[2].as_str() {
        Some(address) => path::ext_net(ext, &segments, &url(address)?).ok(),
        None => path::ext(ext, &segments).ok(),
    }
}

#[test]
fn ext_vectors() {
    let v = vectors();
    for row in rows(&v, "ext") {
        let built = build_ext(row);
        if row["error"] == Value::Bool(true) {
            assert!(built.is_none(), "{row}: expected an error, got {built:?}");
            continue;
        }
        let built = built.unwrap_or_else(|| panic!("{row}: refused"));
        assert_eq!(built.as_str(), row["path"].as_str().unwrap(), "{row}");
        assert_eq!(path::parse(built.as_str()).as_ref(), Ok(&built), "{row}");
        assert_eq!(built.root(), Root::Ext);
        assert_eq!(built.family_root(), built);
        assert_eq!(built.ext_owner(), row["input"][0].as_str(), "{row}");
        assert_eq!(
            serde_json::json!(built.ext_segments().unwrap()),
            row["input"][1],
            "{row}"
        );
        let address = row["input"][2].as_str().map(|u| {
            let mut u = url(u).unwrap();
            u.set_query(None);
            path::net(&u).unwrap()
        });
        assert_eq!(built.ext_address(), address, "{row}");
    }
    for refused in rows(&v, "extRefused") {
        let refused = refused.as_str().unwrap();
        assert!(path::parse(refused).is_err(), "{refused:?} parsed");
    }
    // Other roots have none of these.
    let net = path::parse("/net/https/com.example/@net/https/com.example/").unwrap();
    assert_eq!(
        (net.ext_owner(), net.ext_segments(), net.ext_address()),
        (None, None, None)
    );
}

/// An extension's path is bounded: a segment by its decoded bytes, the part before an address
/// by its written ones.
#[test]
fn ext_paths_are_bounded() {
    let longest = "a".repeat(1000);
    assert!(path::ext("demo", &[&longest]).is_ok());
    assert!(path::ext("demo", &[&format!("{longest}a")]).is_err());
    // "/ext/demo" is 9 bytes, and each segment brings its "/": 9 + 3 * 1001 + 988 = 4000.
    let most = ["b".repeat(1000), "b".repeat(1000), "b".repeat(1000)];
    let mut segments: Vec<&str> = most.iter().map(String::as_str).collect();
    let last = "c".repeat(987);
    segments.push(&last);
    let full = path::ext("demo", &segments).unwrap();
    assert_eq!(full.as_str().len(), 4000);
    assert_eq!(path::parse(full.as_str()), Ok(full.clone()));
    let over = "c".repeat(988);
    segments[3] = &over;
    assert!(path::ext("demo", &segments).is_err());
    assert!(path::parse(&format!("{full}c")).is_err());
    // An address is not counted.
    segments[3] = &last;
    let page = url(&format!("https://example.com/{longest}")).unwrap();
    assert!(path::ext_net("demo", &segments, &page).is_ok());
    // Encoded bytes count: 1,000 bytes of "/" are written as 3,000.
    let slashes = "/".repeat(1000);
    assert!(path::ext("demo", &[&slashes]).is_ok());
    assert!(path::ext("demo", &[&slashes, &slashes]).is_err());
}

#[test]
fn covers_vectors() {
    let v = vectors();
    for row in rows(&v, "covers").iter().chain(rows(&v, "extCovers")) {
        let grant = row["grant"].as_str().unwrap();
        let m = Match::parse(row["match"].as_str().unwrap()).expect("a match kind");
        let request = path::parse(row["request"].as_str().unwrap())
            .unwrap_or_else(|e| panic!("{row}: request {e}"));
        let want = row["covers"].as_bool().unwrap();
        if row["grantRefused"] == Value::Bool(true) {
            // No builder writes this grant, so none can be stored; the lib tests check that
            // `covers` itself refuses it too.
            assert!(path::parse(grant).is_err(), "{row}: grant parses");
            assert!(!want, "{row}: a refused grant covers nothing");
            continue;
        }
        let grant = path::parse(grant).unwrap_or_else(|e| panic!("{row}: grant {e}"));
        assert_eq!(covers(&grant, m, &request), want, "{row}");
    }
}

#[test]
fn parse_refuses_non_canonical() {
    for s in [
        "",
        "fs/files/a",
        "/",
        "/net/https/COM.example/",
        "/net/https/com.example.WWW/",
        "/net/HTTPS/com.example/",
        "/net/https:443/com.example/",
        "/net/https:08443/com.example/",
        "/net/ftp/com.example/",
        "/net/https/com.example/a?q=1",
        "/net/https/com.example/a#f",
        "/net/https/com.example/a\\b",
        "/net/https/com.example/a b",
        "/net/https/com.example/a/../b",
        "/net/https/com.example/./b",
        "/net/https/com.example.www",
        "/net/https/io.github",
        "/net/https/localhost",
        "/net/https/com..example/",
        "/net/https/com.example@evil.com/",
        "/net/https/com.example/a\0",
        "/net",
        "/net/https",
        "/net/https/",
        "/fs/files/a/../b",
        "/fs/files/a/./b",
        "/fs/files/a//b",
        "/fs/files/",
        "/fs/files/a\u{202e}b",
        "/fs/elsewhere/x",
        "/fs",
        "/unknown/x",
        "/mcp/s",
        "/mcp/s/t/u",
        "/mcp/s/..",
        "/mcp/s/t u",
        "/model",
        "/model/p/q",
        "/ui",
        "/ui/surfaces/x",
        "/ui/other",
        "/device",
        "/device/",
        "/device/notify/",
        "/device/notify//x",
        "/device/test-items/./x",
        "/device/test-items/..",
        "/device/test-items/a\u{7}",
        "/device/open/mailto/a@b.c",
        "/device/open/mailto/a%40b.c/x",
        "/device/open/mailto:25/x",
        "/device/open/MAILTO/a%40b.c",
        "/device/open/https/COM.example/",
        "/device/open/https/com.example.www",
        "/device/open/mailto/%ff",
        "/schedules",
        "/schedules/",
        "/schedules/abc",
        "/schedules/042",
        "/schedules/42/x",
    ] {
        assert!(path::parse(s).is_err(), "{s:?} parsed");
    }
    // The canonical neighbours do parse. `/net/https/com.example./` and `/net/https/example.com/`
    // are canonical too: the paths of the hosts `com.example.` and `com.example`.
    for s in [
        "/net/https/com.example./",
        "/net/https/example.com/",
        "/fs/files/a/b",
        "/net/https/com.example/a//b",
        "/net/https/example.com./",
        "/net/https/com.example",
        "/device/open",
        "/device/open/https/com.example.www/",
        "/device/open/https/com.example",
        "/device/notify",
        "/device/test-items/2/entries/7",
        "/ui/surfaces",
    ] {
        assert_eq!(
            path::parse(s).map(|p| p.as_str().to_owned()),
            Ok(s.to_owned())
        );
    }
}

#[test]
fn family_roots() {
    for (p, root, family) in [
        ("/fs/files/a/b.md", Root::Fs, "/fs/files"),
        ("/fs/shared/tree/x", Root::Fs, "/fs/shared"),
        ("/fs/inbox", Root::Fs, "/fs/inbox"),
        (
            "/net/https:8443/com.example.www/a/b",
            Root::Net,
            "/net/https:8443/com.example.www/",
        ),
        (
            "/net/https/com.example",
            Root::Net,
            "/net/https/com.example/",
        ),
        ("/mcp/s/t", Root::Mcp, "/mcp/s/t"),
        ("/model/p", Root::Model, "/model/p"),
        ("/ui/surfaces", Root::Ui, "/ui/surfaces"),
        ("/device/notify", Root::Device, "/device/notify"),
        (
            "/device/open/https/com.example/x",
            Root::Device,
            "/device/open",
        ),
        ("/device/open/mailto/a%40b.c", Root::Device, "/device/open"),
        (
            "/device/test-items/2/entries/7",
            Root::Device,
            "/device/test-items",
        ),
    ] {
        let p = path::parse(p).unwrap();
        assert_eq!(p.root(), root, "{p}");
        assert_eq!(p.family_root().as_str(), family, "{p}");
    }
    assert_eq!(path::surfaces().as_str(), "/ui/surfaces");
}

#[test]
fn accessors() {
    let p = |s: &str| path::parse(s).unwrap();
    assert_eq!(p("/fs/files/a.md").vfs_path(), Some("/files/a.md"));
    assert_eq!(p("/fs/inbox").vfs_path(), Some("/inbox"));
    assert_eq!(p("/mcp/s/t").vfs_path(), None);

    assert_eq!(
        p("/net/https:8443/com.example.www/a")
            .display_host()
            .as_deref(),
        Some("www.example.com")
    );
    assert_eq!(
        p("/net/https/com.example").display_host().as_deref(),
        Some("example.com")
    );
    assert_eq!(
        p("/net/http/192.168.1.10/").display_host().as_deref(),
        Some("192.168.1.10")
    );
    assert_eq!(
        p("/net/http/[fe80::1]/").display_host().as_deref(),
        Some("[fe80::1]")
    );
    assert_eq!(
        p("/net/https/example.com./").display_host().as_deref(),
        Some("example.com.")
    );
    assert_eq!(
        p("/net/http/localhost/").display_host().as_deref(),
        Some("localhost")
    );
    assert_eq!(
        p("/device/open/https/com.example.www/p")
            .display_host()
            .as_deref(),
        Some("www.example.com")
    );
    assert_eq!(p("/device/open/mailto/a%40b.c").display_host(), None);
    assert_eq!(p("/fs/files/a").display_host(), None);

    assert!(p("/net/https/com.example").is_domain_form());
    assert!(p("/device/open/https/com.example").is_domain_form());
    assert!(!p("/net/https/com.example/").is_domain_form());
    assert!(!p("/net/https/com.example/a").is_domain_form());
    assert!(!p("/fs/files/a.b").is_domain_form());
    assert!(!p("/mcp/s/t").is_domain_form());

    let prefixes = p("/net/https/com.example.www/a//b").candidate_prefixes();
    for want in [
        "/net/https/com.example.www/a//b",
        "/net",
        "/net/",
        "/net/https",
        "/net/https/",
        "/net/https/com",
        "/net/https/com.example",
        "/net/https/com.example.www",
        "/net/https/com.example.www/",
        "/net/https/com.example.www/a",
        "/net/https/com.example.www/a/",
        "/net/https/com.example.www/a//",
    ] {
        assert!(
            prefixes.iter().any(|x| x == want),
            "{want} missing from {prefixes:?}"
        );
    }
    // No `.` boundary outside a DNS host segment, nor inside a trailing-dot host (H2).
    assert!(!p("/fs/files/a.b/c")
        .candidate_prefixes()
        .iter()
        .any(|x| x == "/fs/files/a"));
    let dotted = p("/net/https/app.shop./x").candidate_prefixes();
    assert!(
        !dotted.iter().any(|x| x == "/net/https/app.shop"),
        "{dotted:?}"
    );
    let ip = p("/net/https/192.168.1.10/").candidate_prefixes();
    assert!(!ip.iter().any(|x| x == "/net/https/192.168.1"), "{ip:?}");
}

#[test]
fn verbs_and_methods() {
    for v in [Verb::Read, Verb::Write, Verb::Call] {
        assert_eq!(Verb::parse(v.as_str()), Some(v));
    }
    assert_eq!(Verb::Read.as_str(), "read");
    assert_eq!(Verb::Write.as_str(), "write");
    assert_eq!(Verb::Call.as_str(), "call");
    assert_eq!(Verb::parse("Read"), None);
    assert_eq!(Verb::parse("inject"), None);
    assert_eq!(Verb::for_method("GET"), Verb::Read);
    assert_eq!(Verb::for_method("HEAD"), Verb::Read);
    for m in [
        "POST", "PUT", "DELETE", "PATCH", "OPTIONS", "get", "head", "",
    ] {
        assert_eq!(Verb::for_method(m), Verb::Call, "{m}");
    }
    for m in [Match::Prefix, Match::Exact] {
        assert_eq!(Match::parse(m.as_str()), Some(m));
    }
    assert_eq!(Match::Prefix.as_str(), "prefix");
    assert_eq!(Match::Exact.as_str(), "exact");
    assert_eq!(Match::parse("Prefix"), None);
}

#[test]
fn builders_refuse_other_forms() {
    // `device` never writes a `/device/open/…` link path: only `device_open` does.
    assert!(path::device("open", &["mailto", "x"]).is_err());
    assert_eq!(path::device("open", &[]).unwrap().as_str(), "/device/open");
    assert_eq!(
        path::device("test-items", &["2", "entries", "7"])
            .unwrap()
            .as_str(),
        "/device/test-items/2/entries/7"
    );
    assert!(path::device("a/b", &[]).is_err());
    assert!(path::device("..", &[]).is_err());
    assert!(path::device("s", &[""]).is_err());
    assert!(path::device("s", &["a/b"]).is_err());
    assert!(path::device("s", &[".."]).is_err());
    assert!(path::device("s", &["a\u{200b}"]).is_err());
    assert!(path::fs("files/a").is_err());
    assert!(path::fs("/files/a\0").is_err());
    assert!(path::fs("/files/\u{202e}").is_err());
    assert!(path::fs("/../files").is_err());
}

proptest! {
    /// Whatever a prefix grant covers, the request's candidate prefixes name it, so a lookup by
    /// `candidate_prefixes` finds every grant that applies. Grants: every vector path and every
    /// canonical cut of a request path.
    #[test]
    fn candidate_prefixes_hold_every_cover(
        req in prop::sample::select(vector_paths()),
        cut in any::<prop::sample::Index>(),
    ) {
        let candidates = req.candidate_prefixes();
        let s = req.as_str();
        let at = cut.index(s.len() + 1);
        let mut grants = vector_paths();
        if let Some(g) = s.get(..at).and_then(|g| path::parse(g).ok()) {
            grants.push(g);
        }
        for g in grants {
            if covers(&g, Match::Prefix, &req) {
                prop_assert!(
                    candidates.iter().any(|c| c == g.as_str()),
                    "{g} covers {req} but is not in {candidates:?}"
                );
            }
        }
    }
}
