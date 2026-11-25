//! The VFS: mounts, path rules, file operations and fs grants (Phase 1a Task 9, spec §7.4).

mod common;

use std::path::PathBuf;

use common::test_config;
use pidroid_core::agent::Agent;
use pidroid_core::boundary::{decode_bytes, encode_bytes};
use pidroid_core::broker::capability::{Capability, FsOp, Mode, Mount, Params};
use pidroid_core::broker::{GrantScope, GrantSpec, Target};
use serde_json::{json, Value};

/// No request reaches it; these agents never make a model call.
const NO_SERVER: &str = "http://127.0.0.1:9";

struct Fixture {
    dir: tempfile::TempDir,
    agent: Agent,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let agent = Agent::start(test_config(dir.path(), NO_SERVER))
            .await
            .unwrap();
        Self { dir, agent }
    }

    /// The on-disk directory of the VFS root.
    fn vfs_dir(&self) -> PathBuf {
        self.dir.path().join("vfs")
    }

    /// Calls `name` and returns Durable's `Result` shape: `Ok(value)` or `Err((code, message))`.
    async fn call(&self, name: &str, args: Value) -> Result<Value, (String, String)> {
        let out = self
            .agent
            .debug_host_call(name, &args.to_string())
            .await
            .unwrap_or_else(|e| panic!("{name} rejected: {e}"));
        let v: Value = serde_json::from_str(&out).unwrap();
        if v["ok"] == json!(true) {
            Ok(v["value"].clone())
        } else {
            let e = &v["error"];
            Err((
                e["code"].as_str().unwrap().to_string(),
                e["message"].as_str().unwrap().to_string(),
            ))
        }
    }

    async fn write(&self, path: &str, data: &[u8]) -> Result<Value, (String, String)> {
        self.call(
            "vfs_write",
            json!({"path": path, "data": encode_bytes(data), "append": false}),
        )
        .await
    }

    /// The whole file at `path`, through a binary reader.
    async fn read(&self, path: &str) -> Result<Vec<u8>, (String, String)> {
        let id = self
            .call("vfs_open_reader", json!({"path": path, "noFollow": false}))
            .await?["id"]
            .clone();
        let mut out = Vec::new();
        loop {
            let got = self
                .call(
                    "vfs_reader_read",
                    json!({"id": id, "offset": out.len(), "length": 1 << 20}),
                )
                .await?;
            let got = decode_bytes(&got).unwrap();
            if got.is_empty() {
                break;
            }
            out.extend(got);
        }
        self.call("vfs_reader_close", json!({ "id": id })).await?;
        Ok(out)
    }
}

#[track_caller]
fn assert_err<T: std::fmt::Debug>(res: Result<T, (String, String)>, code: &str, prefix: &str) {
    match res {
        Err((c, m)) => assert!(
            c == code && m.starts_with(prefix),
            "expected {code} {prefix:?}…, got {c} {m:?}"
        ),
        Ok(v) => panic!("expected {code}, got Ok({:.200})", format!("{v:?}")),
    }
}

#[tokio::test]
async fn files_write_asks_workspace_allows() {
    let f = Fixture::new().await;
    f.write("/workspace/a", b"x").await.unwrap();
    assert_err(
        f.write("/files/a", b"x").await,
        "permission_denied",
        "CapabilityRequired: fs:/files:write",
    );
    f.agent
        .grants()
        .set(GrantSpec {
            capability: Capability::Fs {
                mount: Mount::Files,
                op: FsOp::Write,
            },
            target: Target::Exact(Params::Fs {
                path: "/files/a".into(),
            }),
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .unwrap();
    f.write("/files/a", b"granted").await.unwrap();
    assert_eq!(f.read("/files/a").await.unwrap(), b"granted");
    // The grant is exact: a sibling still asks.
    assert_err(
        f.write("/files/b", b"x").await,
        "permission_denied",
        "CapabilityRequired: fs:/files:write",
    );
}

#[tokio::test]
async fn extensions_and_inbox_write_denied() {
    let f = Fixture::new().await;
    for path in ["/extensions/a", "/inbox/a"] {
        assert_err(
            f.write(path, b"x").await,
            "permission_denied",
            "CapabilityDenied",
        );
    }
    // Reading the inbox is allowed; the extensions mount is denied entirely.
    assert_err(f.read("/inbox/missing").await, "not_found", "");
    assert_err(
        f.read("/extensions/a").await,
        "permission_denied",
        "CapabilityDenied",
    );
}

#[tokio::test]
async fn awkward_paths() {
    let f = Fixture::new().await;
    for path in ["/files/../policy", "/../x", "relative", ""] {
        assert_err(f.read(path).await, "invalid", "");
    }
    // `/files//a/` is `/files/a`.
    std::fs::write(f.vfs_dir().join("files/a"), b"on disk").unwrap();
    assert_eq!(
        f.call("vfs_canonical", json!({"path": "/files//a/"}))
            .await
            .unwrap(),
        json!("/files/a")
    );
    assert_eq!(
        f.call("vfs_info", json!({"path": "/files/./x/../a"}))
            .await
            .unwrap()["path"],
        json!("/files/a")
    );
    assert_err(f.write("/workspace/a\0b", b"x").await, "invalid", "");
    let long = format!("/workspace/{}", "a".repeat(256));
    assert_err(f.write(&long, b"x").await, "invalid", "");
    let ok = format!("/workspace/{}", "a".repeat(255));
    f.write(&ok, b"x").await.unwrap();
    let too_long = format!("/workspace/{}", "a/".repeat(2100));
    assert_err(f.write(&too_long, b"x").await, "invalid", "");

    // Byte-exact names: NFC and NFD `é` are two files.
    f.write("/workspace/\u{e9}", b"nfc").await.unwrap();
    f.write("/workspace/e\u{301}", b"nfd").await.unwrap();
    assert_eq!(f.read("/workspace/\u{e9}").await.unwrap(), b"nfc");
    assert_eq!(f.read("/workspace/e\u{301}").await.unwrap(), b"nfd");
    let names = names(
        &f.call("vfs_list", json!({"path": "/workspace"}))
            .await
            .unwrap(),
    );
    assert!(names.contains(&"\u{e9}".to_string()), "{names:?}");
    assert!(names.contains(&"e\u{301}".to_string()), "{names:?}");

    // A symlink planted on disk is refused, wherever it is met.
    std::os::unix::fs::symlink("/etc", f.vfs_dir().join("files/out")).unwrap();
    assert_err(f.read("/files/out/passwd").await, "permission_denied", "");
    assert_err(
        f.call("vfs_info", json!({"path": "/files/out"})).await,
        "permission_denied",
        "",
    );
    std::os::unix::fs::symlink("/etc/passwd", f.vfs_dir().join("workspace/pw")).unwrap();
    assert_err(f.read("/workspace/pw").await, "permission_denied", "");
    assert_err(
        f.write("/workspace/pw", b"x").await,
        "permission_denied",
        "",
    );
    assert_err(
        f.call(
            "vfs_open_reader",
            json!({"path": "/workspace/pw", "noFollow": false}),
        )
        .await,
        "permission_denied",
        "",
    );
}

fn names(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn root_lists_mounts() {
    let f = Fixture::new().await;
    let list = f.call("vfs_list", json!({"path": "/"})).await.unwrap();
    let mut got: Vec<(String, String, String)> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["name"].as_str().unwrap().into(),
                e["path"].as_str().unwrap().into(),
                e["kind"].as_str().unwrap().into(),
            )
        })
        .collect();
    got.sort();
    let mut want: Vec<(String, String, String)> = ["extensions", "files", "inbox", "workspace"]
        .iter()
        .map(|m| (m.to_string(), format!("/{m}"), "directory".to_string()))
        .collect();
    want.sort();
    assert_eq!(got, want);
    assert_eq!(
        f.call("vfs_info", json!({"path": "/"})).await.unwrap()["kind"],
        json!("directory")
    );
    assert_eq!(
        f.call("vfs_exists", json!({"path": "/"})).await.unwrap(),
        json!(true)
    );
}

#[tokio::test]
async fn file_operations() {
    let f = Fixture::new().await;
    // Writes create parent directories; append extends.
    f.write("/workspace/d/e/f.txt", b"hello").await.unwrap();
    f.call(
        "vfs_write",
        json!({"path": "/workspace/d/e/f.txt", "data": encode_bytes(b" world"), "append": true}),
    )
    .await
    .unwrap();
    assert_eq!(
        f.read("/workspace/d/e/f.txt").await.unwrap(),
        b"hello world"
    );
    let info = f
        .call("vfs_info", json!({"path": "/workspace/d/e/f.txt"}))
        .await
        .unwrap();
    assert_eq!(info["name"], json!("f.txt"));
    assert_eq!(info["kind"], json!("file"));
    assert_eq!(info["size"], json!(11));
    assert!(info["mtimeMs"].as_f64().unwrap() > 0.0);
    assert_err(f.read("/workspace/d").await, "is_directory", "");
    assert_err(f.read("/workspace/nope").await, "not_found", "");
    assert_err(
        f.call("vfs_list", json!({"path": "/workspace/d/e/f.txt"}))
            .await,
        "not_directory",
        "",
    );

    // Truncate and flush.
    f.call(
        "vfs_truncate",
        json!({"path": "/workspace/d/e/f.txt", "size": 5}),
    )
    .await
    .unwrap();
    assert_eq!(f.read("/workspace/d/e/f.txt").await.unwrap(), b"hello");
    assert_err(
        f.call(
            "vfs_truncate",
            json!({"path": "/workspace/d/e/f.txt", "size": -1}),
        )
        .await,
        "invalid",
        "",
    );
    f.call("vfs_flush", json!({"path": "/workspace/d/e/f.txt"}))
        .await
        .unwrap();
    assert_err(
        f.call("vfs_flush", json!({"path": "/workspace/d"})).await,
        "is_directory",
        "",
    );

    // Exists, mkdir, remove.
    let exists = |p: &str| f.call("vfs_exists", json!({ "path": p }));
    assert_eq!(exists("/workspace/d").await.unwrap(), json!(true));
    assert_eq!(exists("/workspace/zz").await.unwrap(), json!(false));
    f.call(
        "vfs_mkdir",
        json!({"path": "/workspace/m/n", "recursive": true}),
    )
    .await
    .unwrap();
    f.call(
        "vfs_mkdir",
        json!({"path": "/workspace/m/n", "recursive": true}),
    )
    .await
    .unwrap();
    assert_err(
        f.call(
            "vfs_mkdir",
            json!({"path": "/workspace/p/q", "recursive": false}),
        )
        .await,
        "not_found",
        "",
    );
    // An existing directory with `recursive` needs only read: /files is readable.
    f.call("vfs_mkdir", json!({"path": "/files", "recursive": true}))
        .await
        .unwrap();
    assert_err(
        f.call(
            "vfs_mkdir",
            json!({"path": "/files/new", "recursive": true}),
        )
        .await,
        "permission_denied",
        "CapabilityRequired",
    );
    assert_err(
        f.call(
            "vfs_remove",
            json!({"path": "/workspace/d", "recursive": false, "force": false}),
        )
        .await,
        "is_directory",
        "",
    );
    f.call(
        "vfs_remove",
        json!({"path": "/workspace/d", "recursive": true, "force": false}),
    )
    .await
    .unwrap();
    assert_eq!(exists("/workspace/d").await.unwrap(), json!(false));
    assert_err(
        f.call(
            "vfs_remove",
            json!({"path": "/workspace/d", "recursive": false, "force": false}),
        )
        .await,
        "not_found",
        "",
    );
    f.call(
        "vfs_remove",
        json!({"path": "/workspace/d", "recursive": false, "force": true}),
    )
    .await
    .unwrap();
    // A mount root cannot be removed or renamed.
    assert_err(
        f.call(
            "vfs_remove",
            json!({"path": "/workspace", "recursive": true, "force": true}),
        )
        .await,
        "permission_denied",
        "",
    );
    assert!(f.vfs_dir().join("workspace").is_dir());

    // Rename needs write on both sides.
    f.write("/workspace/r", b"r").await.unwrap();
    assert_err(
        f.call(
            "vfs_rename",
            json!({"from": "/workspace/r", "to": "/files/r"}),
        )
        .await,
        "permission_denied",
        "CapabilityRequired: fs:/files:write",
    );
    f.call(
        "vfs_rename",
        json!({"from": "/workspace/r", "to": "/workspace/s"}),
    )
    .await
    .unwrap();
    assert_eq!(f.read("/workspace/s").await.unwrap(), b"r");

    // Temp files and directories land under /workspace/.tmp/.
    let file = f
        .call(
            "vfs_temp",
            json!({"kind": "file", "prefix": "p-", "suffix": ".txt"}),
        )
        .await
        .unwrap();
    let file = file.as_str().unwrap();
    assert!(
        file.starts_with("/workspace/.tmp/p-") && file.ends_with(".txt"),
        "{file}"
    );
    assert_eq!(f.read(file).await.unwrap(), b"");
    let dir = f
        .call("vfs_temp", json!({"kind": "dir", "prefix": "d-"}))
        .await
        .unwrap();
    let dir = dir.as_str().unwrap();
    assert!(dir.starts_with("/workspace/.tmp/d-"), "{dir}");
    assert_eq!(
        f.call("vfs_info", json!({ "path": dir })).await.unwrap()["kind"],
        json!("directory")
    );
    assert_err(
        f.call("vfs_temp", json!({"kind": "file", "prefix": "../x"}))
            .await,
        "invalid",
        "",
    );
}

#[tokio::test]
async fn vfs_handles_capped() {
    let f = Fixture::new().await;
    f.write("/workspace/a", b"abc").await.unwrap();
    let open = || {
        f.call(
            "vfs_open_reader",
            json!({"path": "/workspace/a", "noFollow": false}),
        )
    };
    let mut ids = Vec::new();
    for _ in 0..256 {
        ids.push(open().await.unwrap()["id"].clone());
    }
    assert_err(open().await, "invalid", "LimitExceeded");
    f.call("vfs_reader_close", json!({"id": ids[0]}))
        .await
        .unwrap();
    open().await.unwrap();
    assert_err(open().await, "invalid", "LimitExceeded");
}

#[tokio::test]
async fn reader_reads_ranges_and_refuses_misuse() {
    let f = Fixture::new().await;
    f.write("/workspace/data.txt", b"hello world")
        .await
        .unwrap();
    let id = f
        .call(
            "vfs_open_reader",
            json!({"path": "/workspace/data.txt", "noFollow": true}),
        )
        .await
        .unwrap()["id"]
        .clone();
    let read = |offset: Value, length: Value| {
        f.call(
            "vfs_reader_read",
            json!({"id": id, "offset": offset, "length": length}),
        )
    };
    let bytes = |v: Value| decode_bytes(&v).unwrap();
    assert_eq!(bytes(read(json!(0), json!(5)).await.unwrap()), b"hello");
    assert_eq!(bytes(read(json!(6), json!(100)).await.unwrap()), b"world");
    assert_eq!(bytes(read(json!(50), json!(1)).await.unwrap()), b"");
    assert_err(read(json!(-1), json!(1)).await, "invalid", "");
    assert_err(read(json!(0), json!(1.5)).await, "invalid", "");
    let info = f
        .call("vfs_reader_info", json!({ "id": id }))
        .await
        .unwrap();
    assert_eq!(info["name"], json!("data.txt"));
    assert_eq!(info["size"], json!(11));
    f.call("vfs_reader_close", json!({ "id": id }))
        .await
        .unwrap();
    f.call("vfs_reader_close", json!({ "id": id }))
        .await
        .unwrap();
    assert_err(read(json!(0), json!(1)).await, "invalid", "");
    assert_err(
        f.call("vfs_reader_info", json!({ "id": id })).await,
        "invalid",
        "",
    );
    // Directories and missing files are refused.
    let open = |p: &str| f.call("vfs_open_reader", json!({"path": p, "noFollow": false}));
    assert_err(open("/workspace").await, "is_directory", "");
    assert_err(open("/workspace/missing").await, "not_found", "");
}

#[tokio::test]
async fn reader_survives_rename() {
    let f = Fixture::new().await;
    f.write("/workspace/a", b"one").await.unwrap();
    let id = f
        .call(
            "vfs_open_reader",
            json!({"path": "/workspace/a", "noFollow": false}),
        )
        .await
        .unwrap()["id"]
        .clone();
    f.call(
        "vfs_rename",
        json!({"from": "/workspace/a", "to": "/workspace/b"}),
    )
    .await
    .unwrap();
    f.write("/workspace/a", b"two").await.unwrap();
    let got = f
        .call(
            "vfs_reader_read",
            json!({"id": id, "offset": 0, "length": 10}),
        )
        .await
        .unwrap();
    assert_eq!(decode_bytes(&got).unwrap(), b"one");
}

fn files_write_grant(target: Target, mode: Mode, scope: GrantScope) -> GrantSpec {
    GrantSpec {
        capability: Capability::Fs {
            mount: Mount::Files,
            op: FsOp::Write,
        },
        target,
        mode,
        scope,
    }
}

fn prefix(p: &str) -> Target {
    Target::FsPrefix(p.into())
}

/// A sparse `/workspace/big` of `size` bytes, made through the VFS.
async fn sparse(f: &Fixture, size: u64) {
    f.write("/workspace/big", b"").await.unwrap();
    f.call(
        "vfs_truncate",
        json!({"path": "/workspace/big", "size": size}),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn reader_read_is_capped_at_1_mib() {
    let f = Fixture::new().await;
    sparse(&f, 1 << 40).await;
    let id = f
        .call(
            "vfs_open_reader",
            json!({"path": "/workspace/big", "noFollow": false}),
        )
        .await
        .unwrap()["id"]
        .clone();
    let got = f
        .call(
            "vfs_reader_read",
            json!({"id": id, "offset": 0, "length": 1u64 << 40}),
        )
        .await
        .unwrap();
    assert_eq!(decode_bytes(&got).unwrap().len(), 1 << 20);
}

#[tokio::test]
async fn parent_rename_or_remove_cannot_bypass_grants_below() {
    let f = Fixture::new().await;
    let g = f.agent.grants();
    g.set(files_write_grant(
        prefix("/files/a"),
        Mode::Allow,
        GrantScope::Always,
    ))
    .unwrap();
    g.set(files_write_grant(
        prefix("/files/a/private"),
        Mode::Deny,
        GrantScope::Always,
    ))
    .unwrap();
    std::fs::create_dir_all(f.vfs_dir().join("files/a/private")).unwrap();
    std::fs::write(f.vfs_dir().join("files/a/private/secret"), b"s").unwrap();
    let rename = |from: &str, to: &str| f.call("vfs_rename", json!({"from": from, "to": to}));
    let remove = |p: &str| {
        f.call(
            "vfs_remove",
            json!({"path": p, "recursive": true, "force": false}),
        )
    };
    assert_err(
        rename("/files/a", "/workspace/a").await,
        "permission_denied",
        "CapabilityDenied: fs:/files:write /files/a",
    );
    assert_err(
        remove("/files/a").await,
        "permission_denied",
        "CapabilityDenied: fs:/files:write /files/a",
    );
    assert!(f.vfs_dir().join("files/a/private/secret").is_file());

    // An ask below gives CapabilityRequired.
    g.set(files_write_grant(
        prefix("/files/b"),
        Mode::Allow,
        GrantScope::Always,
    ))
    .unwrap();
    g.set(files_write_grant(
        prefix("/files/b/x"),
        Mode::Ask,
        GrantScope::Always,
    ))
    .unwrap();
    std::fs::create_dir_all(f.vfs_dir().join("files/b/x")).unwrap();
    assert_err(
        remove("/files/b").await,
        "permission_denied",
        "CapabilityRequired: fs:/files:write /files/b",
    );
    // A sibling grant with a shared name prefix is not below; files are unaffected.
    std::fs::create_dir_all(f.vfs_dir().join("files/a2")).unwrap();
    g.set(files_write_grant(
        prefix("/files/a2"),
        Mode::Allow,
        GrantScope::Always,
    ))
    .unwrap();
    rename("/files/a2", "/workspace/a2").await.unwrap();
    f.write("/files/a/f", b"x").await.unwrap();
    rename("/files/a/f", "/workspace/f").await.unwrap();
}

#[tokio::test]
async fn refused_calls_do_not_spend_once_grants() {
    let f = Fixture::new().await;
    f.agent
        .grants()
        .set(files_write_grant(
            Target::Any,
            Mode::Allow,
            GrantScope::Once,
        ))
        .unwrap();
    std::fs::write(f.vfs_dir().join("files/x"), b"x").unwrap();
    // The mount root is refused before anything is authorized.
    assert_err(
        f.call("vfs_rename", json!({"from": "/files/x", "to": "/files"}))
            .await,
        "permission_denied",
        "",
    );
    // `to` is authorized first, so an unwritable destination spends nothing.
    assert_err(
        f.call("vfs_rename", json!({"from": "/files/x", "to": "/inbox/x"}))
            .await,
        "permission_denied",
        "CapabilityDenied",
    );
    f.write("/files/y", b"y").await.unwrap();
    assert_err(
        f.write("/files/z", b"z").await,
        "permission_denied",
        "CapabilityRequired",
    );
}

/// `vfs_list_files` paths of `path`, as `<kind letter> <path>` lines.
async fn list_files(f: &Fixture, path: &str) -> Result<Vec<String>, (String, String)> {
    let v = f.call("vfs_list_files", json!({ "path": path })).await?;
    Ok(v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            format!(
                "{} {}",
                &e["kind"].as_str().unwrap()[..1],
                e["path"].as_str().unwrap()
            )
        })
        .collect())
}

#[tokio::test]
async fn list_files_git_rules_stop_at_the_mount_root() {
    let f = Fixture::new().await;
    f.write("/workspace/a.txt", b"").await.unwrap();
    // A work tree and ignore rules above the mount root, on the host: not part of the VFS.
    std::fs::create_dir_all(f.vfs_dir().join(".git")).unwrap();
    std::fs::write(f.vfs_dir().join(".gitignore"), "*.txt\n").unwrap();
    assert_eq!(list_files(&f, "/workspace").await.unwrap(), ["f a.txt"]);
    // The mount root itself is a work tree's root: its rules apply.
    f.write("/workspace/.git/HEAD", b"").await.unwrap();
    f.write("/workspace/.gitignore", b"*.txt\n").await.unwrap();
    assert_eq!(
        list_files(&f, "/workspace").await.unwrap(),
        ["f .gitignore"]
    );
}

#[tokio::test]
async fn list_files_needs_read_and_a_mount() {
    let f = Fixture::new().await;
    assert_err(list_files(&f, "/extensions").await, "permission_denied", "");
    assert_err(list_files(&f, "/").await, "not_supported", "");
    assert_eq!(
        list_files(&f, "/inbox").await.unwrap(),
        Vec::<String>::new()
    );
}

#[tokio::test]
async fn list_files_refuses_a_deny_grant_below() {
    let f = Fixture::new().await;
    std::fs::create_dir_all(f.vfs_dir().join("files/private")).unwrap();
    std::fs::write(f.vfs_dir().join("files/private/secret"), b"s").unwrap();
    std::fs::write(f.vfs_dir().join("files/open"), b"o").unwrap();
    assert_eq!(
        list_files(&f, "/files").await.unwrap(),
        ["f open", "d private", "f private/secret"]
    );
    f.agent
        .grants()
        .set(GrantSpec {
            capability: Capability::Fs {
                mount: Mount::Files,
                op: FsOp::Read,
            },
            target: prefix("/files/private"),
            mode: Mode::Deny,
            scope: GrantScope::Always,
        })
        .unwrap();
    assert_err(
        list_files(&f, "/files").await,
        "permission_denied",
        "CapabilityDenied",
    );
    assert_err(
        list_files(&f, "/files/private").await,
        "permission_denied",
        "",
    );
    assert_eq!(
        list_files(&f, "/workspace").await.unwrap(),
        Vec::<String>::new()
    );
}

/// Starts a watch over `targets` and returns its id.
async fn watch(f: &Fixture, targets: Value) -> Result<Value, (String, String)> {
    let v = f.call("vfs_watch", json!({ "targets": targets })).await?;
    assert_eq!(v["mode"], "polling");
    Ok(v["id"].clone())
}

/// `files` empty files in a new directory `dir` (on disk, under the VFS root).
fn tree(f: &Fixture, dir: &str, files: usize) {
    let d = f.vfs_dir().join(dir);
    std::fs::create_dir_all(&d).unwrap();
    for i in 0..files {
        std::fs::File::create(d.join(format!("f{i}"))).unwrap();
    }
}

#[tokio::test]
async fn watch_handles_capped() {
    let f = Fixture::new().await;
    f.write("/workspace/a", b"abc").await.unwrap();
    for _ in 0..250 {
        f.call(
            "vfs_open_reader",
            json!({"path": "/workspace/a", "noFollow": false}),
        )
        .await
        .unwrap();
    }
    let target = json!([{ "path": "/workspace/a" }]);
    let mut ids = Vec::new();
    for _ in 0..6 {
        ids.push(watch(&f, target.clone()).await.unwrap());
    }
    assert_err(watch(&f, target.clone()).await, "invalid", "LimitExceeded");
    // Stopping frees the slot; stopping twice is fine.
    for _ in 0..2 {
        f.call("vfs_watch_stop", json!({ "id": ids[0] }))
            .await
            .unwrap();
    }
    watch(&f, target.clone()).await.unwrap();
}

#[tokio::test]
async fn watch_entries_capped() {
    let f = Fixture::new().await;
    tree(&f, "workspace/one", 9_000);
    tree(&f, "workspace/two", 9_000);
    tree(&f, "workspace/three", 3_000);
    let rec = |p: &str| json!([{ "path": p, "recursive": true }]);
    let one = watch(&f, rec("/workspace/one")).await.unwrap();
    watch(&f, rec("/workspace/two")).await.unwrap();
    assert_err(
        watch(&f, rec("/workspace/three")).await,
        "invalid",
        "LimitExceeded",
    );
    tree(&f, "workspace/one/more", 2_500);
    let next = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        f.call("vfs_watch_next", json!({ "id": one })),
    )
    .await
    .expect("vfs_watch_next did not answer within 60 s")
    .unwrap();
    let changes = next["changes"].as_array().unwrap();
    let last = changes.last().unwrap();
    assert_eq!(last["kind"], "failed", "{next}");
    assert_eq!(last["error"]["code"], "invalid");
    assert!(
        last["error"]["message"]
            .as_str()
            .unwrap()
            .starts_with("LimitExceeded"),
        "{last}"
    );
    // The failed watch stopped and gave its entries back.
    assert_eq!(
        f.call("vfs_watch_next", json!({ "id": one }))
            .await
            .unwrap(),
        json!({ "stopped": true })
    );
    watch(&f, rec("/workspace/three")).await.unwrap();
}

#[tokio::test]
async fn watch_reports_changes_and_stops() {
    let f = Fixture::new().await;
    let id = watch(&f, json!([{ "path": "/workspace/d/x" }]))
        .await
        .unwrap();
    f.write("/workspace/d/x", b"1").await.unwrap();
    let next = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        f.call("vfs_watch_next", json!({ "id": id })),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        next,
        json!({"changes": [{"kind": "paths", "paths": ["/workspace/d/x"]}]})
    );
    // A pending `vfs_watch_next` answers `stopped` once the watch is stopped.
    let pending = f.call("vfs_watch_next", json!({ "id": id }));
    let stop = async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        f.call("vfs_watch_stop", json!({ "id": id })).await.unwrap();
    };
    let (next, ()) = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        tokio::join!(pending, stop)
    })
    .await
    .unwrap();
    assert_eq!(next.unwrap(), json!({ "stopped": true }));
}

#[tokio::test]
async fn watch_needs_read() {
    let f = Fixture::new().await;
    std::fs::create_dir_all(f.vfs_dir().join("files/private")).unwrap();
    watch(&f, json!([{ "path": "/files", "recursive": true }]))
        .await
        .unwrap();
    let read_grant = |target| GrantSpec {
        capability: Capability::Fs {
            mount: Mount::Files,
            op: FsOp::Read,
        },
        target,
        mode: Mode::Deny,
        scope: GrantScope::Always,
    };
    // A deny grant below the watched directory refuses it (a watch reads the whole tree).
    f.agent
        .grants()
        .set(read_grant(prefix("/files/private")))
        .unwrap();
    assert_err(
        watch(&f, json!([{ "path": "/files" }])).await,
        "permission_denied",
        "CapabilityDenied",
    );
    watch(&f, json!([{ "path": "/workspace" }])).await.unwrap();
    f.agent.grants().set(read_grant(Target::Any)).unwrap();
    assert_err(
        watch(&f, json!([{ "path": "/files" }])).await,
        "permission_denied",
        "CapabilityDenied",
    );
    // One refused target refuses the whole watch.
    assert_err(
        watch(
            &f,
            json!([{ "path": "/workspace" }, { "path": "/files/x" }]),
        )
        .await,
        "permission_denied",
        "CapabilityDenied",
    );
}

/// The next `vfs_watch_next` answer of watch `id`.
async fn watch_next(f: &Fixture, id: &Value) -> Value {
    tokio::time::timeout(
        std::time::Duration::from_secs(60),
        f.call("vfs_watch_next", json!({ "id": id })),
    )
    .await
    .expect("vfs_watch_next did not answer within 60 s")
    .unwrap()
}

/// The `failed` change of `next`, as `(code, message)`.
#[track_caller]
fn failed_change(next: &Value) -> (String, String) {
    let changes = next["changes"].as_array().expect("changes");
    let last = changes.last().unwrap();
    assert_eq!(last["kind"], "failed", "{next}");
    (
        last["error"]["code"].as_str().unwrap().to_string(),
        last["error"]["message"].as_str().unwrap().to_string(),
    )
}

/// Audit rows of `kind` for `capability` in the agent's `policy.db`.
fn audit_count(f: &Fixture, kind: &str, capability: &str) -> usize {
    let c = rusqlite::Connection::open_with_flags(
        f.dir.path().join("policy/policy.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    c.query_row(
        "SELECT count(*) FROM audit WHERE kind = ?1 AND json_extract(detail_json, '$.capability') = ?2",
        [kind, capability],
        |r| r.get::<_, i64>(0),
    )
    .unwrap() as usize
}

fn read_grant(mount: Mount, target: Target, mode: Mode, scope: GrantScope) -> GrantSpec {
    GrantSpec {
        capability: Capability::Fs {
            mount,
            op: FsOp::Read,
        },
        target,
        mode,
        scope,
    }
}

/// Ruling W2: every poll checks the targets again, consuming nothing.
#[tokio::test]
async fn watch_stops_after_a_later_deny() {
    let f = Fixture::new().await;
    std::fs::create_dir_all(f.vfs_dir().join("files/d/private")).unwrap();
    let below = watch(&f, json!([{ "path": "/files/d", "recursive": true }]))
        .await
        .unwrap();
    let direct = watch(&f, json!([{ "path": "/files/e" }])).await.unwrap();

    // Unrelated grant changes leave both watches running.
    for g in [
        read_grant(
            Mount::Workspace,
            Target::Any,
            Mode::Deny,
            GrantScope::Always,
        ),
        read_grant(
            Mount::Files,
            prefix("/files/other"),
            Mode::Deny,
            GrantScope::Always,
        ),
        files_write_grant(Target::Any, Mode::Allow, GrantScope::Always),
    ] {
        f.agent.grants().set(g).unwrap();
    }
    std::fs::write(f.vfs_dir().join("files/d/x"), b"x").unwrap();
    assert_eq!(
        watch_next(&f, &below).await,
        json!({"changes": [{"kind": "paths", "paths": ["/files/d/x"]}]})
    );
    std::fs::write(f.vfs_dir().join("files/e"), b"e").unwrap();
    assert_eq!(
        watch_next(&f, &direct).await,
        json!({"changes": [{"kind": "paths", "paths": ["/files/e"]}]})
    );

    // A deny below a watched directory stops its watch.
    f.agent
        .grants()
        .set(read_grant(
            Mount::Files,
            prefix("/files/d/private"),
            Mode::Deny,
            GrantScope::Always,
        ))
        .unwrap();
    let (code, message) = failed_change(&watch_next(&f, &below).await);
    assert_eq!(code, "permission_denied");
    assert!(message.starts_with("CapabilityDenied"), "{message}");
    assert_eq!(watch_next(&f, &below).await, json!({ "stopped": true }));

    // A deny of the target itself stops its watch, audited once.
    let before = audit_count(&f, "CapabilityDenied", "fs:/files:read");
    f.agent
        .grants()
        .set(read_grant(
            Mount::Files,
            Target::Exact(Params::Fs {
                path: "/files/e".into(),
            }),
            Mode::Deny,
            GrantScope::Always,
        ))
        .unwrap();
    let (code, message) = failed_change(&watch_next(&f, &direct).await);
    assert_eq!(code, "permission_denied");
    assert!(message.starts_with("CapabilityDenied"), "{message}");
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert_eq!(
        audit_count(&f, "CapabilityDenied", "fs:/files:read"),
        before + 1
    );
}

/// A `Once` grant allows one read: the first snapshot. The watch ends on its first poll.
#[tokio::test]
async fn watch_under_a_once_grant_ends_on_its_first_poll() {
    let f = Fixture::new().await;
    for (target, mode, scope) in [
        (Target::Any, Mode::Ask, GrantScope::Always),
        (prefix("/files/w"), Mode::Allow, GrantScope::Once),
    ] {
        f.agent
            .grants()
            .set(read_grant(Mount::Files, target, mode, scope))
            .unwrap();
    }
    let id = watch(&f, json!([{ "path": "/files/w" }])).await.unwrap();
    let (code, message) = failed_change(&watch_next(&f, &id).await);
    assert_eq!(code, "permission_denied");
    assert!(message.starts_with("CapabilityRequired"), "{message}");
    // The grant is spent.
    assert_err(
        watch(&f, json!([{ "path": "/files/w" }])).await,
        "permission_denied",
        "CapabilityRequired",
    );
}
