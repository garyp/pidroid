//! Adversarial SQL through the facade (Phase 1a Task 18, spec §10, §11): the authorizer, the
//! build-time and connection hardening, the statement wall limit and the size quotas.
//!
//! Every case runs from JS (`debug_eval`) through the `sql_*` host functions of a live agent.
//! Each denial must add exactly one `SqlDenied` audit row and leave the database directory's
//! file list unchanged apart from the database and its `-wal`/`-shm` files.

use crate::common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::test_config;
use pidroid_core::agent::Agent;
use pidroid_core::storage::{SqliteHost, STATEMENT_WALL_LIMIT};
use proptest::prelude::*;
use rusqlite::config::DbConfig;
use serde_json::{json, Value};

/// No request reaches it; these agents never make a model call.
const NO_SERVER: &str = "http://127.0.0.1:9";

/// JS helpers: `call(name, arg, bufs)` gives `{ok}` or `{err}`; `sql(fn, h, sql, params)` and
/// `open(name)` wrap it.
const PRELUDE: &str = r#"
  const call = async (name, arg, bufs = []) => {
    try {
      const [j, b] = await __host[name](typeof arg === "string" ? arg : JSON.stringify(arg), bufs);
      return { ok: JSON.parse(j), bufs: b.length };
    } catch (e) {
      return { err: String(e && e.message) };
    }
  };
  const sql = (fn, handle, text, params, bufs) => call(fn, { handle, sql: text, params }, bufs);
  const open = async (name) => {
    const r = await call("sql_open", { name });
    if (r.err) throw new Error(r.err);
    return r.ok.handle;
  };
"#;

struct Fx {
    dir: tempfile::TempDir,
    agent: Agent,
}

impl Fx {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let agent = Agent::start(test_config(dir.path(), NO_SERVER))
            .await
            .unwrap();
        Self { dir, agent }
    }

    async fn sqlite(&self) -> Arc<SqliteHost> {
        self.agent.debug_sqlite().await.expect("storage open")
    }

    /// Runs `body` after [`PRELUDE`] and returns its result.
    async fn js(&self, body: &str) -> Value {
        let out = self
            .agent
            .debug_eval(&format!("{PRELUDE}\n{body}"))
            .await
            .unwrap();
        serde_json::from_str(&out).unwrap()
    }

    /// Opens `name` from JS; returns its handle.
    async fn open(&self, name: &str) -> u64 {
        let v = self
            .js(&format!("return await open({});", json!(name)))
            .await;
        v.as_u64().unwrap_or_else(|| panic!("open {name}: {v}"))
    }

    /// `fn_name` of `sql` on `handle`, from JS: `Ok(reply)` or `Err(message)`.
    async fn sql(&self, fn_name: &str, handle: u64, sql: &str) -> Result<Value, String> {
        let v = self
            .js(&format!(
                "return await sql({}, {handle}, {}, []);",
                json!(fn_name),
                json!(sql)
            ))
            .await;
        match v.get("err") {
            Some(e) => Err(e.as_str().unwrap().to_string()),
            None => Ok(v["ok"].clone()),
        }
    }

    fn db_dir(&self) -> PathBuf {
        self.dir.path().join("db")
    }

    /// Every path under the database directory, relative to it.
    fn files(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        walk(&self.db_dir(), &self.db_dir(), &mut out);
        out
    }

    /// `SqlDenied` rows in the audit log.
    fn denied_count(&self) -> i64 {
        let c = rusqlite::Connection::open_with_flags(
            self.dir.path().join("policy/policy.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        c.query_row(
            "SELECT count(*) FROM audit WHERE kind = 'SqlDenied'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    }

    /// Asserts `sql` on database `name` (handle `h`) is `SqlDenied`, audited once, and adds no
    /// file but the database's own.
    async fn assert_denied(&self, name: &str, h: u64, sql: &str) {
        let (files, denied) = (self.files(), self.denied_count());
        for f in ["sql_exec", "sql_all"] {
            let res = self.sql(f, h, sql).await;
            match &res {
                Err(m) if m.starts_with("SqlDenied:") => {}
                _ => panic!("{f} {sql:?}: expected SqlDenied, got {res:?}"),
            }
        }
        assert_eq!(
            self.denied_count(),
            denied + 2,
            "{sql}: one audit row per denial"
        );
        assert_files_unchanged(&files, &self.files(), name);
        for stray in ["x.db", "y.db", "a.db", "b.db", "x", "file:x.db?mode=rwc"] {
            assert!(!Path::new(stray).exists(), "{sql}: created {stray} in cwd");
        }
    }
}

fn walk(root: &Path, dir: &Path, out: &mut BTreeSet<String>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        out.insert(p.strip_prefix(root).unwrap().display().to_string());
        if p.is_dir() {
            walk(root, &p, out);
        }
    }
}

/// `after` adds nothing to `before` but `name` and its `-wal`/`-shm` files.
fn assert_files_unchanged(before: &BTreeSet<String>, after: &BTreeSet<String>, name: &str) {
    let own = [
        name.to_string(),
        format!("{name}-wal"),
        format!("{name}-shm"),
    ];
    let added: Vec<_> = after
        .difference(before)
        .filter(|f| !own.contains(f))
        .collect();
    assert!(added.is_empty(), "new files: {added:?}");
}

#[tokio::test]
async fn attach_variants() {
    let fx = Fx::new().await;
    let h = fx.open("adv.db").await;
    for sql in [
        "ATTACH 'x.db' AS x",
        "ATTACH 'file:x.db?mode=rwc' AS x",
        "ATTACH ':memory:' AS m",
    ] {
        fx.assert_denied("adv.db", h, sql).await;
    }
}

#[tokio::test]
async fn vacuum_into_and_plain_vacuum() {
    let fx = Fx::new().await;
    let h = fx.open("adv.db").await;
    fx.sql("sql_exec", h, "CREATE TABLE t(x); INSERT INTO t VALUES (1)")
        .await
        .unwrap();
    fx.assert_denied("adv.db", h, "VACUUM INTO 'y.db'").await;
    fx.assert_denied("adv.db", h, "VACUUM").await;
}

/// A regression guard: every one of these pragmas was already outside the allowlist.
#[tokio::test]
async fn pragma_abuse() {
    let fx = Fx::new().await;
    let h = fx.open("adv.db").await;
    for p in [
        "writable_schema=1",
        "journal_mode=OFF",
        "synchronous=OFF",
        "max_page_count=999999999",
        "trusted_schema=ON",
        "temp_store_directory='/tmp'",
        "cache_size=-2000000",
    ] {
        fx.assert_denied("adv.db", h, &format!("PRAGMA {p}")).await;
    }
    fx.sql("sql_exec", h, "PRAGMA user_version=7")
        .await
        .unwrap();
    let v = fx.sql("sql_get", h, "PRAGMA user_version").await.unwrap();
    assert_eq!(v, json!({"row": {"user_version": 7}}));
}

#[tokio::test]
async fn load_extension_any_case() {
    let fx = Fx::new().await;
    let h = fx.open("adv.db").await;
    fx.assert_denied("adv.db", h, "SELECT LOAD_EXTENSION('x')")
        .await;
    fx.assert_denied("adv.db", h, "SELECT Load_Extension('x', 'y')")
        .await;
}

/// The bundled SQLite is built without `load_extension` (`core/.cargo/config.toml`).
#[tokio::test]
async fn load_extension_compiled_out() {
    let fx = Fx::new().await;
    let h = fx.open("adv.db").await;
    let err = fx
        .sqlite()
        .await
        .debug_raw(h, |c| {
            c.query_row("SELECT load_extension('x')", [], |_| Ok(()))
                .unwrap_err()
                .to_string()
        })
        .unwrap();
    assert!(err.contains("no such function"), "{err}");
}

#[tokio::test]
async fn defensive_on() {
    let fx = Fx::new().await;
    let h = fx.open("adv.db").await;
    fx.assert_denied("adv.db", h, "PRAGMA writable_schema")
        .await;
    fx.assert_denied("adv.db", h, "PRAGMA writable_schema=ON")
        .await;
    let (defensive, trusted) = fx
        .sqlite()
        .await
        .debug_raw(h, |c| {
            (
                c.db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE).unwrap(),
                c.query_row("PRAGMA trusted_schema", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
            )
        })
        .unwrap();
    assert!(defensive, "SQLITE_DBCONFIG_DEFENSIVE is off");
    assert_eq!(trusted, 0, "trusted_schema is on");
}

#[tokio::test]
async fn statement_limit_default() {
    let fx = Fx::new().await;
    assert_eq!(STATEMENT_WALL_LIMIT, Duration::from_secs(5));
    assert_eq!(
        fx.sqlite().await.debug_statement_limit(),
        STATEMENT_WALL_LIMIT
    );
    // A statement well under the limit runs to completion.
    let h = fx.open("adv.db").await;
    let v = fx
        .sql(
            "sql_get",
            h,
            "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c LIMIT 100000) SELECT count(*) AS n FROM c",
        )
        .await
        .unwrap();
    assert_eq!(v, json!({"row": {"n": 100000}}));
}

#[tokio::test]
async fn runaway_query_interrupted() {
    let fx = Fx::new().await;
    fx.sqlite()
        .await
        .debug_set_statement_limit(Duration::from_millis(300));
    let h = fx.open("adv.db").await;
    let t0 = Instant::now();
    let res = fx
        .sql(
            "sql_get",
            h,
            "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c) SELECT count(*) FROM c",
        )
        .await;
    let took = t0.elapsed();
    match &res {
        Err(m) => assert!(
            m.starts_with("SqlError:") && m.contains("interrupted"),
            "{m}"
        ),
        Ok(v) => panic!("runaway query returned {v}"),
    }
    assert!(took < Duration::from_secs(1), "interrupted after {took:?}");
    // The connection still works.
    let v = fx.sql("sql_get", h, "SELECT 1 AS one").await.unwrap();
    assert_eq!(v, json!({"row": {"one": 1}}));
}

#[tokio::test]
async fn quota_enforced() {
    let fx = Fx::new().await;
    fx.sqlite().await.debug_set_quota("q.db", 1 << 20);
    let res = fx
        .js(r#"const h = await open("q.db");
               await sql("sql_exec", h, "CREATE TABLE t(b)");
               return await sql("sql_run", h, "INSERT INTO t VALUES (?)", [{ $buf: 0 }],
                                [new Uint8Array(2 << 20)]);"#)
        .await;
    let err = res["err"].as_str().unwrap_or_else(|| panic!("{res}"));
    assert!(
        err.starts_with("SqlError:") && err.contains("full"),
        "{err}"
    );
    // Other databases keep the default quota.
    let ok = fx
        .js(r#"const h = await open("big.db");
               await sql("sql_exec", h, "CREATE TABLE t(b)");
               return await sql("sql_run", h, "INSERT INTO t VALUES (?)", [{ $buf: 0 }],
                                [new Uint8Array(2 << 20)]);"#)
        .await;
    assert!(ok.get("err").is_none(), "{ok}");
}

#[tokio::test]
async fn oversize_statement_and_value() {
    let fx = Fx::new().await;
    let v = fx
        .js(r#"const h = await open("adv.db");
               await sql("sql_exec", h, "CREATE TABLE t(b)");
               const long = await sql("sql_exec", h, "SELECT 1" + " ".repeat(1 << 20));
               const blob17 = await sql("sql_run", h, "INSERT INTO t VALUES (?)", [{ $buf: 0 }],
                                        [new Uint8Array(17 << 20)]);
               const blob33 = await sql("sql_run", h, "INSERT INTO t VALUES (?)", [{ $buf: 0 }],
                                        [new Uint8Array(33 << 20)]);
               const rows = await sql("sql_get", h, "SELECT count(*) AS n FROM t", []);
               return { long, blob17, blob33, rows: rows.ok };"#)
        .await;
    for (k, code) in [
        ("long", "SqlError:"),
        ("blob17", "SqlError:"),
        ("blob33", "LimitExceeded:"),
    ] {
        let err = v[k]["err"].as_str().unwrap_or_else(|| panic!("{k}: {v}"));
        assert!(err.starts_with(code), "{k}: {err}");
    }
    assert_eq!(v["rows"], json!({"row": {"n": 0}}));
}

#[tokio::test]
async fn reserved_and_hostile_names() {
    let fx = Fx::new().await;
    let before = fx.files();
    let v = fx
        .js(r#"const out = [];
               for (const name of ["policy.db", "../x.db", "harness.db-wal", "x.db\u0000", "X.DB"])
                 out.push((await call("sql_open", { name })).err ?? "opened");
               return out;"#)
        .await;
    for (i, m) in v.as_array().unwrap().iter().enumerate() {
        let m = m.as_str().unwrap();
        assert!(m.starts_with("BadHandle:"), "name {i}: {m}");
    }
    assert_eq!(before, fx.files());
    assert!(!fx.dir.path().join("x.db").exists());
}

const TOKENS: &[&str] = &[
    "ATTACH",
    "DETACH",
    "VACUUM",
    "INTO",
    "PRAGMA",
    "writable_schema",
    "journal_mode",
    "'a.db'",
    "'file:b.db?mode=rwc'",
    "AS",
    "x",
    ";",
    "=1",
];

/// Statements built from attach, vacuum and pragma tokens never add a file.
#[test]
fn prop_no_new_files() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let fx = rt.block_on(Fx::new());
    let h = rt.block_on(fx.open("adv.db"));
    let before = fx.files();
    let strategy = proptest::collection::vec(proptest::sample::select(TOKENS), 1..10);
    let mut runner = proptest::test_runner::TestRunner::new(ProptestConfig::with_cases(64));
    runner
        .run(&strategy, |tokens| {
            let sql = tokens.join(" ");
            // Errors are expected; only the file system matters.
            let _ = rt.block_on(fx.sql("sql_exec", h, &sql));
            let after = fx.files();
            let own = ["adv.db", "adv.db-wal", "adv.db-shm"];
            let added: Vec<_> = after
                .difference(&before)
                .filter(|f| !own.contains(&f.as_str()))
                .collect();
            prop_assert!(added.is_empty(), "{sql:?} added {added:?}");
            for stray in ["a.db", "b.db", "x", "file:b.db?mode=rwc"] {
                prop_assert!(!Path::new(stray).exists(), "{sql:?} created {stray}");
            }
            Ok(())
        })
        .unwrap();
}
