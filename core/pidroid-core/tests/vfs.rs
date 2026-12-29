//! The VFS: mounts, path rules, file operations and fs grants (Phase 1a Task 9, spec §7.4).

use crate::common;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use common::{end_task, lease, test_config};
use pidroid_core::agent::{Agent, AgentConfig};
use pidroid_core::boundary::Bufs;
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{self, Match, Verb};
use pidroid_core::broker::{ApprovalAnswer, GrantScope, GrantSpec, PendingApproval};
use pidroid_core::disk_space::{DiskSpace, RESERVE_BYTES};
use pidroid_core::runtime::{Message, MAX_CALL_BYTES};
use pidroid_core::vfs::{
    DirSharedFs, FsError, SharedEntry, SharedFs, SharedStat, MAX_SHARED_READER_BYTES,
};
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
    /// The provider the agent has: `fs`, counting its calls.
    counting: Arc<Counting>,
    /// The on-disk directory of tree `docs`.
    docs: PathBuf,
    _tree_dir: tempfile::TempDir,
}

impl Shared {
    async fn new() -> Self {
        let tree_dir = tempfile::tempdir().unwrap();
        let docs = tree_dir.path().join("docs");
        std::fs::create_dir(&docs).unwrap();
        let fs = Arc::new(DirSharedFs::new());
        fs.add_tree("docs", docs.clone());
        let counting = Arc::new(Counting {
            inner: fs.clone(),
            calls: AtomicUsize::new(0),
        });
        let provider = counting.clone();
        let f = Fixture::with_config(move |cfg| cfg.shared = Some(provider)).await;
        Self {
            f,
            fs,
            counting,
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

/// A [`SharedFs`] that counts the calls it passes to `inner`.
struct Counting {
    inner: Arc<DirSharedFs>,
    calls: AtomicUsize,
}

impl Counting {
    fn count(&self) {
        self.calls.fetch_add(1, Ordering::SeqCst);
    }
}

impl SharedFs for Counting {
    fn trees(&self) -> Vec<String> {
        self.count();
        self.inner.trees()
    }
    fn stat(&self, tree: &str, rel: &[&str]) -> Result<SharedStat, FsError> {
        self.count();
        self.inner.stat(tree, rel)
    }
    fn list(&self, tree: &str, rel: &[&str]) -> Result<Vec<SharedEntry>, FsError> {
        self.count();
        self.inner.list(tree, rel)
    }
    fn read(&self, tree: &str, rel: &[&str], max: u64) -> Result<Vec<u8>, FsError> {
        self.count();
        self.inner.read(tree, rel, max)
    }
    fn write(&self, tree: &str, rel: &[&str], bytes: &[u8]) -> Result<(), FsError> {
        self.count();
        self.inner.write(tree, rel, bytes)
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
    assert_eq!(s.counting.calls.load(Ordering::SeqCst), 0);
    assert_eq!(std::fs::read(s.docs.join("a.txt")).unwrap(), b"a");
}

/// Fix round 1: in-memory readers hold at most `MAX_SHARED_READER_BYTES` together, checked
/// before the provider reads; closing one gives its bytes back.
#[tokio::test]
async fn shared_reader_memory_is_capped() {
    let s = Shared::new().await;
    s.grant(Verb::Read, "/shared/docs", Mode::Allow);
    let size = MAX_SHARED_READER_BYTES / 2 - 1;
    for name in ["a", "b", "c"] {
        let file = std::fs::File::create(s.docs.join(name)).unwrap();
        file.set_len(size).unwrap();
    }
    let big = std::fs::File::create(s.docs.join("big")).unwrap();
    big.set_len((32 << 20) + 1).unwrap();
    let open = |name: &str| {
        s.f.call(
            "vfs_open_reader",
            json!({"path": format!("/shared/docs/{name}"), "noFollow": false}),
        )
    };
    assert_err(open("big").await, "invalid", "LimitExceeded");
    let a = open("a").await.unwrap()["id"].clone();
    open("b").await.unwrap();
    let before = s.counting.calls.load(Ordering::SeqCst);
    assert_err(open("c").await, "invalid", "LimitExceeded");
    // Only the stat: the provider never read the file that did not fit.
    assert_eq!(s.counting.calls.load(Ordering::SeqCst), before + 1);
    s.f.call("vfs_reader_close", json!({ "id": a }))
        .await
        .unwrap();
    let c = open("c").await.unwrap()["id"].clone();
    let info =
        s.f.call("vfs_reader_info", json!({ "id": c }))
            .await
            .unwrap();
    assert_eq!(info["size"], size);
}

/// A [`SharedFs`] that states a 1-byte file but reads back more than `max` (a misbehaving
/// provider).
struct Oversized(Arc<DirSharedFs>);

impl SharedFs for Oversized {
    fn trees(&self) -> Vec<String> {
        self.0.trees()
    }
    fn stat(&self, tree: &str, rel: &[&str]) -> Result<SharedStat, FsError> {
        let mut s = self.0.stat(tree, rel)?;
        s.size = 1;
        Ok(s)
    }
    fn list(&self, tree: &str, rel: &[&str]) -> Result<Vec<SharedEntry>, FsError> {
        self.0.list(tree, rel)
    }
    fn read(&self, _tree: &str, _rel: &[&str], max: u64) -> Result<Vec<u8>, FsError> {
        Ok(vec![0u8; max as usize + 1])
    }
    fn write(&self, tree: &str, rel: &[&str], bytes: &[u8]) -> Result<(), FsError> {
        self.0.write(tree, rel, bytes)
    }
    fn mkdir(&self, tree: &str, rel: &[&str]) -> Result<(), FsError> {
        self.0.mkdir(tree, rel)
    }
    fn remove(&self, tree: &str, rel: &[&str], recursive: bool) -> Result<(), FsError> {
        self.0.remove(tree, rel, recursive)
    }
}

/// Task 9 (Task 4 review): the per-file cap holds even when the provider returns more than it
/// was asked for.
#[tokio::test]
async fn shared_read_refuses_an_oversized_provider_result() {
    let tree_dir = tempfile::tempdir().unwrap();
    let fs = Arc::new(DirSharedFs::new());
    fs.add_tree("docs", tree_dir.path().to_path_buf());
    std::fs::write(tree_dir.path().join("a.txt"), b"a").unwrap();
    let provider = Arc::new(Oversized(fs));
    let f = Fixture::with_config(move |cfg| cfg.shared = Some(provider)).await;
    f.agent
        .grants()
        .set(read_grant("/shared/docs", Mode::Allow, GrantScope::Always))
        .unwrap();
    assert_err(
        f.read("/shared/docs/a.txt").await,
        "invalid",
        "LimitExceeded",
    );
}

/// Task 9 (Task 4 review): a runtime restart closes the `/shared` readers of the old runtime and
/// gives their bytes back, even while something still holds the old VFS.
#[tokio::test]
async fn shared_readers_closed_on_restart() {
    let s = Shared::new().await;
    s.grant(Verb::Read, "/shared/docs", Mode::Allow);
    let size = MAX_SHARED_READER_BYTES / 2 - 1;
    for name in ["a", "b"] {
        let file = std::fs::File::create(s.docs.join(name)).unwrap();
        file.set_len(size).unwrap();
    }
    let open = |name: &str| {
        s.f.call(
            "vfs_open_reader",
            json!({"path": format!("/shared/docs/{name}"), "noFollow": false}),
        )
    };
    let a = open("a").await.unwrap()["id"].clone();
    // Holds the old runtime's VFS past the restart.
    let old_info = s.f.agent.debug_host_fn("vfs_reader_info").await.unwrap();
    s.f.agent.debug_poison_runtime().await.unwrap();
    let out = old_info(Message::json(json!({ "id": a }).to_string()))
        .await
        .unwrap();
    let v: Value = serde_json::from_str(&out.json).unwrap();
    assert_eq!(v["ok"], json!(false), "{v}");
    assert_eq!(v["error"]["code"], "invalid", "{v}");
    // The new runtime has the whole budget.
    open("a").await.unwrap();
    open("b").await.unwrap();
}

/// A [`SharedFs`] whose reads wait until [`Gated::open`]; counts the reads started and records
/// the `max` each was given. With `stated`, `stat` reports that size for every file (SAF
/// reports 0 when it does not know).
struct Gated {
    inner: Arc<DirSharedFs>,
    stated: Option<u64>,
    reads: AtomicUsize,
    maxes: std::sync::Mutex<Vec<u64>>,
    open: std::sync::Mutex<bool>,
    opened: std::sync::Condvar,
}

impl Gated {
    fn new(inner: Arc<DirSharedFs>, stated: Option<u64>, open: bool) -> Arc<Self> {
        Arc::new(Self {
            inner,
            stated,
            reads: AtomicUsize::new(0),
            maxes: std::sync::Mutex::new(Vec::new()),
            open: std::sync::Mutex::new(open),
            opened: std::sync::Condvar::new(),
        })
    }

    fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.opened.notify_all();
    }
}

impl SharedFs for Gated {
    fn trees(&self) -> Vec<String> {
        self.inner.trees()
    }
    fn stat(&self, tree: &str, rel: &[&str]) -> Result<SharedStat, FsError> {
        let mut s = self.inner.stat(tree, rel)?;
        if let Some(size) = self.stated.filter(|_| !rel.is_empty()) {
            s.size = size;
        }
        Ok(s)
    }
    fn list(&self, tree: &str, rel: &[&str]) -> Result<Vec<SharedEntry>, FsError> {
        self.inner.list(tree, rel)
    }
    fn read(&self, tree: &str, rel: &[&str], max: u64) -> Result<Vec<u8>, FsError> {
        self.maxes.lock().unwrap().push(max);
        self.reads.fetch_add(1, Ordering::SeqCst);
        let mut open = self.open.lock().unwrap();
        while !*open {
            open = self.opened.wait(open).unwrap();
        }
        drop(open);
        self.inner.read(tree, rel, max)
    }
    fn write(&self, tree: &str, rel: &[&str], bytes: &[u8]) -> Result<(), FsError> {
        self.inner.write(tree, rel, bytes)
    }
    fn mkdir(&self, tree: &str, rel: &[&str]) -> Result<(), FsError> {
        self.inner.mkdir(tree, rel)
    }
    fn remove(&self, tree: &str, rel: &[&str], recursive: bool) -> Result<(), FsError> {
        self.inner.remove(tree, rel, recursive)
    }
}

/// Tree `docs` over `dir`.
fn docs_tree(dir: &tempfile::TempDir) -> Arc<DirSharedFs> {
    let inner = Arc::new(DirSharedFs::new());
    inner.add_tree("docs", dir.path().to_path_buf());
    inner
}

/// An agent whose `/shared` is `gated`, with reads of `/shared/docs` allowed.
async fn gated_fixture(gated: &Arc<Gated>) -> Fixture {
    let provider = gated.clone();
    let f = Fixture::with_config(move |cfg| cfg.shared = Some(provider)).await;
    f.agent
        .grants()
        .set(read_grant("/shared/docs", Mode::Allow, GrantScope::Always))
        .unwrap();
    f
}

/// Opens `/shared/docs/<name>` with `open_fn` in a task; its result is Durable's shape.
fn spawn_open(
    open_fn: &pidroid_core::runtime::HostFn,
    name: &str,
) -> tokio::task::JoinHandle<Value> {
    let open_fn = open_fn.clone();
    let msg = Message::json(
        json!({"path": format!("/shared/docs/{name}"), "noFollow": false}).to_string(),
    );
    tokio::spawn(async move {
        let out = open_fn(msg).await.unwrap();
        serde_json::from_str::<Value>(&out.json).unwrap()
    })
}

/// Waits (at most 10 s) until `done` of `tasks` have finished and `gated` has started `reads`
/// reads; returns whether it happened, opening the gate either way (so a failure leaves no
/// read blocked).
async fn held(
    gated: &Gated,
    tasks: &[tokio::task::JoinHandle<Value>],
    done: usize,
    reads: usize,
) -> bool {
    let ok = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let finished = tasks.iter().filter(|t| t.is_finished()).count();
            if finished == done && gated.reads.load(Ordering::SeqCst) == reads {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .is_ok();
    gated.open();
    ok
}

/// Durable's result shape is a `LimitExceeded` refusal.
fn is_limit_exceeded(v: &Value) -> bool {
    v["ok"] == json!(false)
        && v["error"]["code"] == "invalid"
        && v["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("LimitExceeded"))
}

/// Task 2 (1b): concurrent `/shared` opens reserve their stated size before the provider
/// reads, so the reader budget holds while reads are in flight: of four 32 MiB opens under the
/// 64 MiB budget, two read and two are refused at once. Closing gives every byte back.
#[tokio::test]
async fn concurrent_shared_reads_reserve_first() {
    let tree_dir = tempfile::tempdir().unwrap();
    let size = MAX_SHARED_READER_BYTES / 2;
    for name in ["a", "b", "c", "d"] {
        let file = std::fs::File::create(tree_dir.path().join(name)).unwrap();
        file.set_len(size).unwrap();
    }
    let gated = Gated::new(docs_tree(&tree_dir), None, false);
    let f = gated_fixture(&gated).await;
    let open_fn = f.agent.debug_host_fn("vfs_open_reader").await.unwrap();
    let open = |name: &str| spawn_open(&open_fn, name);
    let tasks: Vec<_> = ["a", "b", "c", "d"].into_iter().map(open).collect();
    // Two refusals while two reads are still held at the gate.
    assert!(
        held(&gated, &tasks, 2, 2).await,
        "reads started: {}",
        gated.reads.load(Ordering::SeqCst)
    );
    let mut ids = Vec::new();
    let mut limited = 0;
    for t in tasks {
        let v = t.await.unwrap();
        if v["ok"] == json!(true) {
            ids.push(v["value"]["id"].clone());
        } else {
            assert!(is_limit_exceeded(&v), "{v}");
            limited += 1;
        }
    }
    assert_eq!((ids.len(), limited), (2, 2));
    assert_eq!(gated.reads.load(Ordering::SeqCst), 2);
    for id in ids {
        f.call("vfs_reader_close", json!({ "id": id }))
            .await
            .unwrap();
    }
    // The whole budget is free again: two more 32 MiB readers fit.
    for name in ["c", "d"] {
        let v = open(name).await.unwrap();
        assert_eq!(v["ok"], json!(true), "{v}");
    }
}

/// Task 2 review (I2): a provider that states no size (SAF reports 0 when it does not know)
/// gets the whole per-file cap reserved before it reads, and is never asked for more: of three
/// concurrent opens, two reserve 32 MiB each and the third is refused at once. Each reader then
/// holds only its real length.
#[tokio::test]
async fn shared_unknown_size_reserves_the_cap() {
    let tree_dir = tempfile::tempdir().unwrap();
    for name in ["a", "b", "c", "d"] {
        std::fs::write(tree_dir.path().join(name), vec![7u8; 1024]).unwrap();
    }
    let gated = Gated::new(docs_tree(&tree_dir), Some(0), false);
    let f = gated_fixture(&gated).await;
    let open_fn = f.agent.debug_host_fn("vfs_open_reader").await.unwrap();
    let tasks: Vec<_> = ["a", "b", "c"]
        .into_iter()
        .map(|n| spawn_open(&open_fn, n))
        .collect();
    assert!(
        held(&gated, &tasks, 1, 2).await,
        "reads started: {}",
        gated.reads.load(Ordering::SeqCst)
    );
    let mut ok = 0;
    for t in tasks {
        let v = t.await.unwrap();
        if v["ok"] == json!(true) {
            let info = f
                .call("vfs_reader_info", json!({ "id": v["value"]["id"] }))
                .await
                .unwrap();
            assert_eq!(info["size"], 1024);
            ok += 1;
        } else {
            assert!(is_limit_exceeded(&v), "{v}");
        }
    }
    assert_eq!(ok, 2);
    // Resized to their real lengths, the two readers leave room for another 32 MiB reservation.
    let v = spawn_open(&open_fn, "d").await.unwrap();
    assert_eq!(v["ok"], json!(true), "{v}");
    let max_read = MAX_SHARED_READER_BYTES / 2;
    assert!(
        gated.maxes.lock().unwrap().iter().all(|m| *m == max_read),
        "{:?}",
        gated.maxes.lock().unwrap()
    );
}

/// Task 2 review (I2): the provider is asked for no more than the stated size reserved, so a
/// file larger than it states is `LimitExceeded`, never read past its reservation.
#[tokio::test]
async fn shared_read_stops_at_the_stated_size() {
    let tree_dir = tempfile::tempdir().unwrap();
    std::fs::write(tree_dir.path().join("a"), vec![7u8; 1024]).unwrap();
    let gated = Gated::new(docs_tree(&tree_dir), Some(10), true);
    let f = gated_fixture(&gated).await;
    assert_err(f.read("/shared/docs/a").await, "invalid", "LimitExceeded");
    assert_eq!(*gated.maxes.lock().unwrap(), [10]);
}

/// Task 2 review (I3): a grep of a `/shared` file reserves its bytes from the reader budget
/// while it reads, and gives them back after.
#[tokio::test]
async fn shared_grep_reserves_while_reading() {
    let tree_dir = tempfile::tempdir().unwrap();
    let size = MAX_SHARED_READER_BYTES / 2;
    for name in ["a", "b"] {
        let file = std::fs::File::create(tree_dir.path().join(name)).unwrap();
        file.set_len(size).unwrap();
    }
    std::fs::write(tree_dir.path().join("notes.txt"), b"one\ntwo needle\n").unwrap();
    let gated = Gated::new(docs_tree(&tree_dir), None, true);
    let f = gated_fixture(&gated).await;
    let grep = || {
        f.call(
            "vfs_grep_file",
            json!({"path": "/shared/docs/notes.txt", "pattern": "needle", "maxMatches": 5}),
        )
    };
    let open_fn = f.agent.debug_host_fn("vfs_open_reader").await.unwrap();
    let a = spawn_open(&open_fn, "a").await.unwrap();
    let b = spawn_open(&open_fn, "b").await.unwrap();
    assert_eq!(
        (a["ok"].clone(), b["ok"].clone()),
        (json!(true), json!(true))
    );
    // The budget is full: the grep leaves the file out, before the provider reads.
    let reads = gated.reads.load(Ordering::SeqCst);
    assert_eq!(grep().await.unwrap(), json!({"skipped": "busy"}));
    assert_eq!(gated.reads.load(Ordering::SeqCst), reads);
    f.call("vfs_reader_close", json!({ "id": a["value"]["id"] }))
        .await
        .unwrap();
    let found = grep().await.unwrap();
    assert!(found.to_string().contains("needle"), "{found}");
    // The grep gave its bytes back: a 32 MiB reader fits again.
    let a = spawn_open(&open_fn, "a").await.unwrap();
    assert_eq!(a["ok"], json!(true), "{a}");
}

/// A `/shared` grep of a file over 1 MiB searches it; only a file over what the provider reads
/// whole (32 MiB) is left out.
#[tokio::test]
async fn shared_grep_searches_up_to_the_read_cap() {
    let tree_dir = tempfile::tempdir().unwrap();
    let text = format!("{}needle\n", "hay\n".repeat(600_000));
    std::fs::write(tree_dir.path().join("big.txt"), text).unwrap();
    let huge = std::fs::File::create(tree_dir.path().join("huge")).unwrap();
    huge.set_len(MAX_SHARED_READER_BYTES / 2 + 1).unwrap();
    let gated = Gated::new(docs_tree(&tree_dir), None, true);
    let f = gated_fixture(&gated).await;
    let grep = |name: &str| {
        let args =
            json!({"path": format!("/shared/docs/{name}"), "pattern": "needle", "maxMatches": 5});
        f.call("vfs_grep_file", args)
    };
    let found = grep("big.txt").await.unwrap();
    assert_eq!(found["lines"][0]["line"], 600_001, "{found}");
    assert_eq!(grep("huge").await.unwrap(), json!({"skipped": "large"}));
}

/// A provider that states size 0 (empty, or unknown) costs a grep a small reservation, and only
/// a file that turns out larger asks for the whole read; with no room for that, the file is left
/// out rather than failing the search.
#[tokio::test]
async fn shared_grep_of_an_unsized_file_fits_beside_readers() {
    let tree_dir = tempfile::tempdir().unwrap();
    for (name, size) in [("a", MAX_SHARED_READER_BYTES / 2), ("b", 1 << 20)] {
        let file = std::fs::File::create(tree_dir.path().join(name)).unwrap();
        file.set_len(size).unwrap();
    }
    std::fs::write(tree_dir.path().join("empty"), b"").unwrap();
    std::fs::write(tree_dir.path().join("small"), b"needle\n").unwrap();
    let text = format!("{}needle\n", "hay\n".repeat(100_000));
    std::fs::write(tree_dir.path().join("larger"), text).unwrap();
    let gated = Gated::new(docs_tree(&tree_dir), Some(0), true);
    let f = gated_fixture(&gated).await;
    let grep = |name: &str| {
        let args =
            json!({"path": format!("/shared/docs/{name}"), "pattern": "needle", "maxMatches": 5});
        f.call("vfs_grep_file", args)
    };
    let found = grep("larger").await.unwrap();
    assert_eq!(found["lines"][0]["line"], 100_001, "{found}");
    // 33 MiB held: less than a whole read is left.
    let open_fn = f.agent.debug_host_fn("vfs_open_reader").await.unwrap();
    for name in ["a", "b"] {
        let v = spawn_open(&open_fn, name).await.unwrap();
        assert_eq!(v["ok"], json!(true), "{v}");
    }
    assert_eq!(grep("empty").await.unwrap()["matches"], 0);
    assert_eq!(grep("small").await.unwrap()["matches"], 1);
    assert_eq!(grep("larger").await.unwrap(), json!({"skipped": "busy"}));
}

/// `maxMatches: 0` asks only whether the file matches: `more`, with no lines.
#[tokio::test]
async fn grep_for_no_matches_says_whether_one_exists() {
    let tree_dir = tempfile::tempdir().unwrap();
    std::fs::write(tree_dir.path().join("a"), "hay\nneedle\n").unwrap();
    std::fs::write(tree_dir.path().join("b"), "hay\n").unwrap();
    let gated = Gated::new(docs_tree(&tree_dir), None, true);
    let f = gated_fixture(&gated).await;
    for (name, more) in [("a", true), ("b", false)] {
        let args =
            json!({"path": format!("/shared/docs/{name}"), "pattern": "needle", "maxMatches": 0});
        let found = f.call("vfs_grep_file", args).await.unwrap();
        assert_eq!(found["more"], more, "{found}");
        assert_eq!(found["matches"], 0, "{found}");
        assert_eq!(found["lines"], json!([]), "{found}");
    }
}

/// Stop reaches a search of one file: a grep whose call is aborted while it works ends without
/// searching.
#[tokio::test]
async fn an_aborted_grep_stops_searching() {
    let tree_dir = tempfile::tempdir().unwrap();
    std::fs::write(tree_dir.path().join("a"), "needle\n").unwrap();
    let gated = Gated::new(docs_tree(&tree_dir), None, false);
    let f = gated_fixture(&gated).await;
    let grep_fn = f.agent.debug_host_fn("vfs_grep_file").await.unwrap();
    let msg = Message::json(
        json!({"path": "/shared/docs/a", "pattern": "needle", "maxMatches": 5, "abortId": "stop-1"})
            .to_string(),
    );
    let task = tokio::spawn(async move {
        let out = grep_fn(msg).await.unwrap();
        serde_json::from_str::<Value>(&out.json).unwrap()
    });
    let reading = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while gated.reads.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    let abort = f.agent.debug_host_fn("broker_abort").await.unwrap();
    abort(Message::json(json!({"id": "stop-1"}).to_string()))
        .await
        .unwrap();
    gated.open();
    reading.expect("the grep reads");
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
