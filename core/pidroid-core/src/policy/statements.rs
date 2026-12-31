//! The trusted side's statements, run on the store's own connection under an SQLite authorizer: a read may only read,
//! and a write may also change rows. Transaction control, schema changes, `PRAGMA`, `ATTACH` and SQLite's own tables
//! stay the kernel's, so that a mistake cannot break the store or the transaction a reply commits in. The kernel's own
//! statements are not limited.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use pidroid_trusted_iface::Statement;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::{params_from_iter, Connection, Transaction};
use serde_json::Value;

use super::{PolicyError, PolicyStore};

const KERNEL: u8 = 0;
const READ: u8 = 1;
const WRITE: u8 = 2;

/// Whose statements the connection is running.
pub(super) struct Access(Arc<AtomicU8>);

impl Access {
    /// Installs the authorizer on `c`, for the kernel's statements until [`Access::enter`].
    pub(super) fn install(c: &mut Connection) -> rusqlite::Result<Self> {
        let level = Arc::new(AtomicU8::new(KERNEL));
        let seen = level.clone();
        c.authorizer(Some(move |ctx: AuthContext<'_>| {
            authorize(seen.load(Ordering::Relaxed), &ctx.action)
        }))?;
        Ok(Self(level))
    }

    /// Limits the connection to `level` until the guard is dropped. It must cover both preparing and running a
    /// statement, as SQLite may prepare it again while it runs.
    fn enter(&self, level: u8) -> Entered<'_> {
        self.0.store(level, Ordering::Relaxed);
        Entered(&self.0)
    }
}

struct Entered<'a>(&'a AtomicU8);

impl Drop for Entered<'_> {
    fn drop(&mut self) {
        self.0.store(KERNEL, Ordering::Relaxed);
    }
}

fn authorize(level: u8, action: &AuthAction<'_>) -> Authorization {
    let allowed = match action {
        _ if level == KERNEL => true,
        AuthAction::Select
        | AuthAction::Read { .. }
        | AuthAction::Function { .. }
        | AuthAction::Recursive => true,
        AuthAction::Insert { table_name }
        | AuthAction::Delete { table_name }
        | AuthAction::Update { table_name, .. } => {
            level == WRITE && !table_name.starts_with("sqlite_")
        }
        _ => false,
    };
    if allowed {
        Authorization::Allow
    } else {
        Authorization::Deny
    }
}

impl PolicyStore {
    /// The rows `statement` reads. It is refused if it would change anything.
    pub(crate) fn read_trusted(
        &self,
        statement: &Statement,
    ) -> Result<Vec<Vec<Value>>, PolicyError> {
        let c = self.lock();
        let _entered = self.access.enter(READ);
        // Never `prepare_cached`: a statement the kernel had prepared would skip the authorizer.
        let mut stmt = c.prepare(&statement.sql)?;
        // `VACUUM` reaches no authorizer.
        if !stmt.readonly() {
            return Err(PolicyError::Sqlite("not a read".into()));
        }
        let columns = stmt.column_count();
        let mut rows = stmt.query(params_from_iter(params(statement)?))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let row = (0..columns)
                .map(|i| value(row.get_ref(i)?))
                .collect::<Result<_, _>>()?;
            out.push(row);
        }
        Ok(out)
    }

    /// Runs `statement` in `tx`, a transaction of this store, and returns the connection's last inserted row id: the
    /// new row's, after an insert.
    pub(crate) fn write_trusted(
        &self,
        tx: &Transaction<'_>,
        statement: &Statement,
    ) -> Result<i64, PolicyError> {
        let _entered = self.access.enter(WRITE);
        let mut stmt = tx.prepare(&statement.sql)?;
        let mut rows = stmt.query(params_from_iter(params(statement)?))?;
        // To the end: a statement with `RETURNING` has rows.
        while rows.next()?.is_some() {}
        Ok(tx.last_insert_rowid())
    }
}

fn params(statement: &Statement) -> Result<Vec<Sql>, PolicyError> {
    statement
        .params
        .iter()
        .map(|p| {
            Ok(match p {
                Value::Null => Sql::Null,
                Value::Bool(b) => Sql::Integer((*b).into()),
                Value::Number(n) => match (n.as_i64(), n.as_f64()) {
                    (Some(i), _) => Sql::Integer(i),
                    (None, Some(f)) if !n.is_u64() => Sql::Real(f),
                    _ => return Err(PolicyError::Sqlite(format!("{n} does not fit SQLite"))),
                },
                Value::String(s) => Sql::Text(s.clone()),
                Value::Array(_) | Value::Object(_) => {
                    return Err(PolicyError::Sqlite(
                        "a parameter is not a plain value".into(),
                    ))
                }
            })
        })
        .collect()
}

fn value(v: ValueRef<'_>) -> Result<Value, PolicyError> {
    Ok(match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => i.into(),
        ValueRef::Real(f) => f.into(),
        ValueRef::Text(t) => std::str::from_utf8(t)
            .map_err(|e| PolicyError::Corrupt(format!("text is not UTF-8: {e}")))?
            .into(),
        ValueRef::Blob(_) => return Err(PolicyError::Sqlite("a blob cannot be read".into())),
    })
}
