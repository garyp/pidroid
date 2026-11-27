//! The locked-down SQLite host facade (Task 7, Review Focus 1).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use pidroid_core::policy::{AuditKind, RecordingSink};
use pidroid_core::runtime::{HostFn, Message};
use pidroid_core::storage::SqliteHost;
use serde_json::{json, Value};

struct Db {
    host: Arc<SqliteHost>,
    fns: HashMap<String, HostFn>,
    dir: tempfile::TempDir,
    audit: Arc<RecordingSink>,
}

impl Db {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let audit = Arc::new(RecordingSink::default());
        let host = Arc::new(SqliteHost::new(dir.path().to_path_buf(), audit.clone()));
        let fns = host.clone().host_fns();
        Self {
            host,
            fns,
            dir,
            audit,
        }
    }

    async fn call(&self, name: &str, args: Value) -> Result<Value, String> {
        let (v, bufs) = self.call_bufs(name, args, Vec::new()).await?;
        assert!(bufs.is_empty(), "unexpected buffers");
        Ok(v)
    }

    /// Calls `name` with `bufs` attached; returns the reply's JSON and buffers.
    async fn call_bufs(
        &self,
        name: &str,
        args: Value,
        bufs: Vec<Vec<u8>>,
    ) -> Result<(Value, Vec<Vec<u8>>), String> {
        let f = self
            .fns
            .get(name)
            .unwrap_or_else(|| panic!("no host fn {name}"));
        let out = f(Message {
            json: args.to_string(),
            bufs,
        })
        .await?;
        Ok((serde_json::from_str(&out.json).unwrap(), out.bufs))
    }

    async fn open(&self, name: &str) -> Value {
        self.call("sql_open", json!({"name": name})).await.unwrap()["handle"].clone()
    }

    fn path(&self, file: &str) -> std::path::PathBuf {
        self.dir.path().join(file)
    }
}

fn assert_code(res: Result<Value, String>, code: &str) {
    match res {
        Err(msg) => assert!(
            msg.starts_with(&format!("{code}:")),
            "expected {code}, got {msg}"
        ),
        Ok(v) => panic!("expected {code}, got Ok({v})"),
    }
}

fn exists(p: &Path) -> bool {
    p.exists()
}

#[tokio::test]
async fn attach_denied() {
    let db = Db::new();
    let h = db.open("a.db").await;
    let res = db
        .call(
            "sql_exec",
            json!({"handle": h, "sql": "ATTACH DATABASE 'x.db' AS x"}),
        )
        .await;
    assert_code(res, "SqlDenied");
    // Relative to the process cwd as well as the host directory.
    assert!(!exists(&db.path("x.db")));
    assert!(!exists(Path::new("x.db")));
}

#[tokio::test]
async fn vacuum_into_denied() {
    let db = Db::new();
    let h = db.open("a.db").await;
    db.call(
        "sql_exec",
        json!({"handle": h, "sql": "CREATE TABLE t(x); INSERT INTO t VALUES (1)"}),
    )
    .await
    .unwrap();
    let res = db
        .call(
            "sql_exec",
            json!({"handle": h, "sql": "VACUUM INTO 'y.db'"}),
        )
        .await;
    assert_code(res, "SqlDenied");
    assert!(!exists(&db.path("y.db")));
    assert!(!exists(Path::new("y.db")));
}

#[tokio::test]
async fn load_extension_denied() {
    let db = Db::new();
    let h = db.open("a.db").await;
    let res = db
        .call(
            "sql_all",
            json!({"handle": h, "sql": "SELECT load_extension('z')", "params": []}),
        )
        .await;
    assert_code(res, "SqlDenied");
}

#[tokio::test]
async fn pragma_rules() {
    let db = Db::new();
    let h = db.open("a.db").await;
    assert_code(
        db.call(
            "sql_exec",
            json!({"handle": h, "sql": "PRAGMA journal_mode=DELETE"}),
        )
        .await,
        "SqlDenied",
    );
    db.call(
        "sql_exec",
        json!({"handle": h, "sql": "PRAGMA user_version=3"}),
    )
    .await
    .unwrap();
    let v = db
        .call(
            "sql_get",
            json!({"handle": h, "sql": "PRAGMA user_version", "params": []}),
        )
        .await
        .unwrap();
    assert_eq!(v, json!({"row": {"user_version": 3}}));
}

#[tokio::test]
async fn wal_normal_set() {
    let db = Db::new();
    let h = db.open("w.db").await;
    let direct = rusqlite::Connection::open(db.path("w.db")).unwrap();
    let mode: String = direct
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    // 1 = NORMAL. Read on the host's own connection: synchronous is per connection.
    assert_eq!(
        db.host.synchronous_for_test(h.as_u64().unwrap()).unwrap(),
        1
    );
}

#[tokio::test]
async fn name_validated() {
    let db = Db::new();
    for name in ["../x.db", "x", "X.db", "a/b.db", "", ".db"] {
        assert_code(
            db.call("sql_open", json!({"name": name})).await,
            "BadHandle",
        );
    }
    assert!(!exists(&db.dir.path().join("../x.db")));
    assert_code(
        db.call("sql_exec", json!({"handle": 999, "sql": "SELECT 1"}))
            .await,
        "BadHandle",
    );
}

#[tokio::test]
async fn values_roundtrip() {
    let db = Db::new();
    let h = db.open("v.db").await;
    db.call(
        "sql_exec",
        json!({"handle": h, "sql": "CREATE TABLE t(i, b, n, s, f)"}),
    )
    .await
    .unwrap();
    let big = (1i64 << 60).to_string();
    let (changes, _) = db
        .call_bufs(
            "sql_run_counted",
            json!({"handle": h, "sql": "INSERT INTO t VALUES (?, ?, ?, ?, ?)",
                   "params": [{"$bigint": big}, {"$buf": 0}, null, "é", 1.5]}),
            vec![vec![0, 255]],
        )
        .await
        .unwrap();
    assert_eq!(changes, json!({"changes": 1}));
    let (rows, bufs) = db
        .call_bufs(
            "sql_all",
            json!({"handle": h, "sql": "SELECT * FROM t", "params": []}),
            Vec::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        rows,
        json!({"rows": [{"i": {"$bigint": big}, "b": {"$buf": 0}, "n": null, "s": "é", "f": 1.5}]})
    );
    assert_eq!(bufs, vec![vec![0, 255]]);
    // Safe integers stay plain numbers.
    let row = db
        .call(
            "sql_get",
            json!({"handle": h, "sql": "SELECT ? AS x", "params": [9007199254740991i64]}),
        )
        .await
        .unwrap();
    assert_eq!(row, json!({"row": {"x": 9007199254740991i64}}));
    let none = db
        .call(
            "sql_get",
            json!({"handle": h, "sql": "SELECT 1 WHERE 0", "params": []}),
        )
        .await
        .unwrap();
    assert_eq!(none, json!({"row": null}));
}

#[tokio::test]
async fn transactions_and_close() {
    let db = Db::new();
    let h = db.open("t.db").await;
    db.call("sql_exec", json!({"handle": h, "sql": "CREATE TABLE t(x)"}))
        .await
        .unwrap();
    db.call("sql_begin", json!({"handle": h})).await.unwrap();
    db.call(
        "sql_run",
        json!({"handle": h, "sql": "INSERT INTO t VALUES (?)", "params": [1]}),
    )
    .await
    .unwrap();
    db.call("sql_rollback", json!({"handle": h})).await.unwrap();
    db.call("sql_begin", json!({"handle": h})).await.unwrap();
    db.call(
        "sql_run",
        json!({"handle": h, "sql": "INSERT INTO t VALUES (?)", "params": [2]}),
    )
    .await
    .unwrap();
    db.call("sql_commit", json!({"handle": h})).await.unwrap();
    let rows = db
        .call(
            "sql_all",
            json!({"handle": h, "sql": "SELECT x FROM t", "params": []}),
        )
        .await
        .unwrap();
    assert_eq!(rows, json!({"rows": [{"x": 2}]}));
    assert_code(
        db.call("sql_exec", json!({"handle": h, "sql": "SELEC"}))
            .await,
        "SqlError",
    );
    db.call("sql_close", json!({"handle": h})).await.unwrap();
    assert_code(
        db.call("sql_exec", json!({"handle": h, "sql": "SELECT 1"}))
            .await,
        "BadHandle",
    );
}

// ---- Phase 1a Task 6: audit and the reserved policy name ----

#[tokio::test]
async fn denials_audited() {
    let db = Db::new();
    let h = db.open("a.db").await;
    db.call("sql_exec", json!({"handle": h, "sql": "CREATE TABLE t(x)"}))
        .await
        .unwrap();
    assert!(db.audit.events.lock().unwrap().is_empty());
    let res = db
        .call(
            "sql_exec",
            json!({"handle": h, "sql": "ATTACH DATABASE 'x.db' AS x"}),
        )
        .await;
    assert_code(res, "SqlDenied");
    let events = db.audit.events.lock().unwrap().clone();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].ext, None);
    assert!(
        matches!(&events[0].kind, AuditKind::SqlDenied { db, .. } if db == "a.db"),
        "{events:?}"
    );
}

#[tokio::test]
async fn policy_name_reserved() {
    let db = Db::new();
    assert_code(
        db.call("sql_open", json!({"name": "policy.db"})).await,
        "BadHandle",
    );
    assert!(!exists(&db.path("policy.db")));
}

#[tokio::test]
async fn surfaces_db_reserved() {
    let db = Db::new();
    assert_code(
        db.call("sql_open", json!({"name": "surfaces.db"})).await,
        "BadHandle",
    );
    assert!(!exists(&db.path("surfaces.db")));
}

/// A blob parameter crosses as an attached buffer and comes back as one, byte for byte; a
/// second tag naming the same buffer is not a blob (R5, ruling O5).
#[tokio::test]
async fn blob_roundtrip() {
    let db = Db::new();
    let h = db.open("b.db").await;
    db.call("sql_exec", json!({"handle": h, "sql": "CREATE TABLE t(b)"}))
        .await
        .unwrap();
    let blob: Vec<u8> = (0..1 << 20).map(|i: u32| (i * 31 % 251) as u8).collect();
    db.call_bufs(
        "sql_run",
        json!({"handle": h, "sql": "INSERT INTO t VALUES (?)", "params": [{"$buf": 0}]}),
        vec![blob.clone()],
    )
    .await
    .unwrap();
    let (row, bufs) = db
        .call_bufs(
            "sql_get",
            json!({"handle": h, "sql": "SELECT b FROM t", "params": []}),
            Vec::new(),
        )
        .await
        .unwrap();
    assert_eq!(row, json!({"row": {"b": {"$buf": 0}}}));
    assert_eq!(bufs.len(), 1);
    assert!(bufs[0] == blob, "blob differs");
    let err = db
        .call_bufs(
            "sql_run",
            json!({"handle": h, "sql": "INSERT INTO t VALUES (?), (?)",
                   "params": [{"$buf": 0}, {"$buf": 0}]}),
            vec![vec![1]],
        )
        .await
        .unwrap_err();
    assert!(
        err.starts_with("SqlError: unsupported SQLite value"),
        "{err}"
    );
}

/// Blobs attached to one result are capped at `MAX_CALL_BYTES` while the result is built
/// (fix round 1, Minor 3); host functions without blob parameters refuse buffers (Minor 4).
#[tokio::test]
async fn result_blobs_capped_and_json_ops_refuse_buffers() {
    let db = Db::new();
    let h = db.open("c.db").await;
    db.call("sql_exec", json!({"handle": h, "sql": "CREATE TABLE t(b)"}))
        .await
        .unwrap();
    for _ in 0..3 {
        db.call_bufs(
            "sql_run",
            json!({"handle": h, "sql": "INSERT INTO t VALUES (?)", "params": [{"$buf": 0}]}),
            vec![vec![7; 12 << 20]],
        )
        .await
        .unwrap();
    }
    let err = db
        .call_bufs(
            "sql_all",
            json!({"handle": h, "sql": "SELECT b FROM t"}),
            Vec::new(),
        )
        .await
        .unwrap_err();
    assert!(err.starts_with("LimitExceeded:"), "{err}");
    let (rows, bufs) = db
        .call_bufs(
            "sql_all",
            json!({"handle": h, "sql": "SELECT b FROM t LIMIT 2"}),
            Vec::new(),
        )
        .await
        .unwrap();
    assert_eq!(rows["rows"].as_array().unwrap().len(), 2);
    assert_eq!(bufs.len(), 2);
    for name in ["sql_open", "sql_exec", "sql_begin", "sql_close"] {
        let err = db
            .call_bufs(
                name,
                json!({"handle": h, "name": "d.db", "sql": "SELECT 1"}),
                vec![vec![1]],
            )
            .await
            .unwrap_err();
        assert!(err.starts_with("BadHandle:"), "{name}: {err}");
    }
}

/// Plan 1d Task 1: no plain name reaches a `pidroid:db` file (`<dir>/ext/<namespace>.db`).
#[tokio::test]
async fn ext_names_not_openable_by_name() {
    let db = Db::new();
    std::fs::create_dir_all(db.path("ext")).unwrap();
    for name in ["ext", "ext/notes.db", "ext.db/notes.db", "../ext/notes.db"] {
        assert_code(
            db.call("sql_open", json!({ "name": name })).await,
            "BadHandle",
        );
    }
    // The plain name opens the top-level file, never the namespaced one.
    let h = db.open("notes.db").await;
    db.call("sql_exec", json!({"handle": h, "sql": "CREATE TABLE t(x)"}))
        .await
        .unwrap();
    assert!(exists(&db.path("notes.db")));
    assert!(!exists(&db.path("ext/notes.db")));
}

/// A host without a broker cannot authorize `db:<namespace>`: it refuses every namespace.
#[tokio::test]
async fn namespace_without_broker_refused() {
    let db = Db::new();
    let res = db
        .call("sql_open", json!({"namespace": "notes", "ext": "t"}))
        .await;
    assert_code(res, "CapabilityDenied");
    assert!(!exists(&db.path("ext/notes.db")));
}
