//! The VFS: mounts, path rules, file operations and fs grants (Phase 1a Task 9, spec §7.4).

use crate::common;

use std::fs::File;
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::{end_task, lease, test_config};
use pidroid_core::agent::{Agent, AgentConfig};
use pidroid_core::boundary::Bufs;
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{self, Match, Verb};
use pidroid_core::broker::{ApprovalAnswer, GrantScope, GrantSpec, PendingApproval};
use pidroid_core::disk_space::{DiskSpace, Space, RESERVE_BYTES};
use pidroid_core::runtime::{Message, MAX_CALL_BYTES};
use pidroid_core::vfs::{DirSharedFs, FsError, Prepared, SharedEntry, SharedFs, SharedStat};
use serde_json::{json, Value};

/// No request reaches it; these agents never make a model call.
const NO_SERVER: &str = "http://127.0.0.1:9";

struct Fixture {
    dir: tempfile::TempDir,
    agent: Agent,
}

impl Fixture {
    async fn new() -> Self {
        Self::with_polling(false).await
    }

    /// A fixture whose watches poll (`debug_watch_polling`) instead of using OS events.
    async fn with_polling(polling: bool) -> Self {
        Self::with_config(|cfg| cfg.debug_watch_polling = polling).await
    }

    /// A fixture whose config `edit` adjusts first.
    async fn with_config(edit: impl FnOnce(&mut AgentConfig)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = test_config(dir.path(), NO_SERVER);
        edit(&mut cfg);
        let agent = Agent::start(cfg).await.unwrap();
        // The `skills` built-in watches `/files/skills` from boot (plan 2d Task 3), which holds one VFS handle; it
        // pushes Settings' list once its watch is up, so after this the handle counts below are settled.
        let mut rx = agent.skills().watch();
        tokio::time::timeout(
            std::time::Duration::from_secs(30),
            rx.wait_for(|l| !l.is_empty()),
        )
        .await
        .expect("the skills built-in's first scan")
        .unwrap();
        Self { dir, agent }
    }

    /// The on-disk directory of the VFS root.
    fn vfs_dir(&self) -> PathBuf {
        self.dir.path().join("vfs")
    }

    /// Calls `name` and returns Durable's `Result` shape: `Ok(value)` or `Err((code, message))`.
    async fn call(&self, name: &str, args: Value) -> Result<Value, (String, String)> {
        let (v, bufs) = self.call_bufs(name, args, Vec::new()).await?;
        assert!(bufs.is_empty(), "{name}: unexpected buffers");
        Ok(v)
    }

    /// [`Fixture::call`] with `bufs` attached; also returns the reply's buffers.
    async fn call_bufs(
        &self,
        name: &str,
        args: Value,
        bufs: Vec<Vec<u8>>,
    ) -> Result<(Value, Vec<Vec<u8>>), (String, String)> {
        let out = self
            .agent
            .debug_host_call(
                name,
                Message {
                    json: args.to_string(),
                    bufs,
                },
            )
            .await
            .unwrap_or_else(|e| panic!("{name} rejected: {e}"));
        let v: Value = serde_json::from_str(&out.json).unwrap();
        if v["ok"] == json!(true) {
            Ok((v["value"].clone(), out.bufs))
        } else {
            let e = &v["error"];
            Err((
                e["code"].as_str().unwrap().to_string(),
                e["message"].as_str().unwrap().to_string(),
            ))
        }
    }

    async fn write(&self, path: &str, data: &[u8]) -> Result<Value, (String, String)> {
        self.write_with(path, data, false).await
    }

    async fn write_with(
        &self,
        path: &str,
        data: &[u8],
        append: bool,
    ) -> Result<Value, (String, String)> {
        let args = json!({"path": path, "data": {"$buf": 0}, "append": append});
        Ok(self
            .call_bufs("vfs_write", args, vec![data.to_vec()])
            .await?
            .0)
    }

    /// One `vfs_reader_read`: the bytes of its one attached buffer.
    async fn reader_read(
        &self,
        id: &Value,
        offset: Value,
        length: Value,
    ) -> Result<Vec<u8>, (String, String)> {
        let args = json!({"id": id, "offset": offset, "length": length});
        let (v, bufs) = self.call_bufs("vfs_reader_read", args, Vec::new()).await?;
        Ok(Bufs::new(bufs).take(&v).expect("one attached buffer"))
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
                .reader_read(&id, json!(out.len()), json!(1 << 20))
                .await?;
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
        "CapabilityRequired: write /fs/files",
    );
    f.agent
        .grants()
        .set(GrantSpec {
            matching: Match::Exact,
            ..fs_grant(Verb::Write, "/files/a", Mode::Allow, GrantScope::Always)
        })
        .unwrap();
    f.write("/files/a", b"granted").await.unwrap();
    assert_eq!(f.read("/files/a").await.unwrap(), b"granted");
    // The grant is exact: a sibling still asks.
    assert_err(
        f.write("/files/b", b"x").await,
        "permission_denied",
        "CapabilityRequired: write /fs/files",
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
    // Reading both is allowed (plan 2d Task 7: the agent reads installed extensions).
    assert_err(f.read("/inbox/missing").await, "not_found", "");
    assert_err(f.read("/extensions/a").await, "not_found", "");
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
    let mut want: Vec<(String, String, String)> =
        ["extensions", "files", "inbox", "resources", "workspace"]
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
    f.write_with("/workspace/d/e/f.txt", b" world", true)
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

    // Directory flush: only a real directory.
    f.call("vfs_flush_dir", json!({"path": "/workspace/d"}))
        .await
        .unwrap();
    assert_err(
        f.call("vfs_flush_dir", json!({"path": "/workspace/d/e/f.txt"}))
            .await,
        "not_directory",
        "",
    );
    assert_err(
        f.call("vfs_flush_dir", json!({"path": "/workspace/nope"}))
            .await,
        "not_found",
        "",
    );
    std::os::unix::fs::symlink(
        f.vfs_dir().join("workspace/d"),
        f.vfs_dir().join("workspace/dl"),
    )
    .unwrap();
    assert_err(
        f.call("vfs_flush_dir", json!({"path": "/workspace/dl"}))
            .await,
        "permission_denied",
        "",
    );
    let ext_flush = f.call("vfs_flush", json!({"path": "/extensions"})).await;
    let ext_flush_dir = f
        .call("vfs_flush_dir", json!({"path": "/extensions"}))
        .await;
    assert!(ext_flush.is_err(), "{ext_flush:?}");
    assert_eq!(
        ext_flush.as_ref().err().map(|e| e.0.clone()),
        ext_flush_dir.as_ref().err().map(|e| e.0.clone()),
        "{ext_flush:?} vs {ext_flush_dir:?}"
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
        "CapabilityRequired: write /fs/files",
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
    // 256 handles, less the standing watches of the `skills` and `prompt-templates` built-ins
    // (both primed at boot: `harness-adapter.ts` `primeSkills`, `primeTemplates`).
    for _ in 0..254 {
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
    let read = |offset: Value, length: Value| f.reader_read(&id, offset, length);
    assert_eq!(read(json!(0), json!(5)).await.unwrap(), b"hello");
    assert_eq!(read(json!(6), json!(100)).await.unwrap(), b"world");
    assert_eq!(read(json!(50), json!(1)).await.unwrap(), b"");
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
    let got = f.reader_read(&id, json!(0), json!(10)).await.unwrap();
    assert_eq!(got, b"one");
}

/// A grant of `verb` on VFS path `vfs` and below.
fn fs_grant(verb: Verb, vfs: &str, mode: Mode, scope: GrantScope) -> GrantSpec {
    common::spec(verb, path::fs(vfs).unwrap(), mode, scope)
}

fn files_write_grant(vfs: &str, mode: Mode, scope: GrantScope) -> GrantSpec {
    fs_grant(Verb::Write, vfs, mode, scope)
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
async fn reader_read_is_capped_at_call_bytes() {
    let f = Fixture::new().await;
    sparse(&f, 40 << 20).await;
    let id = f
        .call(
            "vfs_open_reader",
            json!({"path": "/workspace/big", "noFollow": false}),
        )
        .await
        .unwrap()["id"]
        .clone();
    let got = f.reader_read(&id, json!(0), json!(40 << 20)).await.unwrap();
    assert_eq!(got.len(), MAX_CALL_BYTES);
    assert!(got.iter().all(|b| *b == 0));
    // A huge request is clamped too, not allocated.
    let got = f
        .reader_read(&id, json!(0), json!(1u64 << 40))
        .await
        .unwrap();
    assert_eq!(got.len(), MAX_CALL_BYTES);
}

#[tokio::test]
async fn folder_grant_covers_rename_and_remove() {
    let f = Fixture::new().await;
    f.agent
        .grants()
        .set(files_write_grant(
            "/files/proj",
            Mode::Allow,
            GrantScope::Always,
        ))
        .unwrap();
    std::fs::create_dir_all(f.vfs_dir().join("files/proj/d/sub")).unwrap();
    std::fs::write(f.vfs_dir().join("files/proj/d/a"), b"a").unwrap();
    std::fs::write(f.vfs_dir().join("files/proj/d/sub/b"), b"b").unwrap();
    f.call(
        "vfs_rename",
        json!({"from": "/files/proj/d", "to": "/files/proj/e"}),
    )
    .await
    .unwrap();
    assert!(f.vfs_dir().join("files/proj/e/sub/b").is_file());
    f.call(
        "vfs_remove",
        json!({"path": "/files/proj/e", "recursive": true, "force": false}),
    )
    .await
    .unwrap();
    assert!(!f.vfs_dir().join("files/proj/e").exists());
}

/// `vfs_move` moves files and folders, creating the destination's missing parent folders.
#[tokio::test]
async fn move_moves_files_and_folders() {
    let f = Fixture::new().await;
    f.write("/workspace/a", b"a").await.unwrap();
    f.write("/workspace/d/sub/b", b"b").await.unwrap();
    let mv = |from: &str, to: &str| f.call("vfs_move", json!({"from": from, "to": to}));
    mv("/workspace/a", "/workspace/new/deeper/a").await.unwrap();
    mv("/workspace/d", "/workspace/e").await.unwrap();
    let ws = f.vfs_dir().join("workspace");
    assert_eq!(std::fs::read(ws.join("new/deeper/a")).unwrap(), b"a");
    assert_eq!(std::fs::read(ws.join("e/sub/b")).unwrap(), b"b");
    assert!(!ws.join("a").exists() && !ws.join("d").exists());
}

/// A move never replaces what is at the destination, and a failed one leaves both paths, and the
/// folder tree, as they were.
#[tokio::test]
async fn move_never_overwrites() {
    let f = Fixture::new().await;
    f.write("/workspace/a", b"a").await.unwrap();
    f.write("/workspace/b", b"b").await.unwrap();
    f.write("/workspace/d/x", b"x").await.unwrap();
    let ws = f.vfs_dir().join("workspace");
    std::fs::create_dir(ws.join("empty")).unwrap();
    let mv = |from: &str, to: &str| f.call("vfs_move", json!({"from": from, "to": to}));
    for (from, to) in [
        ("/workspace/a", "/workspace/b"),
        ("/workspace/a", "/workspace/a"),
        ("/workspace/a", "/workspace/d"),
        ("/workspace/d", "/workspace/empty"),
    ] {
        assert_err(
            mv(from, to).await,
            "invalid",
            &format!("{to}: already exists"),
        );
    }
    assert_eq!(std::fs::read(ws.join("a")).unwrap(), b"a");
    assert_eq!(std::fs::read(ws.join("b")).unwrap(), b"b");
    assert!(ws.join("d/x").is_file() && ws.join("empty").is_dir());
    assert_err(
        mv("/workspace/missing", "/workspace/n/m").await,
        "not_found",
        "",
    );
    assert!(!ws.join("n").exists());
    assert_err(
        mv("/workspace/d", "/workspace/d/inner/d").await,
        "invalid",
        "/workspace/d: a folder cannot be moved into itself",
    );
    assert!(!ws.join("d/inner").exists());
}

/// Mount roots and moves between mounts are refused before any card or grant counts.
#[tokio::test]
async fn move_stays_inside_one_mount() {
    let f = Fixture::new().await;
    f.write("/workspace/a", b"a").await.unwrap();
    let mv = |from: &str, to: &str| f.call("vfs_move", json!({"from": from, "to": to}));
    assert_err(
        mv("/workspace/a", "/files/a").await,
        "permission_denied",
        "/workspace/a: cannot be moved to another top-level folder (/files)",
    );
    for (from, to) in [("/workspace", "/workspace/x"), ("/workspace/a", "/files")] {
        assert_err(mv(from, to).await, "permission_denied", "");
    }
    assert!(f.vfs_dir().join("workspace/a").is_file());
}

/// A move writes both paths: it needs `write` on each.
#[tokio::test]
async fn move_needs_write_on_both_paths() {
    let f = Fixture::new().await;
    let files = f.vfs_dir().join("files");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("a"), b"a").unwrap();
    let mv = || f.call("vfs_move", json!({"from": "/files/a", "to": "/files/b"}));
    for granted in ["/files/a", "/files/b"] {
        let id = f
            .agent
            .grants()
            .set(GrantSpec {
                matching: Match::Exact,
                ..fs_grant(Verb::Write, granted, Mode::Allow, GrantScope::Always)
            })
            .unwrap();
        assert_err(mv().await, "permission_denied", "CapabilityRequired");
        f.agent.grants().revoke(id).unwrap();
    }
    assert!(files.join("a").is_file() && !files.join("b").exists());
    assert_err(
        f.call(
            "vfs_move",
            json!({"from": "/extensions/a", "to": "/extensions/b"}),
        )
        .await,
        "permission_denied",
        "CapabilityDenied",
    );
}

/// Permission to write a folder's own path is not permission to take away what is in it: a
/// recursive remove and a folder move need `write` on `<folder>/`, which a grant below the
/// folder covers and an exact grant on it does not.
#[tokio::test]
async fn an_exact_folder_grant_does_not_cover_its_contents() {
    let f = Fixture::new().await;
    let proj = f.vfs_dir().join("files/proj");
    std::fs::create_dir_all(proj.join("d")).unwrap();
    std::fs::write(proj.join("d/a"), b"a").unwrap();
    for path in ["/files/proj/d", "/files/proj/e"] {
        f.agent
            .grants()
            .set(GrantSpec {
                matching: Match::Exact,
                ..fs_grant(Verb::Write, path, Mode::Allow, GrantScope::Always)
            })
            .unwrap();
    }
    let remove = || {
        f.call(
            "vfs_remove",
            json!({"path": "/files/proj/d", "recursive": true}),
        )
    };
    let mv = || {
        f.call(
            "vfs_move",
            json!({"from": "/files/proj/d", "to": "/files/proj/e"}),
        )
    };
    let refused = "CapabilityRequired: write /fs/files";
    assert_err(remove().await, "permission_denied", refused);
    assert_err(mv().await, "permission_denied", refused);
    // `vfs_rename` takes the contents along too, also out to a folder that is written freely.
    for to in ["/files/proj/e", "/workspace/d"] {
        let args = json!({"from": "/files/proj/d", "to": to});
        assert_err(
            f.call("vfs_rename", args).await,
            "permission_denied",
            refused,
        );
    }
    assert!(proj.join("d/a").is_file());
    f.agent
        .grants()
        .set(GrantSpec {
            matching: Match::Exact,
            ..common::spec(
                Verb::Write,
                path::fs_contents("/files/proj/d").unwrap(),
                Mode::Allow,
                GrantScope::Always,
            )
        })
        .unwrap();
    mv().await.unwrap();
    assert!(proj.join("e/a").is_file());
}

/// `*` is an ordinary file name: permission to write that file is not permission for the
/// folder's contents.
#[tokio::test]
async fn a_file_named_star_is_a_file() {
    let f = Fixture::new().await;
    let proj = f.vfs_dir().join("files/proj");
    std::fs::create_dir_all(proj.join("d")).unwrap();
    f.agent
        .grants()
        .set(GrantSpec {
            matching: Match::Exact,
            ..fs_grant(
                Verb::Write,
                "/files/proj/d/*",
                Mode::Allow,
                GrantScope::Always,
            )
        })
        .unwrap();
    f.write("/files/proj/d/*", b"x").await.unwrap();
    assert_err(
        f.call(
            "vfs_remove",
            json!({"path": "/files/proj/d", "recursive": true}),
        )
        .await,
        "permission_denied",
        "CapabilityRequired",
    );
    assert!(proj.join("d/*").is_file());
}

/// A move onto itself, and one through a file, are refused as what they are.
#[tokio::test]
async fn move_names_what_is_wrong() {
    let f = Fixture::new().await;
    f.write("/workspace/a", b"a").await.unwrap();
    f.write("/workspace/b", b"b").await.unwrap();
    let mv = |from: &str, to: &str| f.call("vfs_move", json!({"from": from, "to": to}));
    assert_err(
        mv("/workspace/a", "/workspace/./a").await,
        "invalid",
        "/workspace/a: already exists",
    );
    assert_err(
        mv("/workspace/a", "/workspace/b/c").await,
        "not_directory",
        "",
    );
}

/// A lease covers the host calls that name its tool call, and only those (ruling O9).
#[tokio::test]
async fn lease_needs_its_call() {
    let f = Fixture::new().await;
    let k = lease(
        &f.agent,
        "t1",
        json!({"verb": "write", "path": "/fs/files/y"}),
    )
    .await;
    for data in [b"1", b"2"] {
        let args = json!({"path": "/files/y", "data": {"$buf": 0}, "append": true, "call": k});
        f.call_bufs("vfs_write", args, vec![data.to_vec()])
            .await
            .unwrap();
    }
    assert_eq!(std::fs::read(f.vfs_dir().join("files/y")).unwrap(), b"12");
    assert_err(
        f.write("/files/y", b"y").await,
        "permission_denied",
        "CapabilityRequired",
    );
    // Neither another call nor the task id itself names this call.
    for call in ["t2", "t1"] {
        let args = json!({"path": "/files/y", "data": {"$buf": 0}, "call": call});
        assert_err(
            f.call_bufs("vfs_write", args, vec![b"y".to_vec()]).await,
            "permission_denied",
            "CapabilityRequired",
        );
    }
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
    // The conversation boot made has its own folder there too.
    let listed = list_files(&f, "/workspace").await.unwrap();
    assert!(listed.contains(&"f a.txt".into()), "{listed:?}");
    // The mount root itself is a work tree's root: its rules apply.
    f.write("/workspace/.git/HEAD", b"").await.unwrap();
    f.write("/workspace/.gitignore", b"*.txt\n").await.unwrap();
    let listed = list_files(&f, "/workspace").await.unwrap();
    assert!(listed.contains(&"f .gitignore".into()), "{listed:?}");
    assert!(!listed.contains(&"f a.txt".into()), "{listed:?}");
}

#[tokio::test]
async fn list_files_needs_read_and_a_mount() {
    let f = Fixture::new().await;
    f.agent
        .grants()
        .set(GrantSpec {
            verb: pidroid_core::broker::path::Verb::Read,
            path: pidroid_core::broker::path::parse("/fs/files").unwrap(),
            matching: pidroid_core::broker::path::Match::Prefix,
            mode: Mode::Deny,
            scope: GrantScope::Always,
            conversation: None,
            label: None,
        })
        .unwrap();
    assert_err(list_files(&f, "/files").await, "permission_denied", "");
    assert_err(list_files(&f, "/").await, "not_supported", "");
    assert_eq!(
        list_files(&f, "/inbox").await.unwrap(),
        Vec::<String>::new()
    );
}

/// Starts a watch over `targets` and returns its id; it must use OS events (`native`).
async fn watch(f: &Fixture, targets: Value) -> Result<Value, (String, String)> {
    let v = f.call("vfs_watch", json!({ "targets": targets })).await?;
    assert_eq!(v["mode"], "native");
    Ok(v["id"].clone())
}

/// Watches `/workspace/d` (recursive) in `f`, expecting `mode`, and checks that a file created
/// with `std::fs` in a new subdirectory is reported within 2 s.
async fn reports_a_new_file(f: &Fixture, mode: &str) {
    std::fs::create_dir_all(f.vfs_dir().join("workspace/d")).unwrap();
    let v = f
        .call(
            "vfs_watch",
            json!({ "targets": [{ "path": "/workspace/d", "recursive": true }] }),
        )
        .await
        .unwrap();
    assert_eq!(v["mode"], mode, "{v}");
    let next = f.call("vfs_watch_next", json!({ "id": v["id"] }));
    let write = async {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        std::fs::create_dir(f.vfs_dir().join("workspace/d/e")).unwrap();
        std::fs::write(f.vfs_dir().join("workspace/d/e/f.txt"), b"f").unwrap();
    };
    let (next, ()) = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        tokio::join!(next, write)
    })
    .await
    .expect("the change was not reported within 2 s");
    let next = next.unwrap();
    let paths = next["changes"][0]["paths"].as_array().expect("paths");
    assert!(
        paths
            .iter()
            .any(|p| ["/workspace/d/e", "/workspace/d/e/f.txt"].contains(&p.as_str().unwrap())),
        "{next}"
    );
}

#[tokio::test]
async fn watch_mode_polling_fallback() {
    reports_a_new_file(&Fixture::with_polling(true).await, "polling").await;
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
    // 250 of the 256 handles in all, the standing watches of the `skills` and `prompt-templates`
    // built-ins among them.
    for _ in 0..248 {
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

/// One boot for three independent watch rules: native mode reports a new file, a change is reported and a stop answers `stopped`, and a watch needs read access.
#[tokio::test]
async fn watch_changes_and_read_gate() {
    let f = Fixture::new().await;
    eprintln!("case: native mode reports a new file");
    reports_a_new_file(&f, "native").await;
    eprintln!("case: a change is reported, then stop answers stopped");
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
    eprintln!("case: a watch needs read access (one refused target refuses the watch)");
    watch(&f, json!([{ "path": "/files", "recursive": true }]))
        .await
        .unwrap();
    let read_grant = |vfs| fs_grant(Verb::Read, vfs, Mode::Deny, GrantScope::Always);
    watch(&f, json!([{ "path": "/workspace" }])).await.unwrap();
    f.agent.grants().set(read_grant("/files")).unwrap();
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

/// Audit rows of `kind` for a request `<verb> <path>` starting with `request` in the agent's
/// `policy.db`.
fn audit_count(f: &Fixture, kind: &str, request: &str) -> usize {
    let c = rusqlite::Connection::open_with_flags(
        f.dir.path().join("policy/policy.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    c.query_row(
        "SELECT count(*) FROM audit WHERE kind = ?1 AND json_extract(detail_json, '$.verb') || ' ' \
         || json_extract(detail_json, '$.path') LIKE ?2 || '%'",
        [kind, request],
        |r| r.get::<_, i64>(0),
    )
    .unwrap() as usize
}

fn read_grant(vfs: &str, mode: Mode, scope: GrantScope) -> GrantSpec {
    fs_grant(Verb::Read, vfs, mode, scope)
}

/// Ruling W2: every poll checks the targets again, consuming nothing.
#[tokio::test]
async fn watch_stops_after_a_later_deny() {
    let f = Fixture::new().await;
    std::fs::create_dir_all(f.vfs_dir().join("files/d")).unwrap();
    let id = watch(&f, json!([{ "path": "/files/d", "recursive": true }]))
        .await
        .unwrap();

    // Unrelated grant changes leave the watch running.
    for g in [
        read_grant("/workspace", Mode::Deny, GrantScope::Always),
        read_grant("/files/other", Mode::Allow, GrantScope::Always),
        files_write_grant("/files", Mode::Deny, GrantScope::Always),
    ] {
        f.agent.grants().set(g).unwrap();
    }
    std::fs::write(f.vfs_dir().join("files/d/x"), b"x").unwrap();
    assert_eq!(
        watch_next(&f, &id).await,
        json!({"changes": [{"kind": "paths", "paths": ["/files/d/x"]}]})
    );

    // A capability-wide deny stops it, audited once.
    let before = audit_count(&f, "CapabilityDenied", "read /fs/files");
    f.agent
        .grants()
        .set(read_grant("/files", Mode::Deny, GrantScope::Always))
        .unwrap();
    std::fs::write(f.vfs_dir().join("files/d/y"), b"y").unwrap();
    let (code, message) = failed_change(&watch_next(&f, &id).await);
    assert_eq!(code, "permission_denied");
    assert!(message.starts_with("CapabilityDenied"), "{message}");
    assert_eq!(watch_next(&f, &id).await, json!({ "stopped": true }));
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert_eq!(
        audit_count(&f, "CapabilityDenied", "read /fs/files"),
        before + 1
    );
}

/// A watch started under a lease reports changes until its tool call ends (ruling O9).
#[tokio::test]
async fn watch_under_a_lease_ends_with_its_tool_call() {
    let f = Fixture::new().await;
    f.agent
        .grants()
        .set(read_grant("/files", Mode::Ask, GrantScope::Always))
        .unwrap();
    let k = lease(
        &f.agent,
        "t1",
        json!({"verb": "read", "path": "/fs/files/w"}),
    )
    .await;
    let targets = json!([{ "path": "/files/w" }]);
    assert_err(
        watch(&f, targets.clone()).await,
        "permission_denied",
        "CapabilityRequired",
    );
    let v = f
        .call("vfs_watch", json!({ "targets": targets, "call": k }))
        .await
        .unwrap();
    let id = v["id"].clone();
    std::fs::write(f.vfs_dir().join("files/w"), b"w").unwrap();
    let next = watch_next(&f, &id).await;
    assert_eq!(next["changes"][0]["kind"], "paths", "{next}");
    end_task(&f.agent, "t1").await;
    std::fs::write(f.vfs_dir().join("files/w"), b"ww").unwrap();
    let (code, message) = failed_change(&watch_next(&f, &id).await);
    assert_eq!(code, "permission_denied");
    assert!(message.starts_with("CapabilityRequired"), "{message}");
}

/// Only `vfs_write` takes a buffer; the JSON-only ops refuse a request carrying one (fix round 1,
/// Minor 4).
#[tokio::test]
async fn json_ops_refuse_buffers() {
    let f = Fixture::new().await;
    for name in ["vfs_info", "vfs_mkdir", "vfs_reader_read", "vfs_watch_next"] {
        let err = f
            .agent
            .debug_host_call(
                name,
                Message {
                    json: json!({"path": "/workspace/x", "id": 1, "offset": 0, "length": 1})
                        .to_string(),
                    bufs: vec![vec![1]],
                },
            )
            .await
            .unwrap_err();
        assert!(err.starts_with("BadHandle:"), "{name}: {err}");
    }
}

// ---- The storage reserve ----

/// How the message of a write that found storage full ends.
const STORAGE_FULL: &str = "your phone's storage is full";

/// A free-space answer a test can change, in place of the file system's.
#[derive(Clone)]
struct Free(Arc<std::sync::atomic::AtomicU64>);

impl Free {
    fn new(bytes: u64) -> Self {
        Self(Arc::new(bytes.into()))
    }
    fn set(&self, bytes: u64) {
        self.0.store(bytes, Ordering::SeqCst);
    }
    fn disk(&self) -> DiskSpace {
        let free = self.clone();
        DiskSpace::new(move |_| Ok(free.0.load(Ordering::SeqCst)))
    }
}

fn assert_full<T: std::fmt::Debug>(res: Result<T, (String, String)>) {
    let (code, message) = res.unwrap_err();
    assert_eq!(code, "unknown", "{message}");
    assert!(message.ends_with(STORAGE_FULL), "{message}");
    assert!(message.contains("PiDroid keeps 128 MB free"), "{message}");
}

/// A write that would leave less than the reserve is refused as a full disk is, before anything changes. What needs no
/// room still works: an empty file, and removing one.
#[tokio::test]
async fn writes_keep_the_storage_reserve() {
    let free = Free::new(RESERVE_BYTES + 4);
    let disk = free.disk();
    let f = Fixture::with_config(move |cfg| cfg.disk = disk).await;
    f.write("/workspace/a", b"four").await.unwrap();
    assert_full(f.write("/workspace/a", b"fives").await);
    assert_full(f.write_with("/workspace/a", b"fives", true).await);
    assert_eq!(f.read("/workspace/a").await.unwrap(), b"four");
    assert_full(f.write("/workspace/new", b"fives").await);
    assert!(!f.vfs_dir().join("workspace/new").exists());
    free.set(0);
    f.write("/workspace/empty", b"").await.unwrap();
    f.call("vfs_remove", json!({"path": "/workspace/a"}))
        .await
        .unwrap();
}

// ---- /shared (plan 1b Task 4) ----

/// An agent whose `/shared` has one tree, `docs`, backed by a [`DirSharedFs`] over a directory.
struct Shared {
    f: Fixture,
    fs: Arc<DirSharedFs>,
    /// The provider the agent has, over `fs`.
    provider: Arc<Provider>,
    /// The on-disk directory of tree `docs`.
    docs: PathBuf,
    _tree_dir: tempfile::TempDir,
}

impl Shared {
    async fn new() -> Self {
        Self::with_config(|_| {}).await
    }

    async fn with_config(edit: impl FnOnce(&mut AgentConfig)) -> Self {
        let tree_dir = tempfile::tempdir().unwrap();
        let docs = tree_dir.path().join("docs");
        std::fs::create_dir(&docs).unwrap();
        let fs = Arc::new(DirSharedFs::new());
        fs.add_tree("docs", docs.clone());
        let provider = Provider::new(fs.clone());
        let shared = provider.clone();
        let f = Fixture::with_config(move |cfg| {
            cfg.shared = Some(shared);
            edit(cfg);
        })
        .await;
        Self {
            f,
            fs,
            provider,
            docs,
            _tree_dir: tree_dir,
        }
    }

    /// An `Always` grant of `verb` with `mode` on `vfs` (under `/shared`) and below.
    fn grant(&self, verb: Verb, vfs: &str, mode: Mode) {
        self.f
            .agent
            .grants()
            .set(fs_grant(verb, vfs, mode, GrantScope::Always))
            .unwrap();
    }
}

/// `(name, kind)` of each entry of a `vfs_list` result.
fn names_kinds(v: &Value) -> Vec<(String, String)> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["name"].as_str().unwrap().to_string(),
                e["kind"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[tokio::test]
async fn shared_lists_trees() {
    let s = Shared::new().await;
    s.grant(Verb::Read, "/shared", Mode::Allow);
    let trees =
        s.f.call("vfs_list", json!({"path": "/shared"}))
            .await
            .unwrap();
    assert_eq!(names_kinds(&trees), [("docs".into(), "directory".into())]);
    assert_eq!(trees[0]["path"], "/shared/docs");
    let root = s.f.call("vfs_list", json!({"path": "/"})).await.unwrap();
    assert!(names_kinds(&root).contains(&("shared".into(), "directory".into())));
    std::fs::write(s.docs.join("a.txt"), b"abc").unwrap();
    let docs =
        s.f.call("vfs_list", json!({"path": "/shared/docs"}))
            .await
            .unwrap();
    assert_eq!(names_kinds(&docs), [("a.txt".into(), "file".into())]);
    assert_eq!(docs[0]["size"], 3);
    let info =
        s.f.call("vfs_info", json!({"path": "/shared/docs/a.txt"}))
            .await
            .unwrap();
    assert_eq!(info["path"], "/shared/docs/a.txt");
    assert_eq!(info["kind"], "file");
    assert_eq!(
        s.f.call("vfs_exists", json!({"path": "/shared/docs/zz"}))
            .await
            .unwrap(),
        json!(false)
    );
    assert_eq!(
        s.f.call("vfs_canonical", json!({"path": "/shared/docs/./a.txt"}))
            .await
            .unwrap(),
        json!("/shared/docs/a.txt")
    );

    // Without a provider, `/shared` does not exist.
    let f = Fixture::new().await;
    let root = f.call("vfs_list", json!({"path": "/"})).await.unwrap();
    assert!(
        !names_kinds(&root).iter().any(|(n, _)| n == "shared"),
        "{root}"
    );
    assert_err(
        f.call("vfs_list", json!({"path": "/shared"})).await,
        "not_found",
        "",
    );
    assert_eq!(
        f.call("vfs_exists", json!({"path": "/shared/docs"}))
            .await
            .unwrap(),
        json!(false)
    );
}

#[tokio::test]
async fn shared_read_needs_grant_or_prefix() {
    let s = Shared::new().await;
    std::fs::write(s.docs.join("a.txt"), b"hello").unwrap();
    assert_err(
        s.f.read("/shared/docs/a.txt").await,
        "permission_denied",
        "CapabilityRequired: read /fs/shared",
    );
    // What picking a tree mints.
    s.grant(Verb::Read, "/shared/docs", Mode::Allow);
    assert_eq!(s.f.read("/shared/docs/a.txt").await.unwrap(), b"hello");
    let id =
        s.f.call(
            "vfs_open_reader",
            json!({"path": "/shared/docs/a.txt", "noFollow": false}),
        )
        .await
        .unwrap()["id"]
            .clone();
    let info =
        s.f.call("vfs_reader_info", json!({ "id": id }))
            .await
            .unwrap();
    assert_eq!(info["size"], 5);
    assert_eq!(
        s.f.reader_read(&id, json!(1), json!(3)).await.unwrap(),
        b"ell"
    );
    assert_err(
        s.f.read("/shared/other/x").await,
        "permission_denied",
        "CapabilityRequired: read /fs/shared",
    );
    assert_err(s.f.read("/shared/docs").await, "is_directory", "");
}

#[tokio::test]
async fn shared_write_mkdir_remove() {
    let s = Shared::new().await;
    s.grant(Verb::Read, "/shared/docs", Mode::Allow);
    let mut k = String::new();
    // `d/` is what a recursive remove of `d` asks for.
    for path in ["/shared/docs/d", "/shared/docs/d/b.txt", "/shared/docs/d/"] {
        k = lease(
            &s.f.agent,
            "t1",
            json!({"verb": "write", "path": format!("/fs{path}")}),
        )
        .await;
    }
    s.f.call("vfs_mkdir", json!({"path": "/shared/docs/d", "call": k}))
        .await
        .unwrap();
    let args = json!({"path": "/shared/docs/d/b.txt", "data": {"$buf": 0}, "call": k});
    s.f.call_bufs("vfs_write", args.clone(), vec![b"one".to_vec()])
        .await
        .unwrap();
    // Create or replace.
    s.f.call_bufs("vfs_write", args, vec![b"two".to_vec()])
        .await
        .unwrap();
    assert_eq!(std::fs::read(s.docs.join("d/b.txt")).unwrap(), b"two");
    assert_eq!(s.f.read("/shared/docs/d/b.txt").await.unwrap(), b"two");
    // A write without `call` asks.
    assert_err(
        s.f.write("/shared/docs/d/b.txt", b"x").await,
        "permission_denied",
        "CapabilityRequired: write /fs/shared",
    );
    assert_err(
        s.f.call(
            "vfs_remove",
            json!({"path": "/shared/docs/d", "recursive": false, "call": k}),
        )
        .await,
        "is_directory",
        "",
    );
    s.f.call(
        "vfs_remove",
        json!({"path": "/shared/docs/d", "recursive": true, "call": k}),
    )
    .await
    .unwrap();
    assert!(!s.docs.join("d").exists());
    // A missing parent is not created.
    s.grant(Verb::Write, "/shared/docs", Mode::Allow);
    assert_err(
        s.f.write("/shared/docs/d/b.txt", b"x").await,
        "not_found",
        "",
    );
    // Trees are the user's to add and forget.
    s.grant(Verb::Write, "/shared", Mode::Allow);
    for path in ["/shared/docs", "/shared"] {
        assert_err(
            s.f.call("vfs_remove", json!({"path": path, "recursive": true}))
                .await,
            "permission_denied",
            "",
        );
    }
    assert_err(
        s.f.call("vfs_mkdir", json!({"path": "/shared/new"})).await,
        "permission_denied",
        "",
    );
    assert_err(s.f.write("/shared/x", b"x").await, "permission_denied", "");
    s.f.call(
        "vfs_mkdir",
        json!({"path": "/shared/docs", "recursive": true}),
    )
    .await
    .unwrap();
}

/// One boot for three independent `/shared` rules: unsupported operations, a path that escapes its mount, and ambiguous or vanished entries.
#[tokio::test]
async fn shared_refusals_and_ambiguity() {
    eprintln!("case: unsupported operations are not_supported");
    let s = Shared::new().await;
    s.grant(Verb::Read, "/shared/docs", Mode::Allow);
    s.grant(Verb::Write, "/shared/docs", Mode::Allow);
    std::fs::write(s.docs.join("a.txt"), b"a").unwrap();
    let not_supported = |res: Result<Value, (String, String)>| assert_err(res, "not_supported", "");
    not_supported(
        s.f.call(
            "vfs_rename",
            json!({"from": "/shared/docs/a.txt", "to": "/shared/docs/b.txt"}),
        )
        .await,
    );
    not_supported(
        s.f.call(
            "vfs_rename",
            json!({"from": "/workspace/a", "to": "/shared/docs/b.txt"}),
        )
        .await,
    );
    for to in ["/shared/docs/b.txt", "/workspace/b.txt"] {
        not_supported(
            s.f.call("vfs_move", json!({"from": "/shared/docs/a.txt", "to": to}))
                .await,
        );
    }
    not_supported(
        s.f.call(
            "vfs_truncate",
            json!({"path": "/shared/docs/a.txt", "size": 0}),
        )
        .await,
    );
    not_supported(
        s.f.call("vfs_flush", json!({"path": "/shared/docs/a.txt"}))
            .await,
    );
    not_supported(
        s.f.call("vfs_flush_dir", json!({"path": "/shared/docs"}))
            .await,
    );
    not_supported(
        s.f.call("vfs_list_files", json!({"path": "/shared/docs"}))
            .await,
    );
    not_supported(
        s.f.call("vfs_watch", json!({"targets": [{"path": "/shared/docs"}]}))
            .await,
    );
    not_supported(s.f.write_with("/shared/docs/a.txt", b"b", true).await);
    assert_eq!(std::fs::read(s.docs.join("a.txt")).unwrap(), b"a");
    eprintln!("case: an escaping path is decided by its real mount");
    s.grant(Verb::Read, "/shared/docs", Mode::Allow);
    std::fs::write(s.f.vfs_dir().join("files/x"), b"files").unwrap();
    // Lexically `/files/x`: decided as `/files`, which a deny covers, never by the tree's grant.
    s.f.agent
        .grants()
        .set(read_grant("/files", Mode::Deny, GrantScope::Always))
        .unwrap();
    assert_err(
        s.f.read("/shared/docs/../../files/x").await,
        "permission_denied",
        "CapabilityDenied: Blocked by a permission setting: read /fs/files",
    );
    // Encoded dots are a literal name.
    std::fs::write(s.docs.join("%2e%2e"), b"dots").unwrap();
    assert_eq!(s.f.read("/shared/docs/%2e%2e").await.unwrap(), b"dots");
    // A symlink inside the tree is refused, as on every mount.
    std::os::unix::fs::symlink(s.f.vfs_dir().join("files"), s.docs.join("out")).unwrap();
    assert_err(
        s.f.read("/shared/docs/out/x").await,
        "permission_denied",
        "",
    );
    assert_err(
        s.f.call("vfs_list", json!({"path": "/shared/docs/out"}))
            .await,
        "permission_denied",
        "",
    );
    eprintln!("case: ambiguous and vanished entries");
    s.grant(Verb::Read, "/shared/docs", Mode::Allow);
    std::fs::write(s.docs.join("dup.txt"), b"one").unwrap();
    std::fs::write(s.docs.join("gone.txt"), b"two").unwrap();
    s.fs.debug_duplicate("docs", "", "dup.txt");
    let listed =
        s.f.call("vfs_list", json!({"path": "/shared/docs"}))
            .await
            .unwrap();
    assert_eq!(
        names_kinds(&listed)
            .iter()
            .filter(|(n, _)| n == "dup.txt")
            .count(),
        2
    );
    let (code, message) = s.f.read("/shared/docs/dup.txt").await.unwrap_err();
    assert_eq!(code, "invalid");
    assert!(message.contains("ambiguous"), "{message}");
    assert_err(
        s.f.call("vfs_info", json!({"path": "/shared/docs/dup.txt"}))
            .await,
        "invalid",
        "",
    );
    std::fs::remove_file(s.docs.join("gone.txt")).unwrap();
    assert_err(s.f.read("/shared/docs/gone.txt").await, "not_found", "");
}

/// A [`SharedFs`] over `inner` that counts its calls and can behave as a difficult provider.
struct Provider {
    inner: Arc<DirSharedFs>,
    calls: AtomicUsize,
    fills: AtomicUsize,
    /// `open` gives a pipe.
    pipe: AtomicBool,
    /// The size `stat` states of every file.
    stated: Mutex<Option<u64>>,
    /// What `prepare` tells of the document's storage.
    space: Mutex<Option<Space>>,
    /// `fill` empties the document, writes a byte and fails as Android does on a full disk.
    break_fill: AtomicBool,
    /// `fill` first copies the files of one folder to another.
    on_fill: Mutex<Option<(PathBuf, PathBuf)>>,
    /// Runs once, at the next `open`.
    on_open: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Provider {
    fn new(inner: Arc<DirSharedFs>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            calls: AtomicUsize::new(0),
            fills: AtomicUsize::new(0),
            pipe: AtomicBool::new(false),
            stated: Mutex::new(None),
            space: Mutex::new(None),
            break_fill: AtomicBool::new(false),
            on_fill: Mutex::new(None),
            on_open: Mutex::new(None),
        })
    }

    fn count(&self) {
        self.calls.fetch_add(1, Ordering::SeqCst);
    }
}

impl SharedFs for Provider {
    fn trees(&self) -> Vec<String> {
        self.count();
        self.inner.trees()
    }
    fn stat(&self, tree: &str, rel: &[&str]) -> Result<SharedStat, FsError> {
        self.count();
        let mut s = self.inner.stat(tree, rel)?;
        if let Some(size) = *self.stated.lock().unwrap() {
            s.size = size;
        }
        Ok(s)
    }
    fn list(&self, tree: &str, rel: &[&str]) -> Result<Vec<SharedEntry>, FsError> {
        self.count();
        self.inner.list(tree, rel)
    }
    fn open(&self, tree: &str, rel: &[&str]) -> Result<File, FsError> {
        self.count();
        let hook = self.on_open.lock().unwrap().take();
        if let Some(hook) = hook {
            hook();
        }
        let mut file = self.inner.open(tree, rel)?;
        if !self.pipe.load(Ordering::SeqCst) {
            return Ok(file);
        }
        let (r, mut w) = std::io::pipe().unwrap();
        std::thread::spawn(move || std::io::copy(&mut file, &mut w));
        Ok(File::from(std::os::fd::OwnedFd::from(r)))
    }
    fn prepare(&self, tree: &str, rel: &[&str]) -> Result<Prepared, FsError> {
        self.count();
        let mut p = self.inner.prepare(tree, rel)?;
        p.space = *self.space.lock().unwrap();
        Ok(p)
    }
    fn fill(&self, tree: &str, rel: &[&str], from: &File) -> Result<(), FsError> {
        self.count();
        self.fills.fetch_add(1, Ordering::SeqCst);
        if let Some((from, to)) = &*self.on_fill.lock().unwrap() {
            let _ = std::fs::remove_dir_all(to);
            std::fs::create_dir_all(to).unwrap();
            for name in names_in(from) {
                std::fs::copy(from.join(&name), to.join(&name)).unwrap();
            }
        }
        if self.break_fill.load(Ordering::SeqCst) {
            let one = tempfile::tempfile().unwrap();
            one.write_all_at(b"n", 0).unwrap();
            self.inner.fill(tree, rel, &one)?;
            return Err(self
                .inner
                .failed("java.io.IOException: write failed: ENOSPC (No space left on device)"));
        }
        self.inner.fill(tree, rel, from)
    }
    fn mkdir(&self, tree: &str, rel: &[&str]) -> Result<(), FsError> {
        self.count();
        self.inner.mkdir(tree, rel)
    }
    fn remove(&self, tree: &str, rel: &[&str], recursive: bool) -> Result<(), FsError> {
        self.count();
        self.inner.remove(tree, rel, recursive)
    }
}

/// Fix round 1: a refused call never reaches the provider, so it learns nothing of the path
/// (no existence oracle).
#[tokio::test]
async fn shared_denied_ops_never_reach_the_provider() {
    let s = Shared::new().await;
    std::fs::create_dir(s.docs.join("d")).unwrap();
    std::fs::write(s.docs.join("a.txt"), b"a").unwrap();
    let denied = |res: Result<Value, (String, String)>| {
        assert_err(res, "permission_denied", "CapabilityRequired")
    };
    denied(
        s.f.call("vfs_info", json!({"path": "/shared/docs/a.txt"}))
            .await,
    );
    denied(s.f.call("vfs_list", json!({"path": "/shared/docs"})).await);
    denied(s.f.call("vfs_list", json!({"path": "/shared"})).await);
    denied(
        s.f.call("vfs_exists", json!({"path": "/shared/docs/a.txt"}))
            .await,
    );
    denied(
        s.f.call(
            "vfs_open_reader",
            json!({"path": "/shared/docs/a.txt", "noFollow": false}),
        )
        .await,
    );
    denied(s.f.write("/shared/docs/a.txt", b"b").await);
    denied(
        s.f.call(
            "vfs_remove",
            json!({"path": "/shared/docs/a.txt", "recursive": true}),
        )
        .await,
    );
    for path in ["/shared/docs/d", "/shared/docs/e"] {
        denied(
            s.f.call("vfs_mkdir", json!({"path": path, "recursive": true}))
                .await,
        );
    }
    assert_eq!(s.provider.calls.load(Ordering::SeqCst), 0);
    assert_eq!(std::fs::read(s.docs.join("a.txt")).unwrap(), b"a");
}

/// A `/shared` file of any size is read by offset, and so is one whose provider gives a stream that cannot seek.
#[tokio::test]
async fn shared_reads_a_40_mib_file_by_offset() {
    let size: u64 = 40 << 20;
    for pipe in [false, true] {
        let s = Shared::new().await;
        s.provider.pipe.store(pipe, Ordering::SeqCst);
        s.grant(Verb::Read, "/shared/docs", Mode::Allow);
        let file = std::fs::File::create(s.docs.join("big")).unwrap();
        file.set_len(size).unwrap();
        file.write_all_at(b"near the end", size - 100).unwrap();
        let opened =
            s.f.call("vfs_open_reader", json!({"path": "/shared/docs/big"}))
                .await
                .unwrap();
        let id = &opened["id"];
        let info =
            s.f.call("vfs_reader_info", json!({ "id": id }))
                .await
                .unwrap();
        assert_eq!(info["size"], size, "pipe: {pipe}");
        assert_eq!(info["path"], "/shared/docs/big");
        assert!(info["mtimeMs"].as_u64().unwrap() > 0);
        let got =
            s.f.reader_read(id, json!(size - 100), json!(12))
                .await
                .unwrap();
        assert_eq!(got, b"near the end", "pipe: {pipe}");
        // A copy of a stream has no name.
        assert_eq!(staged(&s.f), Vec::<String>::new());
    }
}

/// A stream that ends before the size its provider states is an error, not a shorter file.
#[tokio::test]
async fn a_shared_stream_that_ends_early_is_an_error() {
    let s = Shared::new().await;
    s.grant(Verb::Read, "/shared/docs", Mode::Allow);
    s.provider.pipe.store(true, Ordering::SeqCst);
    std::fs::write(s.docs.join("a"), b"abc").unwrap();
    *s.provider.stated.lock().unwrap() = Some(10);
    let err = s.f.read("/shared/docs/a").await.unwrap_err();
    assert!(err.1.contains("ended early"), "{err:?}");
}

/// A runtime restart closes the readers and writers of the old runtime, even while something still holds the old VFS.
/// What a writer had staged is discarded.
#[tokio::test]
async fn a_runtime_that_ends_closes_its_handles() {
    let f = Fixture::new().await;
    f.write("/workspace/a", b"old").await.unwrap();
    let r = f
        .call("vfs_open_reader", json!({"path": "/workspace/a"}))
        .await
        .unwrap()["id"]
        .clone();
    let w = f.open_writer("/workspace/a", "replace").await.unwrap();
    f.writer_write(&w, 0, b"new").await.unwrap();
    assert_eq!(staged(&f).len(), 1);
    // Holds the old runtime's VFS past the restart.
    let old_info = f.agent.debug_host_fn("vfs_reader_info").await.unwrap();
    f.agent.debug_poison_runtime().await.unwrap();
    for id in [r, w] {
        let out = old_info(Message::json(json!({ "id": id }).to_string()))
            .await
            .unwrap();
        let v: Value = serde_json::from_str(&out.json).unwrap();
        assert_eq!(v["ok"], json!(false), "{v}");
        assert_eq!(v["error"]["code"], "invalid", "{v}");
    }
    assert_eq!(staged(&f), Vec::<String>::new());
    assert_eq!(
        std::fs::read(f.vfs_dir().join("workspace/a")).unwrap(),
        b"old"
    );
}

// ---- Writers ----

/// The names in the staging folder.
fn staged(f: &Fixture) -> Vec<String> {
    names_in(&f.vfs_dir().join(".staging"))
}

fn names_in(dir: &std::path::Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

impl Fixture {
    async fn open_writer(&self, path: &str, flag: &str) -> Result<Value, (String, String)> {
        self.open_writer_in(path, flag, None).await
    }

    async fn open_writer_in(
        &self,
        path: &str,
        flag: &str,
        call: Option<&str>,
    ) -> Result<Value, (String, String)> {
        let args = json!({"path": path, "flag": flag, "call": call});
        Ok(self.call("vfs_open_writer", args).await?["id"].clone())
    }

    async fn writer_write(
        &self,
        id: &Value,
        offset: u64,
        data: &[u8],
    ) -> Result<(), (String, String)> {
        let args = json!({"id": id, "offset": offset, "data": {"$buf": 0}});
        self.call_bufs("vfs_writer_write", args, vec![data.to_vec()])
            .await?;
        Ok(())
    }

    async fn writer_close(&self, id: &Value, commit: bool) -> Result<(), (String, String)> {
        self.call("vfs_writer_close", json!({"id": id, "commit": commit}))
            .await?;
        Ok(())
    }

    /// Opens, writes `data` at 0 and commits.
    async fn put(&self, path: &str, flag: &str, data: &[u8]) -> Result<(), (String, String)> {
        let id = self.open_writer(path, flag).await?;
        self.writer_write(&id, 0, data).await?;
        self.writer_close(&id, true).await
    }
}

/// A file written in pieces asks once, for the path the user sees, and the old file stays until the commit.
#[tokio::test]
async fn a_large_replace_asks_once_and_keeps_the_old_file_until_commit() {
    const PIECE: usize = 8 << 20;
    let f = Fixture::new().await;
    let file = f.vfs_dir().join("files/big");
    std::fs::write(&file, b"old").unwrap();
    let k = live_call(&f.agent, "t1").await;
    let (id, cards) = tokio::join!(
        f.open_writer_in("/files/big", "replace", Some(&k)),
        answer_cards(&f.agent, 1, ApprovalAnswer::Allow(GrantScope::Once), |_| {}),
    );
    let id = id.unwrap();
    assert_eq!(files_write_path(&cards[0]), "/files/big");
    for n in 0..5 {
        f.writer_write(&id, (n * PIECE) as u64, &vec![n as u8; PIECE])
            .await
            .unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"old");
    }
    f.writer_close(&id, true).await.unwrap();
    assert!(f.agent.approvals().pending().unwrap().is_empty());
    let got = std::fs::read(&file).unwrap();
    assert_eq!(got.len(), 5 * PIECE);
    assert!((0..5).all(|n| got[n * PIECE] == n as u8 && got[(n + 1) * PIECE - 1] == n as u8));
    assert_eq!(staged(&f), Vec::<String>::new());
}

#[tokio::test]
async fn a_replace_closed_without_commit_changes_nothing() {
    let f = Fixture::new().await;
    let id = f
        .open_writer("/workspace/new/deep/a", "replace")
        .await
        .unwrap();
    f.writer_write(&id, 0, b"x").await.unwrap();
    assert_eq!(staged(&f).len(), 1);
    f.writer_close(&id, false).await.unwrap();
    assert_eq!(staged(&f), Vec::<String>::new());
    assert!(!f.vfs_dir().join("workspace/new").exists());
    // Closed: it takes nothing more. Closing without a commit again is fine.
    assert_err(f.writer_write(&id, 0, b"x").await, "invalid", "");
    assert_err(f.writer_close(&id, true).await, "invalid", "");
    f.writer_close(&id, false).await.unwrap();
    // A commit makes the missing folders, as `vfs_write` does.
    f.put("/workspace/new/deep/a", "replace", b"x")
        .await
        .unwrap();
    assert_eq!(f.read("/workspace/new/deep/a").await.unwrap(), b"x");
}

#[tokio::test]
async fn staging_is_emptied_at_start() {
    let dir = tempfile::tempdir().unwrap();
    let staging = dir.path().join("vfs/.staging");
    std::fs::create_dir_all(&staging).unwrap();
    std::fs::write(staging.join("left"), b"half").unwrap();
    let agent = Agent::start(test_config(dir.path(), NO_SERVER))
        .await
        .unwrap();
    assert_eq!(names_in(&staging), Vec::<String>::new());
    assert!(!dir.path().join("vfs/workspace/recovered").exists());
    drop(agent);
}

/// A handle opened under a "Once" approval ends with it: its call is over, so a write is refused and files no card.
#[tokio::test]
async fn a_writer_ends_with_its_permission() {
    let f = Fixture::new().await;
    std::fs::write(f.vfs_dir().join("files/a"), b"old").unwrap();
    for flag in ["replace", "a"] {
        let task = format!("t-{flag}");
        let k = live_call(&f.agent, &task).await;
        let (id, _) = tokio::join!(
            f.open_writer_in("/files/a", flag, Some(&k)),
            answer_cards(&f.agent, 1, ApprovalAnswer::Allow(GrantScope::Once), |_| {}),
        );
        let id = id.unwrap();
        f.writer_write(&id, 0, b"").await.unwrap();
        end_task(&f.agent, &task).await;
        let refused = "CapabilityRequired: write /fs/files/a";
        assert_err(
            f.writer_write(&id, 0, b"x").await,
            "permission_denied",
            refused,
        );
        assert!(f.agent.approvals().pending().unwrap().is_empty());
        if flag == "replace" {
            assert_err(
                f.writer_close(&id, true).await,
                "permission_denied",
                refused,
            );
        }
    }
    assert_eq!(std::fs::read(f.vfs_dir().join("files/a")).unwrap(), b"old");
    assert_eq!(staged(&f), Vec::<String>::new());
}

/// The commit looks at the path again: a link, or a folder, put there meanwhile is not written through or replaced.
#[tokio::test]
async fn a_commit_checks_the_path_again() {
    let f = Fixture::new().await;
    let outside = f.dir.path().join("outside");
    std::fs::write(&outside, b"mine").unwrap();
    let id = f.open_writer("/workspace/a", "replace").await.unwrap();
    std::os::unix::fs::symlink(&outside, f.vfs_dir().join("workspace/a")).unwrap();
    assert_err(f.writer_close(&id, true).await, "permission_denied", "");
    assert_eq!(std::fs::read(&outside).unwrap(), b"mine");
    let id = f.open_writer("/workspace/b", "replace").await.unwrap();
    std::fs::create_dir(f.vfs_dir().join("workspace/b")).unwrap();
    assert_err(f.writer_close(&id, true).await, "is_directory", "");
    assert_eq!(staged(&f), Vec::<String>::new());
}

/// The flags of Node's `open`, on a disk mount and in `/shared`.
#[tokio::test]
async fn flags_follow_node() {
    let s = Shared::new().await;
    s.grant(Verb::Read, "/shared", Mode::Allow);
    s.grant(Verb::Write, "/shared", Mode::Allow);
    for dir in ["/workspace", "/shared/docs"] {
        eprintln!("case: {dir}");
        let f = &s.f;
        let at = format!("{dir}/a");
        assert_err(f.open_writer(&at, "r+").await, "not_found", "");
        f.put(&at, "wx", b"one").await.unwrap();
        let e = f.open_writer(&at, "wx").await.unwrap_err();
        assert_eq!(e, ("invalid".into(), format!("{at}: already exists")));
        // Appends, wherever the write says.
        f.put(&at, "a", b"two").await.unwrap();
        assert_eq!(f.read(&at).await.unwrap(), b"onetwo");
        f.put(&at, "r+", b"ON").await.unwrap();
        assert_eq!(f.read(&at).await.unwrap(), b"ONetwo");
        f.put(&at, "w", b"new").await.unwrap();
        assert_eq!(f.read(&at).await.unwrap(), b"new");
        // Opened and closed: `w` empties, `a` creates.
        for (name, flag, want) in [("a", "w", &b""[..]), ("b", "a", b"")] {
            let id = f.open_writer(&format!("{dir}/{name}"), flag).await.unwrap();
            f.writer_close(&id, true).await.unwrap();
            assert_eq!(f.read(&format!("{dir}/{name}")).await.unwrap(), want);
        }
        f.call("vfs_mkdir", json!({"path": format!("{dir}/d")}))
            .await
            .unwrap();
        for flag in ["r+", "w", "a", "replace"] {
            let e = f.open_writer(&format!("{dir}/d"), flag).await.unwrap_err();
            assert_eq!(e.0, "is_directory", "{flag}: {}", e.1);
        }
        // Only `replace` makes missing folders, and only on a disk mount.
        assert_err(
            async {
                let id = f.open_writer(&format!("{dir}/no/a"), "w").await?;
                f.writer_close(&id, true).await
            }
            .await,
            "not_found",
            "",
        );
        assert_err(f.open_writer(&at, "rw").await, "invalid", "");
    }
}

#[tokio::test]
async fn writes_at_an_offset_are_read_back_through_the_same_handle() {
    let s = Shared::new().await;
    s.grant(Verb::Read, "/shared", Mode::Allow);
    s.grant(Verb::Write, "/shared", Mode::Allow);
    for at in ["/workspace/a", "/shared/docs/a"] {
        let f = &s.f;
        f.write(at, b"0123456789").await.unwrap();
        let id = f.open_writer(at, "r+").await.unwrap();
        f.writer_write(&id, 12, b"XY").await.unwrap();
        f.writer_write(&id, 2, b"ab").await.unwrap();
        let got = f.reader_read(&id, json!(0), json!(100)).await.unwrap();
        assert_eq!(got, b"01ab456789\0\0XY");
        let info = f
            .call("vfs_reader_info", json!({ "id": id }))
            .await
            .unwrap();
        assert_eq!((&info["size"], &info["path"]), (&json!(14), &json!(at)));
        f.writer_close(&id, true).await.unwrap();
        assert_eq!(f.read(at).await.unwrap(), b"01ab456789\0\0XY");
    }
}

/// No verb implies another: a handle that only writes does not read, and `r+` needs permission to read.
#[tokio::test]
async fn a_write_only_handle_does_not_read() {
    let f = Fixture::new().await;
    f.write("/workspace/a", b"secret").await.unwrap();
    for flag in ["a", "replace", "w"] {
        let id = f.open_writer("/workspace/a", flag).await.unwrap();
        assert_err(
            f.reader_read(&id, json!(0), json!(6)).await,
            "invalid",
            "/workspace/a: not open for reading",
        );
        f.writer_close(&id, false).await.unwrap();
    }
    let s = Shared::new().await;
    std::fs::write(s.docs.join("a"), b"secret").unwrap();
    s.grant(Verb::Write, "/shared", Mode::Allow);
    let calls = s.provider.calls.load(Ordering::SeqCst);
    assert_err(
        s.f.open_writer("/shared/docs/a", "r+").await,
        "permission_denied",
        "CapabilityRequired: read /fs/shared/docs/a",
    );
    assert_eq!(s.provider.calls.load(Ordering::SeqCst), calls);
}

/// A handle's writes, its staging and a stream's copy keep the reserve, and what is there stays.
#[tokio::test]
async fn handles_keep_the_storage_reserve() {
    let free = Free::new(RESERVE_BYTES + 4);
    let disk = free.disk();
    let s = Shared::with_config(move |cfg| cfg.disk = disk).await;
    s.grant(Verb::Read, "/shared", Mode::Allow);
    s.grant(Verb::Write, "/shared", Mode::Allow);
    std::fs::write(s.docs.join("a"), b"fives").unwrap();
    s.f.write("/workspace/a", b"old").await.unwrap();
    for (at, flag) in [
        ("/workspace/a", "replace"),
        ("/workspace/a", "a"),
        ("/shared/docs/b", "w"),
    ] {
        let id = s.f.open_writer(at, flag).await.unwrap();
        assert_full(s.f.writer_write(&id, 0, b"fives").await);
        s.f.writer_write(&id, 0, b"four").await.unwrap();
        s.f.writer_close(&id, false).await.unwrap();
    }
    assert_eq!(
        std::fs::read(s.f.vfs_dir().join("workspace/a")).unwrap(),
        b"oldfour"
    );
    assert!(!s.docs.join("b").exists());
    assert_full(s.f.open_writer("/shared/docs/a", "r+").await);
    assert_full(s.f.write("/shared/docs/a", b"other").await);
    s.provider.pipe.store(true, Ordering::SeqCst);
    assert_full(s.f.read("/shared/docs/a").await);
    assert_eq!(std::fs::read(s.docs.join("a")).unwrap(), b"fives");
    assert_eq!(staged(&s.f), Vec::<String>::new());
}

/// Handles share the cap of all VFS handles.
#[tokio::test]
async fn writers_count_as_handles() {
    let f = Fixture::new().await;
    f.write("/workspace/keep", b"kept").await.unwrap();
    let mut n = 0;
    let e = loop {
        match f.open_writer("/workspace/a", "a").await {
            Ok(_) => n += 1,
            Err(e) => break e,
        }
    };
    assert!(n > 200 && e.1.starts_with("LimitExceeded"), "{n}: {e:?}");
    // Refused before it empties the file.
    f.open_writer("/workspace/keep", "w").await.unwrap_err();
    assert_eq!(
        f.vfs_dir().join("workspace/keep").metadata().unwrap().len(),
        4
    );
}

#[tokio::test]
async fn shared_write_is_published_on_close() {
    let s = Shared::new().await;
    s.grant(Verb::Write, "/shared", Mode::Allow);
    std::fs::write(s.docs.join("a"), b"a longer old text").unwrap();
    let id = s.f.open_writer("/shared/docs/a", "replace").await.unwrap();
    for n in 0..40u64 {
        s.f.writer_write(&id, n << 20, &vec![n as u8; 1 << 20])
            .await
            .unwrap();
    }
    assert_eq!(
        std::fs::read(s.docs.join("a")).unwrap(),
        b"a longer old text"
    );
    s.f.writer_close(&id, true).await.unwrap();
    let got = std::fs::read(s.docs.join("a")).unwrap();
    assert_eq!((got.len(), got[39 << 20]), (40 << 20, 39));
    assert_eq!(staged(&s.f), Vec::<String>::new());
    // Nothing written through `r+`: the document is not touched.
    s.grant(Verb::Read, "/shared", Mode::Allow);
    let id = s.f.open_writer("/shared/docs/a", "r+").await.unwrap();
    let fills = s.provider.fills.load(Ordering::SeqCst);
    s.f.writer_close(&id, true).await.unwrap();
    assert_eq!(s.provider.fills.load(Ordering::SeqCst), fills);
}

/// Storage that has no room for a document is found before the old one is emptied, and a new one is removed.
#[tokio::test]
async fn shared_full_storage_keeps_the_old_document() {
    let s = Shared::new().await;
    s.grant(Verb::Write, "/shared", Mode::Allow);
    std::fs::write(s.docs.join("a"), b"old").unwrap();
    // A card of its own: what counts is its free space, not PiDroid's reserve. The old content makes room.
    *s.provider.space.lock().unwrap() = Some(Space { free: 4, total: 9 });
    for name in ["a", "new"] {
        let e =
            s.f.write(&format!("/shared/docs/{name}"), b"12345678")
                .await
                .unwrap_err();
        assert!(e.1.ends_with(STORAGE_FULL), "{e:?}");
        assert!(!e.1.contains("PiDroid keeps"), "{e:?}");
    }
    assert_eq!(names_in(&s.docs), ["a"]);
    assert_eq!(std::fs::read(s.docs.join("a")).unwrap(), b"old");
    s.f.write("/shared/docs/a", b"1234567").await.unwrap();
    // Not told: the provider finds out by itself, and a new document that failed goes.
    *s.provider.space.lock().unwrap() = None;
    s.provider.break_fill.store(true, Ordering::SeqCst);
    let e = s.f.write("/shared/docs/new", b"12").await.unwrap_err();
    assert!(e.1.ends_with(STORAGE_FULL), "{e:?}");
    assert_eq!(names_in(&s.docs), ["a"]);
    assert!(!s.f.vfs_dir().join("workspace/recovered").exists());
}

/// On the phone's own storage a document keeps PiDroid's reserve too.
#[tokio::test]
async fn a_document_on_the_same_storage_keeps_the_reserve() {
    let free = Free::new(RESERVE_BYTES + 10);
    let disk = free.disk();
    let s = Shared::with_config(move |cfg| cfg.disk = disk).await;
    s.grant(Verb::Write, "/shared", Mode::Allow);
    let total = Space::of(&std::fs::File::open(&s.docs).unwrap())
        .unwrap()
        .total;
    *s.provider.space.lock().unwrap() = Some(Space {
        free: u64::MAX,
        total,
    });
    s.f.write("/shared/docs/a", b"12").await.unwrap();
    let id = s.f.open_writer("/shared/docs/b", "w").await.unwrap();
    s.f.writer_write(&id, 0, b"12").await.unwrap();
    free.set(RESERVE_BYTES + 1);
    assert_full(s.f.writer_close(&id, true).await);
    assert_eq!(names_in(&s.docs), ["a"]);
}

/// A document cannot be replaced in one step. When its provider fails in the middle, the new content is kept in
/// `/workspace/recovered`, and the message names it. So is one whose app was killed, at the next start.
#[tokio::test]
async fn a_failed_shared_replacement_keeps_the_new_content() {
    let s = Shared::new().await;
    s.grant(Verb::Write, "/shared", Mode::Allow);
    s.provider.break_fill.store(true, Ordering::SeqCst);
    // What a kill would leave: a copy of the staging folder while the document is being replaced.
    let killed = tempfile::tempdir().unwrap();
    let copy = killed.path().join("vfs/.staging");
    *s.provider.on_fill.lock().unwrap() = Some((s.f.vfs_dir().join(".staging"), copy.clone()));
    for (n, want) in [(1, "report.txt"), (2, "report (2).txt")] {
        std::fs::write(s.docs.join("report.txt"), b"old").unwrap();
        let text = format!("new content {n}");
        let e =
            s.f.write("/shared/docs/report.txt", text.as_bytes())
                .await
                .unwrap_err();
        assert!(e.1.starts_with("/shared/docs/report.txt: "), "{e:?}");
        assert!(
            e.1.contains(&format!("/workspace/recovered/{want}")),
            "{e:?}"
        );
        assert!(e.1.ends_with(STORAGE_FULL), "{e:?}");
        assert_eq!(
            s.f.read(&format!("/workspace/recovered/{want}"))
                .await
                .unwrap(),
            text.as_bytes()
        );
    }
    assert_eq!(staged(&s.f), Vec::<String>::new());

    assert_eq!(names_in(&copy).len(), 2);
    let agent = Agent::start(test_config(killed.path(), NO_SERVER))
        .await
        .unwrap();
    let recovered = killed.path().join("vfs/workspace/recovered");
    assert_eq!(names_in(&recovered), ["report.txt"]);
    assert_eq!(
        std::fs::read(recovered.join("report.txt")).unwrap(),
        b"new content 2"
    );
    assert_eq!(names_in(&copy), Vec::<String>::new());
    drop(agent);
}

/// Each kept document gets a name of its own, also where the longest name storage takes has no room for a number, and
/// what is in the folder stays as it is, at a start too.
#[tokio::test]
async fn recovered_names_never_collide() {
    let s = Shared::new().await;
    s.grant(Verb::Write, "/shared", Mode::Allow);
    s.provider.break_fill.store(true, Ordering::SeqCst);
    let recovered = s.f.vfs_dir().join("workspace/recovered");
    std::fs::create_dir_all(&recovered).unwrap();
    std::fs::write(recovered.join("a.txt"), b"the user's").unwrap();
    let long = format!("{}.txt", "é".repeat(125));
    let longer = "x".repeat(255);
    let dotted = format!("a.{}", "y".repeat(253));
    for name in ["a.txt", &long, &longer, &dotted] {
        std::fs::write(s.docs.join(name), b"old").unwrap();
        for n in 0..3 {
            let text = format!("{name} {n}");
            let e =
                s.f.write(&format!("/shared/docs/{name}"), text.as_bytes())
                    .await
                    .unwrap_err();
            let (_, at) = e.1.split_once("its new content is in ").expect(&e.1);
            let at = at.split_once(". /shared/docs/").expect(at).0;
            assert_eq!(s.f.read(at).await.unwrap(), text.as_bytes());
        }
    }
    assert_eq!(names_in(&recovered).len(), 1 + 4 * 3);
    assert_eq!(staged(&s.f), Vec::<String>::new());
    let kept = names_in(&recovered);
    let Shared { f, .. } = s;
    let Fixture { agent, dir, .. } = f;
    drop(agent);
    let copy = tempfile::tempdir().unwrap();
    let to = copy.path().join("vfs/workspace/recovered");
    std::fs::create_dir_all(&to).unwrap();
    for name in &kept {
        std::fs::copy(
            dir.path().join("vfs/workspace/recovered").join(name),
            to.join(name),
        )
        .unwrap();
    }
    let _agent = Agent::start(test_config(copy.path(), NO_SERVER))
        .await
        .unwrap();
    assert_eq!(names_in(&to), kept);
    assert_eq!(std::fs::read(to.join("a.txt")).unwrap(), b"the user's");
}

/// The lookup of a `/shared` path that is refused does not reach its provider.
#[tokio::test]
async fn a_refused_shared_writer_never_reaches_the_provider() {
    let s = Shared::new().await;
    for flag in ["r+", "w", "wx", "a", "replace"] {
        assert_err(
            s.f.open_writer("/shared/docs/a", flag).await,
            "permission_denied",
            "CapabilityRequired",
        );
    }
    assert_eq!(s.provider.calls.load(Ordering::SeqCst), 0);
    s.grant(Verb::Write, "/shared", Mode::Allow);
    for path in ["/shared", "/shared/docs"] {
        assert_err(s.f.open_writer(path, "w").await, "permission_denied", "");
    }
}

/// A `/shared` file of any size is searched, also when its provider gives a pipe or does not state the size.
#[tokio::test]
async fn shared_grep_searches_a_file_of_any_size() {
    let s = Shared::new().await;
    s.grant(Verb::Read, "/shared/docs", Mode::Allow);
    let line = format!("{}\n", "hay ".repeat(1 << 18));
    let text = format!("{}needle\n", line.repeat(40));
    std::fs::write(s.docs.join("big.txt"), text).unwrap();
    for (pipe, stated) in [(false, None), (true, None), (true, Some(0))] {
        s.provider.pipe.store(pipe, Ordering::SeqCst);
        *s.provider.stated.lock().unwrap() = stated;
        let args = json!({"path": "/shared/docs/big.txt", "pattern": "needle", "maxMatches": 5});
        let found = s.f.call("vfs_grep_file", args).await.unwrap();
        assert_eq!(found["lines"][0]["line"], 41, "{found}");
    }
    assert_eq!(staged(&s.f), Vec::<String>::new());
}

/// `maxMatches: 0` asks only whether the file matches: `more`, with no lines.
#[tokio::test]
async fn grep_for_no_matches_says_whether_one_exists() {
    let s = Shared::new().await;
    s.grant(Verb::Read, "/shared/docs", Mode::Allow);
    std::fs::write(s.docs.join("a"), "hay\nneedle\n").unwrap();
    std::fs::write(s.docs.join("b"), "hay\n").unwrap();
    for (name, more) in [("a", true), ("b", false)] {
        let args =
            json!({"path": format!("/shared/docs/{name}"), "pattern": "needle", "maxMatches": 0});
        let found = s.f.call("vfs_grep_file", args).await.unwrap();
        assert_eq!(found["more"], more, "{found}");
        assert_eq!(found["matches"], 0, "{found}");
        assert_eq!(found["lines"], json!([]), "{found}");
    }
}

/// Stop reaches a search of one file: a grep whose call is aborted while it works ends without
/// searching.
#[tokio::test]
async fn an_aborted_grep_stops_searching() {
    let s = Shared::new().await;
    s.grant(Verb::Read, "/shared/docs", Mode::Allow);
    std::fs::write(s.docs.join("a"), "needle\n").unwrap();
    let (opening, mut opened) = tokio::sync::mpsc::unbounded_channel();
    let (go, wait) = std::sync::mpsc::channel::<()>();
    *s.provider.on_open.lock().unwrap() = Some(Box::new(move || {
        opening.send(()).unwrap();
        // Ends too when the test fails and drops `go`.
        let _ = wait.recv();
    }));
    let grep_fn = s.f.agent.debug_host_fn("vfs_grep_file").await.unwrap();
    let msg = Message::json(
        json!({"path": "/shared/docs/a", "pattern": "needle", "maxMatches": 5, "abortId": "stop-1"})
            .to_string(),
    );
    let task = tokio::spawn(async move {
        let out = grep_fn(msg).await.unwrap();
        serde_json::from_str::<Value>(&out.json).unwrap()
    });
    tokio::time::timeout(std::time::Duration::from_secs(10), opened.recv())
        .await
        .expect("the grep opens the file");
    let abort = s.f.agent.debug_host_fn("broker_abort").await.unwrap();
    abort(Message::json(json!({"id": "stop-1"}).to_string()))
        .await
        .unwrap();
    go.send(()).unwrap();
    let v = task.await.unwrap();
    assert_eq!(v["error"]["code"], "aborted", "{v}");
}

/// Makes `depth` nested directories of 250-byte names under `root`, past what a path can
/// name, with `openat`-style calls.
fn deep_tree(root: &std::path::Path, depth: usize) {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let name = std::ffi::CString::new("d".repeat(250)).unwrap();
    let mut at: OwnedFd = std::fs::File::open(root).unwrap().into();
    for _ in 0..depth {
        // SAFETY: `at` is an open directory and `name` a NUL-terminated string; the new
        // descriptor is owned by the `OwnedFd` it is wrapped in.
        at = unsafe {
            assert_eq!(libc::mkdirat(at.as_raw_fd(), name.as_ptr(), 0o700), 0);
            let fd = libc::openat(at.as_raw_fd(), name.as_ptr(), libc::O_DIRECTORY);
            assert!(fd >= 0);
            OwnedFd::from_raw_fd(fd)
        };
    }
}

/// A tree too deep for the walk to name is a cut listing, not a complete one.
#[tokio::test]
async fn list_files_past_the_longest_path_is_truncated() {
    let f = Fixture::new().await;
    std::fs::create_dir_all(f.vfs_dir().join("files/deep")).unwrap();
    std::fs::write(f.vfs_dir().join("files/deep/a.txt"), "").unwrap();
    let v = f
        .call("vfs_list_files", json!({"path": "/files/deep"}))
        .await
        .unwrap();
    assert_eq!(v["truncated"], false, "{v}");
    deep_tree(&f.vfs_dir().join("files/deep"), 20);
    let v = f
        .call("vfs_list_files", json!({"path": "/files/deep"}))
        .await
        .unwrap();
    assert_eq!(v["truncated"], true);
}

// ---- Plan 2c Task 4: a live call's fs host calls ask on its card and wait ----

/// The lease token of a live tool call `task` (of tool `write`) that declared nothing.
async fn live_call(agent: &Agent, task: &str) -> String {
    let v = common::gate(agent, task, json!([])).await;
    assert_eq!(v["verdict"], "allow", "{v}");
    v["lease"].as_str().unwrap().to_string()
}

/// Answers the next `n` cards with `answer`, in order, and returns them; calls `before` with
/// each card first.
async fn answer_cards(
    agent: &Agent,
    n: usize,
    answer: ApprovalAnswer,
    before: impl Fn(&PendingApproval),
) -> Vec<PendingApproval> {
    let mut cards = Vec::new();
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while cards.len() < n {
            match agent.approvals().pending().unwrap().into_iter().next() {
                Some(card) => {
                    before(&card);
                    agent.approvals().answer(&card.id, answer).await.unwrap();
                    cards.push(card);
                }
                None => tokio::time::sleep(std::time::Duration::from_millis(10)).await,
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("only {} of {n} cards filed", cards.len()));
    cards
}

fn files_write_path(card: &PendingApproval) -> String {
    assert_eq!(card.request.verb(), Verb::Write);
    card.request
        .path()
        .vfs_path()
        .filter(|p| p.starts_with("/files/"))
        .unwrap_or_else(|| panic!("not a /files request: {}", card.request))
        .to_string()
}

/// A write of a live call that needs `write /fs/files` files the call's card and waits; once
/// allowed it writes. No Inbox notice: the call asked.
#[tokio::test]
async fn fs_write_asks_then_writes() {
    let f = Fixture::new().await;
    let k = live_call(&f.agent, "t1").await;
    let args = json!({"path": "/files/a", "data": {"$buf": 0}, "append": false, "call": k});
    let (written, cards) = tokio::join!(
        f.call_bufs("vfs_write", args, vec![b"asked".to_vec()]),
        answer_cards(&f.agent, 1, ApprovalAnswer::Allow(GrantScope::Once), |_| {}),
    );
    written.unwrap();
    assert_eq!(files_write_path(&cards[0]), "/files/a");
    assert_eq!(
        (cards[0].task_id.as_str(), cards[0].tool.as_str()),
        ("t1", "write")
    );
    assert_eq!(
        std::fs::read(f.vfs_dir().join("files/a")).unwrap(),
        b"asked"
    );
    // The call's next identical write runs on the lease, with no card.
    let args = json!({"path": "/files/a", "data": {"$buf": 0}, "append": true, "call": k});
    f.call_bufs("vfs_write", args, vec![b"!".to_vec()])
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(f.vfs_dir().join("files/a")).unwrap(),
        b"asked!"
    );
    assert!(f.agent.approvals().pending().unwrap().is_empty());
    assert!(f.agent.notices().unwrap().is_empty());
}

/// A quiet `vfs_exists` (the lookup behind an approval card's path) of a live call that may not
/// read is refused with no card and no notice; with a read grant it answers.
#[tokio::test]
async fn quiet_exists_never_asks() {
    let s = Shared::new().await;
    std::fs::write(s.docs.join("a.txt"), b"abc").unwrap();
    let k = live_call(&s.f.agent, "t1").await;
    let args = json!({"path": "/shared/docs/a.txt", "call": k, "quiet": true});
    assert_err(
        s.f.call("vfs_exists", args.clone()).await,
        "permission_denied",
        "CapabilityRequired: read /fs/shared/docs/a.txt",
    );
    assert!(s.f.agent.approvals().pending().unwrap().is_empty());
    assert!(s.f.agent.notices().unwrap().is_empty());
    s.grant(Verb::Read, "/shared", Mode::Allow);
    assert_eq!(s.f.call("vfs_exists", args).await.unwrap(), json!(true));
}

/// Nothing is written while the card waits, and a deny leaves the file as it was.
#[tokio::test]
async fn fs_ask_has_no_effect_before_answer() {
    let f = Fixture::new().await;
    let file = f.vfs_dir().join("files/a");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"old").unwrap();
    let k = live_call(&f.agent, "t1").await;
    let args = json!({"path": "/files/a", "data": {"$buf": 0}, "append": false, "call": k});
    let (written, _) = tokio::join!(
        f.call_bufs("vfs_write", args, vec![b"new".to_vec()]),
        answer_cards(&f.agent, 1, ApprovalAnswer::Deny(GrantScope::Once), |_| {
            assert_eq!(std::fs::read(&file).unwrap(), b"old");
        }),
    );
    assert_err(
        written,
        "permission_denied",
        "CapabilityDenied: Denied by the user: write /fs/files",
    );
    assert_eq!(std::fs::read(&file).unwrap(), b"old");
}

/// Preflight F4: a move between two paths no grant covers asks once for each path, in one
/// host call, and then moves.
#[tokio::test]
async fn fs_move_asks_for_both_paths() {
    let f = Fixture::new().await;
    std::fs::create_dir_all(f.vfs_dir().join("files")).unwrap();
    std::fs::write(f.vfs_dir().join("files/a"), b"a").unwrap();
    let k = live_call(&f.agent, "t1").await;
    let args = json!({"from": "/files/a", "to": "/files/b", "call": k});
    let (moved, cards) = tokio::join!(
        f.call("vfs_rename", args),
        answer_cards(&f.agent, 2, ApprovalAnswer::Allow(GrantScope::Once), |_| {}),
    );
    moved.unwrap();
    let paths: Vec<String> = cards.iter().map(files_write_path).collect();
    assert_eq!(paths, vec!["/files/b", "/files/a"]);
    assert!(!f.vfs_dir().join("files/a").exists());
    assert_eq!(std::fs::read(f.vfs_dir().join("files/b")).unwrap(), b"a");
}

/// Fix round 1 M1: a write aborted while it waits on its card (its caller's signal sent
/// `broker_abort` with the write's `abortId`) stops waiting and its card is cancelled, so an
/// `Allow` answer can no longer run it: nothing is written.
#[tokio::test]
async fn fs_abort_then_allow_writes_nothing() {
    let f = Fixture::new().await;
    let k = live_call(&f.agent, "t1").await;
    let args = json!({"path": "/files/a", "data": {"$buf": 0}, "append": false, "call": k, "abortId": "w1"});
    let abort = async {
        let card = tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                if let Some(card) = f.agent.approvals().pending().unwrap().pop() {
                    return card;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        f.agent
            .debug_host_call(
                "broker_abort",
                Message::json(json!({"id": "w1"}).to_string()),
            )
            .await
            .unwrap();
        card
    };
    let (written, card) = tokio::join!(f.call_bufs("vfs_write", args, vec![b"x".to_vec()]), abort);
    assert_err(
        written,
        "permission_denied",
        "CapabilityRequired: the call was aborted before the user answered",
    );
    assert!(
        f.agent.approvals().pending().unwrap().is_empty(),
        "card cancelled"
    );
    assert!(f
        .agent
        .approvals()
        .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .is_err());
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(!f.vfs_dir().join("files/a").exists(), "nothing written");
    assert!(f.agent.notices().unwrap().is_empty());
}

/// `call`, a host call that needs the user, files a card and waits instead of finishing.
async fn asks<T: std::fmt::Debug>(f: &Fixture, call: impl std::future::Future<Output = T>) {
    let before = f.agent.approvals().pending().unwrap().len();
    let done = tokio::time::timeout(std::time::Duration::from_secs(1), call).await;
    assert!(done.is_err(), "finished without asking: {done:?}");
    assert_eq!(f.agent.approvals().pending().unwrap().len(), before + 1);
}

/// A call may take back what it created, under the permission that let it create it; what was
/// there before, or came from elsewhere, asks as any removal does.
#[tokio::test]
async fn a_call_removes_only_what_it_made_without_asking_again() {
    let f = Fixture::new().await;
    let proj = f.vfs_dir().join("files/proj");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::write(proj.join("theirs"), b"x").unwrap();
    f.agent
        .grants()
        .set(GrantSpec {
            matching: Match::Files,
            ..files_write_grant("/files/proj", Mode::Allow, GrantScope::Always)
        })
        .unwrap();
    let call = lease(
        &f.agent,
        "t1",
        json!({"verb": "write", "path": "/fs/files/other"}),
    )
    .await;
    let write = |path: &'static str| {
        let args = json!({"path": path, "data": {"$buf": 0}, "call": call});
        f.call_bufs("vfs_write", args, vec![b"mine".to_vec()])
    };
    let remove = |path: &'static str, recursive: bool| {
        let args = json!({"path": path, "recursive": recursive, "force": false, "call": call});
        f.call("vfs_remove", args)
    };
    write("/files/proj/repo/.git/HEAD").await.unwrap();
    write("/files/proj/theirs").await.unwrap();

    // A file it only changed is not its own.
    asks(&f, remove("/files/proj/theirs", false)).await;
    remove("/files/proj/repo/.git/HEAD", false).await.unwrap();
    remove("/files/proj/repo", true).await.unwrap();
    assert!(!proj.join("repo").exists());

    // A folder holding anything the call did not make is not its own.
    write("/files/proj/two/a").await.unwrap();
    std::fs::write(proj.join("two/theirs"), b"x").unwrap();
    asks(&f, remove("/files/proj/two", true)).await;
    assert!(proj.join("two/a").is_file());
}

/// Once another call changes a file, the call that created it no longer removes it unasked,
/// and a deny on a folder's contents holds for a folder the call created.
#[tokio::test]
async fn what_another_call_changed_or_a_deny_covers_is_not_taken_back() {
    let f = Fixture::new().await;
    f.agent
        .grants()
        .set(GrantSpec {
            matching: Match::Files,
            ..files_write_grant("/files/proj", Mode::Allow, GrantScope::Always)
        })
        .unwrap();
    let other = json!({"verb": "write", "path": "/fs/files/other"});
    let first = lease(&f.agent, "t1", other.clone()).await;
    let second = lease(&f.agent, "t2", other).await;
    let write = |path: &'static str, call: &str| {
        let args = json!({"path": path, "data": {"$buf": 0}, "call": call});
        f.call_bufs("vfs_write", args, vec![b"x".to_vec()])
    };
    write("/files/proj/a", &first).await.unwrap();
    write("/files/proj/d/b", &first).await.unwrap();
    write("/files/proj/a", &second).await.unwrap();

    let remove = |path: &'static str, recursive: bool| {
        let args = json!({"path": path, "recursive": recursive, "force": false, "call": first});
        f.call("vfs_remove", args)
    };
    asks(&f, remove("/files/proj/a", false)).await;

    f.agent
        .grants()
        .set(GrantSpec {
            verb: Verb::Write,
            path: path::fs("/files").unwrap(),
            matching: Match::Prefix,
            mode: Mode::Deny,
            scope: GrantScope::Always,
            conversation: None,
            label: None,
        })
        .unwrap();
    assert_err(
        remove("/files/proj/d", true).await,
        "permission_denied",
        "CapabilityDenied",
    );
    assert!(f.vfs_dir().join("files/proj/d/b").is_file());
}

// ---- A write that fails part way ----

/// The largest file this process may write while it lives: a write past it stops part way and the next fails
/// (`EFBIG`), a real failure of the kind a full disk gives. The limit is far above anything else the test writes.
struct FileSizeLimit(rustix::process::Rlimit);

const FILE_SIZE_LIMIT: u64 = 16 << 20;

impl FileSizeLimit {
    fn new() -> Self {
        use rustix::process::{getrlimit, setrlimit, Resource, Rlimit};
        // The signal that comes with it would end the process.
        // SAFETY: ignoring a signal installs no handler.
        unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
        let before = getrlimit(Resource::Fsize);
        let limit = Rlimit {
            current: Some(FILE_SIZE_LIMIT),
            maximum: before.maximum,
        };
        setrlimit(Resource::Fsize, limit).unwrap();
        Self(before)
    }
}

impl Drop for FileSizeLimit {
    fn drop(&mut self) {
        let _ = rustix::process::setrlimit(rustix::process::Resource::Fsize, self.0.clone());
    }
}

/// A write or an append that fails part way leaves what was there: the old content, or no file.
#[tokio::test]
async fn a_write_that_fails_part_way_changes_nothing() {
    let f = Fixture::new().await;
    f.write("/workspace/a", b"old content").await.unwrap();
    let big = vec![b'x'; FILE_SIZE_LIMIT as usize + (1 << 20)];
    let _limit = FileSizeLimit::new();
    for append in [false, true] {
        let (code, message) = f
            .write_with("/workspace/a", &big, append)
            .await
            .unwrap_err();
        assert_eq!(code, "unknown", "append {append}: {message}");
        assert!(message.starts_with("/workspace/a: "), "{message}");
        let now = f.read("/workspace/a").await.unwrap();
        assert!(
            now == b"old content",
            "append {append}: {} bytes",
            now.len()
        );
        f.write_with("/workspace/new", &big, append)
            .await
            .unwrap_err();
        assert!(!f.vfs_dir().join("workspace/new").exists());
        assert_eq!(staged(&f), Vec::<String>::new());
    }
}

/// A write that replaces a file keeps its permissions, and appends still go to the end.
#[tokio::test]
async fn a_replaced_file_keeps_its_mode() {
    let f = Fixture::new().await;
    let disk = f.vfs_dir().join("workspace/run.sh");
    let mode = || std::fs::metadata(&disk).unwrap().permissions().mode() & 0o7777;
    f.write_with("/workspace/run.sh", b"one", true)
        .await
        .unwrap();
    std::fs::set_permissions(&disk, std::fs::Permissions::from_mode(0o750)).unwrap();
    f.write("/workspace/run.sh", b"two").await.unwrap();
    assert_eq!(mode(), 0o750);
    f.write_with("/workspace/run.sh", b"three", true)
        .await
        .unwrap();
    assert_eq!(mode(), 0o750);
    let id = f.open_writer("/workspace/run.sh", "replace").await.unwrap();
    f.writer_write(&id, 0, b"four").await.unwrap();
    f.writer_close(&id, true).await.unwrap();
    assert_eq!(mode(), 0o750);
    assert_eq!(f.read("/workspace/run.sh").await.unwrap(), b"four");
    assert_eq!(staged(&f), Vec::<String>::new());
}

/// The file system really out of room, as when other apps take PiDroid's reserve between the check and the write. Needs
/// root, to mount a small tmpfs: `cargo nextest run -p pidroid-core --features test-hooks --run-ignored only
/// -E 'test(a_full_file_system_keeps_the_old_content)'`.
#[tokio::test]
#[ignore = "needs root to mount a tmpfs"]
async fn a_full_file_system_keeps_the_old_content() {
    struct Mounted(PathBuf);
    impl Drop for Mounted {
        fn drop(&mut self) {
            let _ = std::process::Command::new("umount")
                .arg("-l")
                .arg(&self.0)
                .status();
        }
    }
    // The free space the core is told of: what it was before others took it.
    let free = Free::new(u64::MAX);
    let disk = free.disk();
    let f = Fixture::with_config(move |cfg| cfg.disk = disk).await;
    let status = std::process::Command::new("mount")
        .args(["-t", "tmpfs", "-o", "size=256k", "tmpfs"])
        .arg(f.vfs_dir())
        .status()
        .unwrap();
    assert!(status.success(), "cannot mount a tmpfs");
    let _mounted = Mounted(f.vfs_dir());
    std::fs::create_dir(f.vfs_dir().join("workspace")).unwrap();
    let old = vec![b'o'; 100 << 10];
    f.write("/workspace/a", &old).await.unwrap();
    let big = vec![b'x'; 300 << 10];
    for append in [false, true] {
        let (_, message) = f
            .write_with("/workspace/a", &big, append)
            .await
            .unwrap_err();
        assert_eq!(message, format!("/workspace/a: {STORAGE_FULL}"));
        let now = f.read("/workspace/a").await.unwrap();
        assert!(now == old, "append {append}: {} bytes", now.len());
        f.write_with("/workspace/new", &big, append)
            .await
            .unwrap_err();
        assert!(!f.vfs_dir().join("workspace/new").exists());
        assert_eq!(staged(&f), Vec::<String>::new());
    }
}
