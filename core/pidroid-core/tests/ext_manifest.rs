//! Plan 2a Task 5: an extension's manifest, the draft snapshot's caps and its digest.

use std::path::{Path, PathBuf};

use pidroid_core::ext::snapshot::EXTENSION_RULES;
use pidroid_core::ext::{
    builtin_extensions, is_reserved_name, parse_manifest, read_draft, read_installed, Snapshot,
};
use serde_json::{json, Value};

fn greeter_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/greeter")
}

fn greeter_json() -> Value {
    serde_json::from_slice(&std::fs::read(greeter_dir().join("package.json")).unwrap()).unwrap()
}

/// A copy of the greeter draft in a temporary directory.
fn greeter_copy() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for f in ["package.json", "index.ts", "test.ts"] {
        std::fs::copy(greeter_dir().join(f), dir.path().join(f)).unwrap();
    }
    dir
}

#[test]
fn parses_the_greeter() {
    let snapshot = read_draft(&greeter_dir()).unwrap();
    assert_eq!(
        snapshot.files.keys().collect::<Vec<_>>(),
        ["index.ts", "package.json", "test.ts"]
    );
    let m = snapshot.manifest().unwrap();
    assert_eq!(m.name, "greeter");
    assert_eq!(m.version, "1.0.0");
    assert!(m.description.as_deref().unwrap().starts_with("Greets"));
    assert_eq!(m.entries, ["./index.ts"]);
    assert_eq!(m.test, "./test.ts");
    assert_eq!(m.capabilities.len(), 1);
    assert_eq!(
        m.capabilities["greet"],
        [json!({"verb": "write", "file": "{args.path}"})]
    );
    assert_eq!(m.tool_views["greet"]["icon"], "tool");
}

#[test]
fn builtin_names_are_embedded_and_reserved() {
    let b = builtin_extensions();
    assert!(b["fs-tools"].iter().any(|t| t == "write"), "{b:?}");
    assert!(
        b.contains_key("stamp") && b.contains_key("fit-images"),
        "{b:?}"
    );
    for n in [
        "web-fetch",
        "stamp",
        "fit-images",
        "image-budget",
        "ext-run",
        "debug-tools",
        "extension-install",
        "media",
    ] {
        assert!(is_reserved_name(n), "{n}");
    }
    assert!(!is_reserved_name("greeter"));
}

/// `parse_manifest` on the greeter's `package.json` changed by `edit`; the error.
fn refused(edit: impl FnOnce(&mut Value)) -> String {
    let mut v = greeter_json();
    edit(&mut v);
    parse_manifest(&serde_json::to_vec(&v).unwrap())
        .map(|m| panic!("accepted {v}: {m:?}"))
        .unwrap_err()
}

/// The greeter with `greet`'s capability requests replaced by `requests`.
fn with_requests(requests: Value) -> Result<(), String> {
    let mut v = greeter_json();
    v["pidroid"]["capabilities"]["greet"] = requests;
    parse_manifest(&serde_json::to_vec(&v).unwrap()).map(drop)
}

#[test]
fn refuses_bad_manifests() {
    let req = "pidroid.capabilities.greet[0]";
    let cases: Vec<(String, &str)> = vec![
        (refused(|v| drop(v.as_object_mut().unwrap().remove("version"))), "version: missing"),
        (refused(|v| v["version"] = json!("1.0 beta")), "version:"),
        // The version names a directory (`vfs/extensions/<name>/<version>`, Task 6).
        (refused(|v| v["version"] = json!("..")), "version:"),
        (refused(|v| v["version"] = json!(".1")), "version:"),
        (refused(|v| v["version"] = json!("1.0.tmp")), "version:"),
        (refused(|v| v["name"] = json!("Greeter")), "name:"),
        (refused(|v| v["name"] = json!("web-fetch")), "name:"),
        (refused(|v| v["name"] = json!("media")), "name:"),
        (refused(|v| v["name"] = json!("extension-install")), "name:"),
        (refused(|v| v["pi"] = json!({"extensions": ["./index.ts"]})), "pi.extensions:"),
        (refused(|v| v["pidroid"]["skills"] = json!([])), "pidroid.skills:"),
        (refused(|v| v["pidroid"]["extensions"] = json!([])), "pidroid.extensions:"),
        (refused(|v| v["pidroid"]["extensions"] = json!(["../x.ts"])), "pidroid.extensions[0]:"),
        (refused(|v| v["pidroid"]["extensions"] = json!(["/index.ts"])), "pidroid.extensions[0]:"),
        (refused(|v| v["pidroid"]["extensions"] = json!(["./a.md"])), "pidroid.extensions[0]:"),
        (refused(|v| drop(v["pidroid"].as_object_mut().unwrap().remove("test"))), "pidroid.test: missing"),
        (
            refused(|v| v["pidroid"]["capabilities"]["greet"][0]["mount"] = json!("{args.mount}")),
            "pidroid.capabilities.greet[0].mount:",
        ),
        (
            refused(|v| v["pidroid"]["capabilities"]["greet"][0]["path"] = json!("{args.a-b}")),
            "pidroid.capabilities.greet[0].path:",
        ),
        (
            refused(|v| v["pidroid"]["capabilities"]["greet"][0]["kind"] = json!("camera")),
            "pidroid.capabilities.greet[0].kind:",
        ),
        (
            refused(|v| v["pidroid"]["toolViews"]["greet"]["icon"] = json!("rocket")),
            "pidroid.toolViews.greet.icon:",
        ),
        (with_requests(json!([{"verb": "{args.k}", "path": "/fs/files"}])).unwrap_err(), "[0].verb:"),
        (with_requests(json!([{"verb": "delete", "path": "/fs/files"}])).unwrap_err(), "[0].verb:"),
        (with_requests(json!([{"path": "/fs/files"}])).unwrap_err(), "[0].verb: missing"),
        (with_requests(json!([{"kind": "fs", "verb": "write", "path": "/fs/files"}])).unwrap_err(), "[0].kind:"),
        (with_requests(json!([{"verb": "write", "path": "/elsewhere/x"}])).unwrap_err(), "[0].path:"),
        (with_requests(json!([{"verb": "write", "file": "/elsewhere/x"}])).unwrap_err(), "[0].file:"),
        (with_requests(json!([{"verb": "write", "file": "notes.md"}])).unwrap_err(), "[0].file:"),
        (with_requests(json!([{"verb": "write", "file": "/files/{args.name}"}])).unwrap_err(), "[0].file:"),
        (with_requests(json!([{"verb": "write"}])).unwrap_err(), "[0].path: missing"),
        (
            with_requests(json!([{"verb": "write", "file": "/files/a", "path": "/fs/files/a"}])).unwrap_err(),
            "[0]: give one of",
        ),
        (with_requests(json!([{"verb": "write", "file": "/files/a", "x": 1}])).unwrap_err(), "[0].x:"),
        (with_requests(json!([{"verb": "read", "url": "ftp://example.com/"}])).unwrap_err(), "[0].url:"),
        (with_requests(json!([{"verb": "read", "url": "file:///etc"}])).unwrap_err(), "[0].url:"),
        (with_requests(json!([{"verb": "write", "url": "https://a.example/x"}])).unwrap_err(), "[0].verb:"),
        (
            with_requests(json!([{"verb": "read", "url": "https://a.example/x", "method": "POST"}])).unwrap_err(),
            "[0].verb:",
        ),
        (with_requests(json!([{"verb": "read", "path": "/net/https/example.a/", "method": "GET"}])).unwrap_err(), "[0].method:"),
        (with_requests(json!([{"verb": "write", "file": "/files/a", "args": {}}])).unwrap_err(), "[0].args:"),
        (with_requests(json!([{"verb": "call", "path": "/device/camera"}])).unwrap_err(), "[0].path:"),
        (
            with_requests(json!([{"verb": "call", "path": "/device/share", "args": {"op": "share", "x": {"y": "{args.p}"}}}])).unwrap_err(),
            "[0].args.x:",
        ),
        (
            with_requests(json!([{"verb": "call", "path": "/device/share", "args": {"op": "post", "text": "{args.t}"}}])).unwrap_err(),
            "[0].args.op:",
        ),
        (with_requests(json!([{"verb": "read", "path": "/mcp/s/t"}])).unwrap_err(), "[0].verb:"),
        (with_requests(json!([{"verb": "call", "path": "/fs/files", "args": {"a": 1}}])).unwrap_err(), "[0].args:"),
        (with_requests(json!([])).unwrap_err(), "pidroid.capabilities.greet:"),
    ];
    for (e, field) in cases {
        assert!(e.contains(field), "{field:?} not in {e:?}");
        if field.starts_with("[0]") {
            assert!(e.starts_with(req), "{e}");
        }
    }

    // The missing test file is the snapshot's check (`parse_manifest` checks only the shape).
    let mut snapshot = read_draft(&greeter_dir()).unwrap();
    snapshot.files.remove("test.ts");
    let e = snapshot.manifest().unwrap_err();
    assert!(e.starts_with("pidroid.test:"), "{e}");
    snapshot.files.remove("package.json");
    assert!(snapshot.manifest().unwrap_err().starts_with("package.json"));
}

#[test]
fn accepts_request_templates() {
    for requests in [
        json!([{"verb": "read", "file": "/files/notes.md"}]),
        json!([{"verb": "write", "file": "{args.path}"}]),
        json!([{"verb": "read", "path": "/fs/workspace"}]),
        json!([{"verb": "read", "url": "{args.url}"}]),
        json!([{"verb": "call", "url": "https://Example.com:443/a", "method": "post"}]),
        json!([{"verb": "call", "url": "{args.url}", "method": "{args.method}"}]),
        json!([{"verb": "read", "path": "/net/https/com.example/"}]),
        json!([{"verb": "read", "path": "{args.path}"}]),
        json!([{"verb": "call", "path": "/device/share", "args": {"op": "share", "path": "{args.path}"}}]),
        json!([{"verb": "call", "path": "/device/notify", "args": {"op": "post", "title": "Done", "text": "{args.text}"}}]),
        json!([{"verb": "write", "path": "/ui/surfaces"}, {"verb": "call", "path": "/model/anthropic"}]),
        json!([{"verb": "call", "path": "/mcp/s/t"}]),
    ] {
        with_requests(requests.clone()).unwrap_or_else(|e| panic!("{requests}: {e}"));
    }
}

/// A draft holding `files` (relative path → bytes).
fn draft(files: &[(&str, Vec<u8>)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (rel, bytes) in files {
        let p = dir.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    dir
}

#[test]
fn snapshot_caps() {
    const KIB: usize = 1024;
    let many: Vec<(String, Vec<u8>)> = (0..129)
        .map(|i| (format!("f{i:03}.md"), b"x".to_vec()))
        .collect();
    let many: Vec<(&str, Vec<u8>)> = many.iter().map(|(p, b)| (p.as_str(), b.clone())).collect();
    let symlink = greeter_copy();
    std::os::unix::fs::symlink("index.ts", symlink.path().join("link.ts")).unwrap();
    let cases = [
        (draft(&many), "f128.md", "128 files"),
        (
            draft(&[("big.txt", vec![b'x'; 513 * KIB])]),
            "big.txt",
            "at most 524288",
        ),
        (
            draft(&[
                ("a.txt", vec![b'x'; 512 * KIB]),
                ("b.txt", vec![b'x'; 512 * KIB]),
                ("c.txt", vec![b'x'; 512 * KIB]),
                ("d.txt", vec![b'x'; 512 * KIB]),
                ("e.txt", b"x".to_vec()),
            ]),
            "e.txt",
            "at most 2097152 in total",
        ),
        (symlink, "link.ts", "symlinks"),
        (
            draft(&[("x.wasm", b"\0asm".to_vec())]),
            "x.wasm",
            "file type",
        ),
        (draft(&[("bad.txt", vec![0xff, 0xfe])]), "bad.txt", "UTF-8"),
        (
            draft(&[("a/b/c/d/e/f/g.ts", b"".to_vec())]),
            "a/b/c/d/e/f/g.ts",
            "at most 6",
        ),
        (
            draft(&[("a b.ts", b"".to_vec())]),
            "a b.ts",
            "[A-Za-z0-9._-]",
        ),
    ];
    for (dir, file, cap) in cases {
        let e = read_draft(dir.path()).unwrap_err();
        assert!(e.starts_with(file) && e.contains(cap), "{file}, {cap}: {e}");
    }
    // At the caps: fine.
    let at: Vec<(String, Vec<u8>)> = (0..4)
        .map(|i| (format!("a/b/c/d/e/{i}.txt"), vec![b'x'; 512 * KIB]))
        .collect();
    let at: Vec<(&str, Vec<u8>)> = at.iter().map(|(p, b)| (p.as_str(), b.clone())).collect();
    assert_eq!(read_draft(draft(&at).path()).unwrap().files.len(), 4);
}

#[test]
fn digest_is_order_and_content_sensitive() {
    let dir = greeter_copy();
    let a = read_draft(dir.path()).unwrap();
    assert_eq!(read_draft(dir.path()).unwrap().digest(), a.digest());

    std::fs::rename(dir.path().join("test.ts"), dir.path().join("test2.ts")).unwrap();
    let renamed = read_draft(dir.path()).unwrap();
    assert_ne!(renamed.digest(), a.digest());
    std::fs::rename(dir.path().join("test2.ts"), dir.path().join("test.ts")).unwrap();
    assert_eq!(read_draft(dir.path()).unwrap().digest(), a.digest());

    let mut bytes = std::fs::read(dir.path().join("index.ts")).unwrap();
    bytes[0] ^= 1;
    std::fs::write(dir.path().join("index.ts"), bytes).unwrap();
    assert_ne!(read_draft(dir.path()).unwrap().digest(), a.digest());

    // The digest is over path, length and bytes: moving a byte between files changes it.
    let s1 = Snapshot {
        files: [("a".into(), b"xy".to_vec()), ("b".into(), b"z".to_vec())].into(),
    };
    let s2 = Snapshot {
        files: [("a".into(), b"x".to_vec()), ("b".into(), b"yz".to_vec())].into(),
    };
    assert_ne!(s1.digest(), s2.digest());
}

#[test]
fn write_to_round_trips() {
    let snapshot = read_draft(&greeter_dir()).unwrap();
    let root = tempfile::tempdir().unwrap();
    let dest = root.path().join("greeter/1.0.0");
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    // A temporary directory a crash left behind is replaced.
    std::fs::create_dir_all(root.path().join("greeter/1.0.0.tmp/stale")).unwrap();
    snapshot.write_to(&dest, &EXTENSION_RULES).unwrap();
    assert_eq!(read_installed(&dest).unwrap(), snapshot);
    assert!(!root.path().join("greeter/1.0.0.tmp").exists());
    // An existing version is never overwritten.
    assert!(snapshot.write_to(&dest, &EXTENSION_RULES).is_err());
    // A path outside the rules is refused before anything is written.
    let mut bad = snapshot.clone();
    bad.files.insert("../escape.ts".into(), b"x".to_vec());
    let other = root.path().join("greeter/2.0.0");
    assert!(bad.write_to(&other, &EXTENSION_RULES).is_err());
    assert!(!other.exists() && !root.path().join("greeter/escape.ts").exists());
}

/// The shipped example's `package.json` is a valid manifest (the example itself is installed
/// end to end by `ext_loader` and `ext_propose`).
#[test]
fn example_manifest_parses() {
    let json = include_str!(
        "../../../runtime-js/agent-docs/examples/extensions/ask-before-sharing/package.json"
    );
    let m = parse_manifest(json.as_bytes()).unwrap_or_else(|e| panic!("{e}: {json}"));
    assert_eq!(m.name, "ask-before-sharing");
    assert_eq!(m.capabilities.len(), 1);
}

/// Plan 2e: `mcp__…` names are PiDroid's MCP tools; an installed extension may not use them.
#[test]
fn manifest_refuses_mcp_tool_names() {
    let caps = refused(|v| {
        let greet = v["pidroid"]["capabilities"]["greet"].clone();
        v["pidroid"]["capabilities"]["mcp__docs__search"] = greet;
    });
    assert_eq!(
        caps,
        "pidroid.capabilities.mcp__docs__search: mcp__docs__search starts with mcp__, \
         which PiDroid keeps for MCP tools"
    );
    let views = refused(|v| {
        let view = v["pidroid"]["toolViews"]["greet"].clone();
        v["pidroid"]["toolViews"]["mcp__x"] = view;
    });
    assert_eq!(
        views,
        "pidroid.toolViews.mcp__x: mcp__x starts with mcp__, which PiDroid keeps for MCP tools"
    );
    // Only the prefix is reserved.
    let mut v = greeter_json();
    let greet = v["pidroid"]["capabilities"]["greet"].clone();
    v["pidroid"]["capabilities"]["my_mcp__tool"] = greet;
    parse_manifest(&serde_json::to_vec(&v).unwrap()).unwrap();
}

#[test]
fn manifest_reads_providers() {
    let mut v = greeter_json();
    assert!(parse_manifest(&serde_json::to_vec(&v).unwrap())
        .unwrap()
        .providers
        .is_empty());
    v["pidroid"]["providers"] = json!({"ext-demo": {
        "name": "Demo",
        "origins": [{ "origin": "https://api.demo.example" }]
    }});
    let m = parse_manifest(&serde_json::to_vec(&v).unwrap()).unwrap();
    assert_eq!(m.providers.len(), 1);
    assert_eq!(m.providers[0].id, "ext-demo");
    // A bad declaration refuses the manifest, naming the field.
    let e =
        refused(|v| v["pidroid"]["providers"] = json!({"demo": {"name": "Demo", "origins": []}}));
    assert!(e.starts_with("pidroid.providers.demo"), "{e}");
}

/// No request is marked `always_ask`: a template whose path is filled later, so that its arguments
/// are not checked here, is of an older PiDroid. An MCP tool's own argument of that name is not
/// that.
#[test]
fn refuses_always_ask_in_request_templates() {
    let args = json!({"always_ask": true, "method": "POST", "url": "{args.url}"});
    let e =
        with_requests(json!([{"verb": "call", "path": "{args.path}", "args": args}])).unwrap_err();
    let field = "old-style extension: pidroid.capabilities.greet[0].args.always_ask: ";
    assert!(e.starts_with(field), "{e}");
    with_requests(json!([{"verb": "call", "path": "/mcp/s/t", "args": {"always_ask": true}}]))
        .unwrap();
}

/// An extension's own permission is one its code asks for, never a template: a literal path
/// below `/ext` is refused, and a placeholder path, whose arguments are checked only once filled,
/// takes no card. An MCP tool's own argument of that name is not that.
#[test]
fn refuses_own_permissions_in_request_templates() {
    for args in [
        json!({"card": "{args.card}"}),
        json!({"method": "POST", "url": "https://s.example/mcp",
               "card": {"title": "T", "rows": []}}),
    ] {
        for (path, field) in [
            ("/ext/greeter/k", "[0].path"),
            ("/ext/greeter/k/@net/https/example.s/mcp", "[0].path"),
            ("/ext/other/k", "[0].path"),
            ("{args.path}", "[0].args"),
        ] {
            let e = with_requests(json!([{"verb": "call", "path": path, "args": args}]))
                .expect_err(path);
            assert!(e.contains(field), "{e}");
        }
    }
    let e = with_requests(json!([{"verb": "read", "path": "/ext/greeter/k"}])).unwrap_err();
    assert!(e.contains("[0].path"), "{e}");
    with_requests(json!([{"verb": "call", "path": "/mcp/s/t", "args": {"card": "{args.card}"}}]))
        .unwrap();
}

/// The greeter with its `greet` templates replaced by computed permissions that declare `list`.
fn with_declares(list: Value) -> Result<std::collections::BTreeMap<String, Vec<String>>, String> {
    let mut v = greeter_json();
    v["pidroid"].as_object_mut().unwrap().remove("capabilities");
    v["pidroid"]["declares"] = json!({"greet": list});
    parse_manifest(&serde_json::to_vec(&v).unwrap()).map(|m| m.declares)
}

#[test]
fn declares_lists_what_computed_permissions_may_ask_for() {
    let own = json!([
        "call /ext/greeter/force-push",
        "read /ext/greeter/conversations",
        "write /ext/greeter/a%20b/c",
        "net"
    ]);
    assert_eq!(json!(with_declares(own.clone()).unwrap()["greet"]), own);
    for bad in [
        "call /ext/greeter",
        "call /ext/other/k",
        "call /ext/greeter/k/",
        "call /ext/greeter/%2e",
        "call /ext/greeter/k/@net/https/com.example/",
        "call /fs/files/a",
        "delete /ext/greeter/k",
        "/ext/greeter/k",
        "call  /ext/greeter/k",
    ] {
        let e = with_declares(json!([bad])).unwrap_err();
        assert!(e.starts_with("pidroid.declares.greet"), "{bad}: {e}");
    }
    // The form of PiDroid 2.4.0 is refused as old-style, naming the new one, and still reads
    // when installed.
    let e = with_declares(json!(["net", "named:replace-site"])).unwrap_err();
    assert_eq!(
        e,
        "old-style extension: pidroid.declares.greet: \"named:replace-site\" is gone: list \"call \
         /ext/greeter/replace-site\" and use extRequest"
    );
    for bad in ["named:", "named:A", "named:a:b", "named:a/b"] {
        let e = with_declares(json!([bad])).unwrap_err();
        assert!(e.starts_with("pidroid.declares.greet"), "{bad}: {e}");
    }
    let list = json!([
        "fs",
        "net",
        "net:https://api.example.com",
        "net:http://10.0.0.2:8080",
        "call /device/share",
        "read /device/calendar"
    ]);
    let got = with_declares(list.clone()).unwrap();
    assert_eq!(json!(got["greet"]), list);
    // A tool that asks for nothing, and only says its results are external content.
    assert!(with_declares(json!([])).unwrap()["greet"].is_empty());
    for bad in [
        json!("net"),
        json!(["files"]),
        json!(["net", "net"]),
        json!(["net:api.example.com"]),
        json!(["net:https://api.example.com/path"]),
        json!(["net:HTTPS://API.example.com"]),
        json!(["net:ftp://example.com"]),
        // A device source's root with a verb one of its ops has, written exactly.
        json!(["call /device/share", "call /device/share"]),
        json!(["read /device/share"]),
        json!(["write /device/calendar"]),
        json!(["call /device/nope"]),
        json!(["call /device"]),
        json!(["read /device/calendar/2"]),
        json!(["read /device/calendar/"]),
        json!(["call  /device/share"]),
        json!(["/device/share"]),
        json!(["device:share"]),
    ] {
        let e = with_declares(bad.clone()).unwrap_err();
        assert!(e.starts_with("pidroid.declares.greet"), "{bad}: {e}");
    }
    // A tool has templates or computed permissions, not both.
    let e = refused(|v| v["pidroid"]["declares"] = json!({"greet": ["fs"]}));
    assert!(e.starts_with("pidroid.declares.greet"), "{e}");
}
