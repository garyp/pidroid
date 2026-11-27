//! Locked-down SQLite for the agent runtime's Durable storage.
//!
//! JS never names a path: it opens a database by a plain file name inside the host's
//! directory and gets a numeric handle back. Each connection is configured first
//! (`journal_mode=WAL`, `synchronous=NORMAL`, no attached databases, length limits) and only
//! then gets the [`authorizer`], which denies `ATTACH`/`DETACH` (and so `VACUUM INTO`),
//! `load_extension` and every pragma outside a short allowlist.
//!
//! Host functions (see [`SqliteHost::host_fns`]):
//!
//! | Function | Arguments | Result |
//! |---|---|---|
//! | `sql_open` | `{name}` or `{namespace, ext, call?}` | `{handle}` |
//! | `sql_exec` | `{handle, sql}` | `{}` |
//! | `sql_run` | `{handle, sql, params}` | `{}` |
//! | `sql_run_counted` | `{handle, sql, params}` | `{changes}` |
//! | `sql_get` | `{handle, sql, params}` | `{row \| null}` |
//! | `sql_all` | `{handle, sql, params}` | `{rows}` |
//! | `sql_begin` | `{handle}` | `{}` (`BEGIN IMMEDIATE`) |
//! | `sql_commit` | `{handle}` | `{}` |
//! | `sql_rollback` | `{handle}` | `{}` |
//! | `sql_close` | `{handle}` | `{}` |
//!
//! Rows are objects keyed by column name. Values use the boundary encoding: integers outside
//! ±(2^53 - 1) as `{"$bigint"}`, blobs as attached buffers (`{"$buf": i}`), in parameters and in
//! rows. Every call runs on tokio's blocking pool.
//!
//! Each commit's outcome is reported to the [`Diag`] given by [`SqliteHost::with_diag`], if any
//! (storage recovery resets its attempt count on a successful commit).
//!
//! Hardening (spec §7.4): the bundled SQLite is built without `load_extension`
//! (`core/.cargo/config.toml`); each connection runs in `SQLITE_DBCONFIG_DEFENSIVE` mode with
//! `trusted_schema=OFF`, has a size quota ([`quota_bytes`], as `max_page_count`), and a progress
//! handler that fails a host call's statement with `SqlError: interrupted` once it has run for
//! [`STATEMENT_WALL_LIMIT`].
//!
//! `pidroid:db` (spec §7.7): `sql_open {namespace, ext, call?}` opens `<dir>/ext/<namespace>.db`
//! (`^[a-z0-9_-]{1,64}$`, quota 256 MiB) once the broker given by [`SqliteHost::with_broker`]
//! authorizes `db:<namespace>` for tool call `call`. `ext` names the extension in the audit log
//! (left out unless it matches the namespace pattern) and decides nothing. A host without a
//! broker refuses every namespace; giving both `name` and `namespace` is `BadHandle`. The check
//! runs at `sql_open` only: a grant revoked later does not close a database already open
//! (`db:` is advisory, spec §7.3). No plain `name` reaches the `ext` directory (a name has no
//! `/`).
//!
//! Every `SqlDenied` is recorded in the audit log. The names `policy.db` (the trusted
//! [`PolicyStore`](crate::policy::PolicyStore)) and `surfaces.db` (the trusted
//! [`SurfaceStore`](crate::surfaces::SurfaceStore)) are reserved and refused with `BadHandle`.

mod authorizer;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use futures::FutureExt;
use rusqlite::config::DbConfig;
use rusqlite::limits::Limit;
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{Connection, ErrorCode, OpenFlags};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::boundary::{self, Bufs};
use crate::broker::capability::{Capability, CapabilityRequest, Params};
use crate::broker::Broker;
use crate::datadir::DataDir;
use crate::diag::Diag;
use crate::host_args::{self, lenient, present};
use crate::policy::{AuditEvent, AuditKind, AuditSink};
use crate::runtime::{refuse_bufs, HostFn, Message};

/// Longest SQL statement text.
const MAX_SQL_LENGTH: i32 = 1024 * 1024;
/// Longest string or blob value.
const MAX_VALUE_LENGTH: i32 = 16 * 1024 * 1024;
/// How long a statement waits for another connection's lock on the same file.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// The subdirectory of the database directory that holds the `pidroid:db` databases.
const EXT_DIR: &str = "ext";
/// The size quota of every `pidroid:db` database.
const EXT_QUOTA_BYTES: u64 = 256 << 20;
/// The trusted stores' file names, which no facade may open.
const RESERVED_NAMES: [&str; 2] = ["policy.db", crate::surfaces::SURFACES_DB];
/// Prepared statements cached per connection (as chord's Node adapter does).
const STATEMENT_CACHE: usize = 256;
/// Largest integer magnitude JS numbers hold exactly; larger ones cross as `$bigint`.
const MAX_SAFE_INTEGER: i64 = (1 << 53) - 1;
/// Longest wall time one host call's statement may run before it is interrupted.
pub const STATEMENT_WALL_LIMIT: Duration = Duration::from_secs(5);
/// VM steps between two checks of the statement wall limit.
const PROGRESS_OPS: std::ffi::c_int = 1_000;

/// The size quota of database `name`: 2 GiB for Durable's `harness.db`, 256 MiB otherwise.
pub fn quota_bytes(name: &str) -> u64 {
    if name == crate::agent::HARNESS_DB {
        2 << 30
    } else {
        256 << 20
    }
}

/// Connection settings the test hooks override for databases opened afterwards.
struct Tuning {
    statement_limit: Duration,
    quotas: HashMap<String, u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StorageError {
    #[error("SqlDenied: {0}")]
    SqlDenied(String),
    #[error("SqlError: {0}")]
    SqlError(String),
    #[error("BadHandle: {0}")]
    BadHandle(String),
    /// The broker refused `db:<namespace>`: `CapabilityDenied: …` or `CapabilityRequired: …`.
    #[error("{0}")]
    Capability(String),
    /// A result's blobs would exceed [`MAX_CALL_BYTES`](crate::runtime::MAX_CALL_BYTES).
    #[error("{0}")]
    LimitExceeded(#[from] boundary::LimitExceeded),
}

impl From<rusqlite::Error> for StorageError {
    fn from(e: rusqlite::Error) -> Self {
        // The authorizer's denial surfaces as SQLITE_AUTH from prepare.
        if e.sqlite_error_code() == Some(ErrorCode::AuthorizationForStatementDenied) {
            StorageError::SqlDenied(e.to_string())
        } else {
            StorageError::SqlError(e.to_string())
        }
    }
}

/// One open database: its file name, connection and the flag its authorizer raises on a
/// denial.
struct Db {
    name: String,
    conn: Connection,
    denied: Arc<AtomicBool>,
    /// When the current host call's statement started; the progress handler reads it.
    started: Arc<Mutex<Instant>>,
}

impl Db {
    /// Starts the statement wall clock for the next host call.
    fn restart_clock(&self) {
        *self.started.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
    }
}

type Conn = Arc<Mutex<Db>>;

/// Opens databases in one directory and serves the `sql_*` host functions over them.
pub struct SqliteHost {
    dir: PathBuf,
    conns: Mutex<HashMap<u64, Conn>>,
    next_handle: AtomicU64,
    /// Where denials are recorded.
    audit: Arc<dyn AuditSink>,
    /// Told each commit's outcome.
    diag: Option<Arc<Diag>>,
    /// Authorizes `db:<namespace>` for `pidroid:db` opens; without one, they are refused.
    broker: Option<Arc<Broker>>,
    tuning: Mutex<Tuning>,
    /// The data directory's lock, held until the last owner of these connections is gone.
    /// Declared last so it is dropped after `conns`.
    _data_dir: Option<Arc<DataDir>>,
}

impl SqliteHost {
    /// A host whose databases are files directly inside `dir` (created on first open).
    /// Denials are recorded in `audit`.
    pub fn new(dir: PathBuf, audit: Arc<dyn AuditSink>) -> Self {
        Self {
            dir,
            conns: Mutex::new(HashMap::new()),
            next_handle: AtomicU64::new(1),
            audit,
            diag: None,
            broker: None,
            tuning: Mutex::new(Tuning {
                statement_limit: STATEMENT_WALL_LIMIT,
                quotas: HashMap::new(),
            }),
            _data_dir: None,
        }
    }

    /// This host, reporting commit outcomes to `diag`.
    pub fn with_diag(self, diag: Arc<Diag>) -> Self {
        Self {
            diag: Some(diag),
            ..self
        }
    }

    /// This host, authorizing `pidroid:db` opens (`db:<namespace>`) with `broker`.
    pub fn with_broker(self, broker: Arc<Broker>) -> Self {
        Self {
            broker: Some(broker),
            ..self
        }
    }

    /// A host over `data_dir`'s database directory ([`DataDir::db_dir`]) that keeps the data
    /// directory (and its lock) open while it lives, so the lock cannot be released while any
    /// connection, or a host function that could open one, is still alive.
    pub fn in_data_dir(data_dir: Arc<DataDir>, audit: Arc<dyn AuditSink>) -> Self {
        Self {
            _data_dir: Some(data_dir.clone()),
            ..Self::new(data_dir.db_dir(), audit)
        }
    }

    /// The `sql_*` host functions.
    pub fn host_fns(self: Arc<Self>) -> HashMap<String, HostFn> {
        let mut m: HashMap<String, HostFn> = HashMap::new();
        // Only the statements with parameters or rows carry buffers; the rest refuse them.
        m.insert(
            "sql_open".into(),
            refuse_bufs(self.host_fn(|h, a, _| h.open(&a))),
        );
        m.insert(
            "sql_exec".into(),
            refuse_bufs(self.host_fn(|h, a, _| {
                let ExecArgs { sql } = host_args::parse(&a).map_err(bad_args)?;
                h.with_conn(&a, |c| Ok(c.execute_batch(&sql).map(|_| json!({}))?))
            })),
        );
        m.insert(
            "sql_run".into(),
            self.host_fn(|h, a, b| {
                let (sql, params) = stmt_args(&a, b)?;
                h.with_conn(&a, |c| Ok(run(c, &sql, params).map(|_| json!({}))?))
            }),
        );
        m.insert(
            "sql_run_counted".into(),
            self.host_fn(|h, a, b| {
                let (sql, params) = stmt_args(&a, b)?;
                h.with_conn(&a, |c| {
                    run(c, &sql, params)?;
                    Ok(json!({ "changes": c.changes() }))
                })
            }),
        );
        m.insert(
            "sql_get".into(),
            self.host_fn(|h, a, b| {
                let (sql, params) = stmt_args(&a, b)?;
                h.with_conn(&a, |c| {
                    let row = query(c, &sql, params, Some(1), b)?.pop();
                    Ok(json!({ "row": row.unwrap_or(Value::Null) }))
                })
            }),
        );
        m.insert(
            "sql_all".into(),
            self.host_fn(|h, a, b| {
                let (sql, params) = stmt_args(&a, b)?;
                h.with_conn(&a, |c| {
                    Ok(json!({ "rows": query(c, &sql, params, None, b)? }))
                })
            }),
        );
        m.insert(
            "sql_commit".into(),
            refuse_bufs(self.host_fn(|h, a, _| h.commit(&a))),
        );
        for (name, sql) in [
            ("sql_begin", "BEGIN IMMEDIATE"),
            ("sql_rollback", "ROLLBACK"),
        ] {
            m.insert(
                name.into(),
                refuse_bufs(self.host_fn(move |h, a, _| {
                    h.with_conn(&a, |c| Ok(c.execute_batch(sql).map(|_| json!({}))?))
                })),
            );
        }
        m.insert(
            "sql_close".into(),
            refuse_bufs(self.host_fn(|h, a, _| h.close(&a))),
        );
        m
    }

    /// Test-only: the live `synchronous` setting of `handle`'s connection (1 = NORMAL), read
    /// with the authorizer lifted for the query (it denies that pragma to JS).
    #[cfg(feature = "test-hooks")]
    pub fn synchronous_for_test(&self, handle: u64) -> Result<i64, StorageError> {
        Ok(self.debug_raw(handle, |c| {
            c.query_row("PRAGMA synchronous", [], |r| r.get(0))
        })??)
    }

    /// Test-only: runs `f` on `handle`'s raw connection with the authorizer lifted.
    #[cfg(feature = "test-hooks")]
    pub fn debug_raw<T>(
        &self,
        handle: u64,
        f: impl FnOnce(&Connection) -> T,
    ) -> Result<T, StorageError> {
        let conn = self.conn(handle)?;
        let mut db = lock(&conn);
        db.restart_clock();
        let denied = db.denied.clone();
        let c = &mut db.conn;
        c.authorizer(None::<fn(rusqlite::hooks::AuthContext<'_>) -> _>)?;
        let res = f(c);
        c.authorizer(Some(authorizer::authorizer(denied)))?;
        Ok(res)
    }

    /// Test-only: databases named `name` opened after this call get a size quota of `bytes`.
    #[cfg(feature = "test-hooks")]
    pub fn debug_set_quota(&self, name: &str, bytes: u64) {
        self.tuning().quotas.insert(name.to_string(), bytes);
    }

    /// Test-only: databases opened after this call interrupt a statement after `limit`.
    #[cfg(feature = "test-hooks")]
    pub fn debug_set_statement_limit(&self, limit: Duration) {
        self.tuning().statement_limit = limit;
    }

    /// Test-only: the statement wall limit databases opened now get.
    #[cfg(feature = "test-hooks")]
    pub fn debug_statement_limit(&self) -> Duration {
        self.tuning().statement_limit
    }

    fn tuning(&self) -> MutexGuard<'_, Tuning> {
        self.tuning.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Wraps `op` as a host function run on the blocking pool. `op` takes blob parameters from,
    /// and attaches blob values to, the call's [`Bufs`].
    fn host_fn<F>(self: &Arc<Self>, op: F) -> HostFn
    where
        F: Fn(&SqliteHost, Value, &mut Bufs) -> Result<Value, StorageError> + Send + Sync + 'static,
    {
        let host = self.clone();
        let op = Arc::new(op);
        Arc::new(move |msg: Message| {
            let host = host.clone();
            let op = op.clone();
            async move {
                let task = tokio::task::spawn_blocking(move || {
                    let args: Value = serde_json::from_str(&msg.json).map_err(|e| {
                        StorageError::SqlError(format!("bad host-call arguments: {e}"))
                    })?;
                    let mut bufs = Bufs::new(msg.bufs);
                    let v = op(&host, args, &mut bufs)?;
                    Ok(Message {
                        json: v.to_string(),
                        bufs: bufs.into_outbound(),
                    })
                });
                match task.await {
                    Ok(res) => res.map_err(|e: StorageError| e.to_string()),
                    Err(e) => {
                        Err(StorageError::SqlError(format!("sqlite task failed: {e}")).to_string())
                    }
                }
            }
            .boxed()
        })
    }

    fn open(&self, args: &Value) -> Result<Value, StorageError> {
        // `name` is the database's name in the audit log, the diag and the test quotas.
        let (dir, file, name, default_quota) = match open_target(args)? {
            OpenTarget::Name(file) => {
                let quota = quota_bytes(&file);
                (self.dir.clone(), file.clone(), file, quota)
            }
            OpenTarget::Namespace {
                namespace,
                ext,
                call,
            } => {
                self.authorize_namespace(&namespace, ext.as_deref(), call.as_deref())?;
                let file = format!("{namespace}.db");
                let name = format!("{EXT_DIR}/{file}");
                (self.dir.join(EXT_DIR), file, name, EXT_QUOTA_BYTES)
            }
        };
        std::fs::create_dir_all(&dir).map_err(|e| {
            StorageError::SqlError(format!("cannot create database directory: {e}"))
        })?;
        let (quota, statement_limit) = {
            let t = self.tuning();
            let quota = t.quotas.get(&name).copied().unwrap_or(default_quota);
            (quota, t.statement_limit)
        };
        let conn = open_locked_down(&dir.join(&file), &name, quota, statement_limit)?;
        let handle = self.next_handle.fetch_add(1, Ordering::Relaxed);
        self.conns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(handle, Arc::new(Mutex::new(conn)));
        Ok(json!({ "handle": handle }))
    }

    /// `db:<namespace>` through the broker, for extension `ext` (audit only) and tool call
    /// `call`. Without a broker, nothing can be authorized: refused.
    fn authorize_namespace(
        &self,
        namespace: &str,
        ext: Option<&str>,
        call: Option<&str>,
    ) -> Result<(), StorageError> {
        let Some(broker) = &self.broker else {
            return Err(StorageError::Capability(format!(
                "CapabilityDenied: db:{namespace} (no broker)"
            )));
        };
        let req = CapabilityRequest::new(
            Capability::Db {
                namespace: namespace.to_string(),
            },
            Params::None,
        )
        .map_err(|e| StorageError::BadHandle(e.to_string()))?;
        broker
            .authorize(&req, ext, call)
            .map(|_| ())
            .map_err(|e| StorageError::Capability(e.to_string()))
    }

    /// `COMMIT`, with its outcome reported to the diag if it watches this database. An injected
    /// failure (test hook) commits nothing: the transaction stays open, as after a failed
    /// `COMMIT`, and JS rolls it back.
    fn commit(&self, args: &Value) -> Result<Value, StorageError> {
        let name = lock(&self.conn(handle_arg(args)?)?).name.clone();
        let diag = self.diag.as_ref().filter(|d| d.watches(&name));
        #[cfg(feature = "test-hooks")]
        if diag.is_some_and(|d| d.take_injected_failure()) {
            return Err(StorageError::SqlError("injected commit failure".into()));
        }
        let res = self.with_conn(args, |c| {
            Ok(c.execute_batch("COMMIT").map(|_| json!({}))?)
        });
        if let Some(d) = diag {
            d.committed(res.is_ok());
        }
        res
    }

    fn close(&self, args: &Value) -> Result<Value, StorageError> {
        let handle = handle_arg(args)?;
        let conn = self
            .conns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&handle)
            .ok_or_else(|| unknown_handle(handle))?;
        // Waits for a statement still running on it; the file closes with the last reference.
        drop(lock(&conn));
        Ok(json!({}))
    }

    fn conn(&self, handle: u64) -> Result<Conn, StorageError> {
        self.conns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&handle)
            .cloned()
            .ok_or_else(|| unknown_handle(handle))
    }

    fn with_conn(
        &self,
        args: &Value,
        op: impl FnOnce(&Connection) -> Result<Value, StorageError>,
    ) -> Result<Value, StorageError> {
        let conn = self.conn(handle_arg(args)?)?;
        let db = lock(&conn);
        db.denied.store(false, Ordering::Relaxed);
        db.restart_clock();
        let res = op(&db.conn).map_err(|e| match e {
            // A denied function reports SQLITE_ERROR, not SQLITE_AUTH; the flag catches it.
            StorageError::SqlError(m) if db.denied.load(Ordering::Relaxed) => {
                StorageError::SqlDenied(m)
            }
            // Compiled out, `load_extension` fails at name resolution, before the authorizer
            // sees it; it is still a denial.
            StorageError::SqlError(m)
                if m.to_ascii_lowercase()
                    .contains("no such function: load_extension") =>
            {
                StorageError::SqlDenied(m)
            }
            e => e,
        });
        if let Err(StorageError::SqlDenied(detail)) = &res {
            self.audit.record(AuditEvent {
                ext: None,
                kind: AuditKind::SqlDenied {
                    db: db.name.clone(),
                    detail: detail.clone(),
                },
            });
        }
        res
    }
}

/// Opens `path` and configures it before installing the authorizer: defensive mode, an
/// untrusted schema, WAL, limits, a size quota of `quota` bytes, and a progress handler that
/// interrupts a host call's statement once it has run for `statement_limit`.
fn open_locked_down(
    path: &std::path::Path,
    name: &str,
    quota: u64,
    statement_limit: Duration,
) -> Result<Db, StorageError> {
    let mut c = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    c.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    c.execute_batch("PRAGMA trusted_schema=OFF")?;
    let mode: String = c.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(StorageError::SqlError(format!(
            "could not enable WAL (journal_mode is {mode})"
        )));
    }
    c.execute_batch("PRAGMA synchronous=NORMAL")?;
    c.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)?;
    c.set_limit(Limit::SQLITE_LIMIT_SQL_LENGTH, MAX_SQL_LENGTH)?;
    c.set_limit(Limit::SQLITE_LIMIT_LENGTH, MAX_VALUE_LENGTH)?;
    c.busy_timeout(BUSY_TIMEOUT)?;
    c.set_prepared_statement_cache_capacity(STATEMENT_CACHE);
    let page_size: i64 = c.query_row("PRAGMA page_size", [], |r| r.get(0))?;
    let max_pages = quota / u64::try_from(page_size.max(1)).unwrap_or(1);
    // Answers the limit actually set (never below the file's current page count).
    c.query_row(
        &format!("PRAGMA max_page_count={max_pages}"),
        [],
        |_| Ok(()),
    )?;
    let started = Arc::new(Mutex::new(Instant::now()));
    let since = started.clone();
    c.progress_handler(
        PROGRESS_OPS,
        Some(move || since.lock().unwrap_or_else(|e| e.into_inner()).elapsed() > statement_limit),
    )?;
    let denied = Arc::new(AtomicBool::new(false));
    c.authorizer(Some(authorizer::authorizer(denied.clone())))?;
    Ok(Db {
        name: name.to_string(),
        conn: c,
        denied,
        started,
    })
}

/// `^[a-z0-9_-]{1,64}\.db$`
fn valid_name(name: &str) -> bool {
    name.strip_suffix(".db").is_some_and(valid_namespace)
}

/// `^[a-z0-9_-]{1,64}$`
fn valid_namespace(stem: &str) -> bool {
    (1..=64).contains(&stem.len())
        && stem
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// What `sql_open` opens.
enum OpenTarget {
    /// A valid, unreserved file name in the database directory.
    Name(String),
    /// A valid `pidroid:db` namespace, for extension `ext` and tool call `call`.
    Namespace {
        namespace: String,
        ext: Option<String>,
        call: Option<String>,
    },
}

/// Validates `sql_open`'s arguments: `{name}` or `{namespace, ext, call?}`. Anything else,
/// including both `name` and `namespace` or arguments that are not an object, is `BadHandle`.
fn open_target(args: &Value) -> Result<OpenTarget, StorageError> {
    let has = |key: &str| args.get(key).is_some();
    if has("namespace") {
        if has("name") {
            return Err(StorageError::BadHandle(
                "give a database name or a namespace, not both".into(),
            ));
        }
        let a = host_args::parse::<NamespaceArgs>(args).unwrap_or_default();
        if !valid_namespace(&a.namespace) {
            return Err(StorageError::BadHandle(format!(
                "invalid database namespace {:?}",
                a.namespace
            )));
        }
        return Ok(OpenTarget::Namespace {
            namespace: a.namespace,
            // Only for the audit log; an implausible name is left out rather than recorded.
            ext: a.ext.filter(|e| valid_namespace(e)),
            call: a.call,
        });
    }
    // Not an object: no name, refused below like any invalid one.
    let name = host_args::parse::<OpenArgs>(args).map_or_else(|_| String::new(), |a| a.name);
    if !valid_name(&name) || RESERVED_NAMES.contains(&name.as_str()) {
        return Err(StorageError::BadHandle(format!(
            "invalid database name {name:?}"
        )));
    }
    Ok(OpenTarget::Name(name))
}

fn lock(conn: &Conn) -> MutexGuard<'_, Db> {
    // A panic mid-statement leaves SQLite itself consistent; keep serving the connection.
    conn.lock().unwrap_or_else(|e| e.into_inner())
}

fn unknown_handle(handle: u64) -> StorageError {
    StorageError::BadHandle(format!("no open database {handle}"))
}

/// `{handle}` of an open database; a mismatch is `BadHandle`. Parsed after the statement's
/// own arguments ([`StmtArgs`]).
#[derive(Deserialize)]
struct HandleArgs {
    handle: u64,
}

/// `{sql, params?}`; a mismatch is `SqlError`.
#[derive(Deserialize)]
struct StmtArgs {
    sql: String,
    /// Positional bindings, boundary-encoded; absent means none, but `null` is refused.
    #[serde(default, deserialize_with = "present")]
    params: Option<Value>,
}

/// `{sql}` of `sql_exec` (no bindings); a mismatch is `SqlError`.
#[derive(Deserialize)]
struct ExecArgs {
    sql: String,
}

fn bad_args(e: serde_json::Error) -> StorageError {
    StorageError::SqlError(format!("bad host-call arguments: {e}"))
}

/// `{name}` of `sql_open`; anything but a string is the (invalid) empty name.
#[derive(Deserialize)]
struct OpenArgs {
    #[serde(default, deserialize_with = "lenient")]
    name: String,
}

/// `{namespace, ext, call?}` of `sql_open`; a wrong-typed field counts as absent (and an absent
/// namespace is the invalid empty one).
#[derive(Deserialize, Default)]
struct NamespaceArgs {
    #[serde(default, deserialize_with = "lenient")]
    namespace: String,
    #[serde(default, deserialize_with = "lenient")]
    ext: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    call: Option<String>,
}

fn handle_arg(args: &Value) -> Result<u64, StorageError> {
    host_args::parse::<HandleArgs>(args)
        .map(|a| a.handle)
        .map_err(|e| StorageError::BadHandle(format!("bad database handle: {e}")))
}

/// The statement and its bindings (blobs taken from `bufs`).
fn stmt_args(args: &Value, bufs: &mut Bufs) -> Result<(String, Vec<SqlValue>), StorageError> {
    let a: StmtArgs = host_args::parse(args).map_err(bad_args)?;
    let params = match &a.params {
        None => Vec::new(),
        Some(Value::Array(list)) => list
            .iter()
            .map(|v| to_sql(v, bufs))
            .collect::<Result<_, _>>()?,
        Some(_) => {
            return Err(StorageError::SqlError(
                "bad host-call arguments: params is not an array".into(),
            ))
        }
    };
    Ok((a.sql, params))
}

fn to_sql(v: &Value, bufs: &mut Bufs) -> Result<SqlValue, StorageError> {
    let bad = || StorageError::SqlError(format!("unsupported SQLite value {v}"));
    Ok(match v {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(i64::from(*b)),
        Value::Number(n) => match n.as_i64() {
            Some(i) => SqlValue::Integer(i),
            None => SqlValue::Real(n.as_f64().ok_or_else(bad)?),
        },
        Value::String(s) => SqlValue::Text(s.clone()),
        Value::Object(_) => {
            if let Some(bytes) = bufs.take(v) {
                SqlValue::Blob(bytes)
            } else if let Some(i) = boundary::decode_bigint_i128(v) {
                SqlValue::Integer(i64::try_from(i).map_err(|_| {
                    StorageError::SqlError(format!("bigint {i} does not fit SQLite INTEGER"))
                })?)
            } else {
                return Err(bad());
            }
        }
        Value::Array(_) => return Err(bad()),
    })
}

fn to_json(v: ValueRef<'_>, bufs: &mut Bufs) -> Result<Value, boundary::LimitExceeded> {
    Ok(match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) if (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&i) => json!(i),
        ValueRef::Integer(i) => boundary::encode_bigint(i.to_string()),
        // SQLite stores no NaN; infinities have no JSON form and become null.
        ValueRef::Real(f) => json!(f),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => bufs.attach(b)?,
    })
}

/// Runs one statement to completion, discarding any rows (as `node:sqlite`'s `run` does).
fn run(c: &Connection, sql: &str, params: Vec<SqlValue>) -> Result<(), rusqlite::Error> {
    let mut stmt = c.prepare_cached(sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(params))?;
    while rows.next()?.is_some() {}
    Ok(())
}

/// Runs one statement and returns up to `limit` rows as objects keyed by column name, with blob
/// values attached to `bufs`.
fn query(
    c: &Connection,
    sql: &str,
    params: Vec<SqlValue>,
    limit: Option<usize>,
    bufs: &mut Bufs,
) -> Result<Vec<Value>, StorageError> {
    let mut stmt = c.prepare_cached(sql)?;
    let names: Vec<String> = stmt.column_names().map(str::to_string).collect();
    let mut rows = stmt.query(rusqlite::params_from_iter(params))?;
    let mut out = Vec::new();
    while limit.is_none_or(|n| out.len() < n) {
        let Some(row) = rows.next()? else { break };
        let mut obj = Map::with_capacity(names.len());
        for (i, name) in names.iter().enumerate() {
            obj.insert(name.clone(), to_json(row.get_ref(i)?, bufs)?);
        }
        out.push(Value::Object(obj));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::valid_name;

    #[test]
    fn names() {
        for ok in ["a.db", "case-1_x.db", &format!("{}.db", "a".repeat(64))] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in [
            "",
            ".db",
            "A.db",
            "a.DB",
            "a",
            "../a.db",
            "a/b.db",
            "a.db.db",
            "a b.db",
            "é.db",
            &format!("{}.db", "a".repeat(65)),
        ] {
            assert!(!valid_name(bad), "{bad}");
        }
    }
}
