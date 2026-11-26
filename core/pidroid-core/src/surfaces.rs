//! `surfaces.db`: the surfaces pinned to Home (spec §7.4).
//!
//! It lives at `<data>/db/surfaces.db` (exported and restored with every `db/**.db`), but the
//! SQLite facade refuses its name, so the runtime can never open it. The running agent owns
//! the one read-write connection ([`SurfaceStore`], under the data directory's lock); Home is
//! read with a fresh read-only connection ([`read_home`]), also before any agent starts, so it
//! renders without the runtime. A missing file is an empty Home.
//!
//! In 1c only the trusted UI writes it ([`SurfaceStore::pin`] checks shape and size; catalog
//! schema validation arrives with the untrusted writer in 1d).
//!
//! One schema, tagged `PRAGMA user_version = 1` ([`SURFACES_VERSION`]); there is no migration
//! before release, so any other stored version is refused with [`SurfaceError::Version`].

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::config::DbConfig;
use rusqlite::{params, Connection, OpenFlags};
use serde_json::Value;

/// The store's file name, in the data directory's `db/`.
pub const SURFACES_DB: &str = "surfaces.db";
/// The one schema version this build reads and writes.
pub const SURFACES_VERSION: i64 = 1;
/// The only A2UI catalog accepted in 1c (`BasicCatalog.v1_0Id`).
pub const BASIC_CATALOG_V1: &str =
    "https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json";
/// Most surfaces pinned at once.
pub const MAX_SURFACES: usize = 50;
/// Largest `components_json` plus `data_json`, in bytes.
pub const MAX_SURFACE_BYTES: usize = 256 * 1024;

/// A row's components plus data, in bytes (as stored; `CAST` counts bytes, not characters).
const SIZE: &str = "length(CAST(components AS BLOB)) + length(CAST(data AS BLOB))";
/// How long a statement waits for another connection's lock (an export snapshot, say).
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

const SCHEMA: &str = r#"
    CREATE TABLE surfaces (
        id TEXT PRIMARY KEY,
        position INTEGER NOT NULL,
        catalog_id TEXT NOT NULL,
        components TEXT NOT NULL,
        data TEXT NOT NULL,
        updated_ms INTEGER NOT NULL
    );
"#;

#[derive(Debug, thiserror::Error)]
pub enum SurfaceError {
    #[error("invalid surface: {0}")]
    Invalid(String),
    #[error("LimitExceeded: at most {MAX_SURFACES} pinned surfaces")]
    Full,
    #[error("no surface {0}")]
    NotFound(String),
    #[error(
        "surfaces.db has version {0}, but this build reads only version 1: delete the data directory"
    )]
    Version(i64),
    #[error("sqlite: {0}")]
    Sql(String),
}

impl From<rusqlite::Error> for SurfaceError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sql(e.to_string())
    }
}

/// A surface to pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceInput {
    pub catalog_id: String,
    /// A JSON array of A2UI v1.0 components (flat, one with id `"root"`).
    pub components_json: String,
    /// A JSON object: the surface's data model.
    pub data_json: String,
}

/// A pinned surface, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSurface {
    /// `"srf_"` and 16 random hex digits.
    pub id: String,
    pub catalog_id: String,
    pub components_json: String,
    pub data_json: String,
    pub updated_ms: i64,
}

/// The read-write connection, owned by the running [`crate::agent::Agent`].
pub struct SurfaceStore {
    conn: Mutex<Connection>,
}

impl SurfaceStore {
    /// Opens `db_dir/surfaces.db`, creating it (and `db_dir`) at version 1 if needed; any
    /// other stored version is [`SurfaceError::Version`] and the file is left untouched.
    pub fn open(db_dir: &Path) -> Result<Self, SurfaceError> {
        std::fs::create_dir_all(db_dir)
            .map_err(|e| SurfaceError::Sql(format!("cannot create {db_dir:?}: {e}")))?;
        let mut c = Connection::open(db_dir.join(SURFACES_DB))?;
        harden(&c)?;
        c.busy_timeout(BUSY_TIMEOUT)?;
        match user_version(&c)? {
            SURFACES_VERSION => {}
            0 => {
                let tx = c.transaction()?;
                tx.execute_batch(SCHEMA)?;
                tx.pragma_update(None, "user_version", SURFACES_VERSION)?;
                tx.commit()?;
            }
            other => return Err(SurfaceError::Version(other)),
        }
        let mode: String = c.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(SurfaceError::Sql(format!(
                "could not enable WAL (journal_mode is {mode})"
            )));
        }
        c.execute_batch("PRAGMA synchronous=NORMAL")?;
        Ok(Self {
            conn: Mutex::new(c),
        })
    }

    /// Checks `s` (module doc) and pins it last on Home; returns its new id.
    pub fn pin(&self, s: &SurfaceInput, now_ms: u64) -> Result<String, SurfaceError> {
        check(s)?;
        let id = new_id()?;
        let mut c = self.lock();
        let tx = c.transaction()?;
        let (count, last): (i64, Option<i64>) =
            tx.query_row("SELECT COUNT(*), MAX(position) FROM surfaces", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        if count >= MAX_SURFACES as i64 {
            return Err(SurfaceError::Full);
        }
        tx.execute(
            "INSERT INTO surfaces(id, position, catalog_id, components, data, updated_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                last.unwrap_or(0) + 1,
                s.catalog_id,
                s.components_json,
                s.data_json,
                i64::try_from(now_ms).unwrap_or(i64::MAX),
            ],
        )?;
        tx.commit()?;
        Ok(id)
    }

    /// Removes surface `id` from Home.
    pub fn unpin(&self, id: &str) -> Result<(), SurfaceError> {
        let n = self
            .lock()
            .execute("DELETE FROM surfaces WHERE id = ?1", [id])?;
        if n == 0 {
            return Err(SurfaceError::NotFound(id.to_owned()));
        }
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The pinned surfaces in Home order, read with a fresh read-only connection (no agent
/// needed). A missing file, or one never given a schema, is an empty Home. Read defensively,
/// since the file may come from a restored archive: rows over [`MAX_SURFACE_BYTES`] are
/// skipped and at most [`MAX_SURFACES`] are returned.
pub fn read_home(db_dir: &Path) -> Result<Vec<StoredSurface>, SurfaceError> {
    let path = db_dir.join(SURFACES_DB);
    if !path.exists() {
        return Ok(vec![]);
    }
    let c = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    harden(&c)?;
    c.busy_timeout(BUSY_TIMEOUT)?;
    match user_version(&c)? {
        SURFACES_VERSION => {}
        // Created but not yet given its schema (a start cut off in between).
        0 => return Ok(vec![]),
        other => return Err(SurfaceError::Version(other)),
    }
    let mut stmt = c.prepare(&format!(
        "SELECT id, catalog_id, components, data, updated_ms FROM surfaces \
         WHERE {SIZE} <= ?1 ORDER BY position LIMIT ?2"
    ))?;
    let rows = stmt.query_map(
        params![MAX_SURFACE_BYTES as i64, MAX_SURFACES as i64],
        |r| {
            Ok(StoredSurface {
                id: r.get(0)?,
                catalog_id: r.get(1)?,
                components_json: r.get(2)?,
                data_json: r.get(3)?,
                updated_ms: r.get(4)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Checks an untrusted `surfaces.db` (an archive's): its version must be [`SURFACES_VERSION`],
/// its `sqlite_schema` rows exactly those of a fresh store (so it carries no extra table,
/// index, view or trigger that [`SurfaceStore`] would then run), and its rows within what a
/// pin allows: at most [`MAX_SURFACES`], none over [`MAX_SURFACE_BYTES`].
pub(crate) fn check_archived(c: &Connection) -> Result<(), SurfaceError> {
    let version = user_version(c)?;
    if version != SURFACES_VERSION {
        return Err(SurfaceError::Version(version));
    }
    let fresh = Connection::open_in_memory()?;
    fresh.execute_batch(SCHEMA)?;
    if schema_rows(c)? != schema_rows(&fresh)? {
        return Err(SurfaceError::Sql(
            "surfaces.db schema differs from this build's".into(),
        ));
    }
    let rows: i64 = c.query_row("SELECT COUNT(*) FROM surfaces", [], |r| r.get(0))?;
    if rows > MAX_SURFACES as i64 {
        return Err(SurfaceError::Invalid(format!(
            "surfaces.db has {rows} surfaces; at most {MAX_SURFACES}"
        )));
    }
    let big: i64 = c.query_row(
        &format!("SELECT COUNT(*) FROM surfaces WHERE {SIZE} > ?1"),
        [MAX_SURFACE_BYTES as i64],
        |r| r.get(0),
    )?;
    if big > 0 {
        return Err(SurfaceError::Invalid(format!(
            "surfaces.db has {big} surfaces over {MAX_SURFACE_BYTES} bytes"
        )));
    }
    Ok(())
}

type SchemaRow = (String, String, String, Option<String>);

fn schema_rows(c: &Connection) -> Result<Vec<SchemaRow>, SurfaceError> {
    let mut stmt =
        c.prepare("SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY type, name")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn user_version(c: &Connection) -> Result<i64, SurfaceError> {
    Ok(c.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

/// Defensive mode, untrusted schema: the file is restorable from an archive.
fn harden(c: &Connection) -> Result<(), SurfaceError> {
    c.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    c.execute_batch("PRAGMA trusted_schema=OFF")?;
    Ok(())
}

/// `"srf_"` and 16 random hex digits.
fn new_id() -> Result<String, SurfaceError> {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).map_err(|e| SurfaceError::Sql(format!("random: {e}")))?;
    Ok(b.iter().fold(String::from("srf_"), |mut s, b| {
        s.push_str(&format!("{b:02x}"));
        s
    }))
}

/// The pin checks; the first failure is the reason.
fn check(s: &SurfaceInput) -> Result<(), SurfaceError> {
    let invalid = |why: &str| Err(SurfaceError::Invalid(why.to_owned()));
    if s.catalog_id != BASIC_CATALOG_V1 {
        return invalid(&format!(
            "catalog {:?} is not the basic catalog v1.0",
            s.catalog_id
        ));
    }
    let size = s.components_json.len() + s.data_json.len();
    if size > MAX_SURFACE_BYTES {
        return invalid(&format!(
            "{size} bytes of components and data; at most {MAX_SURFACE_BYTES}"
        ));
    }
    let Ok(Value::Array(components)) = serde_json::from_str::<Value>(&s.components_json) else {
        return invalid("components is not a JSON array");
    };
    let mut ids = HashSet::new();
    for (i, c) in components.iter().enumerate() {
        let Some(c) = c.as_object() else {
            return invalid(&format!("component {i} is not an object"));
        };
        let Some(id) = c.get("id").and_then(Value::as_str) else {
            return invalid(&format!("component {i} has no string id"));
        };
        if !c.get("component").is_some_and(Value::is_string) {
            return invalid(&format!("component {id:?} has no string component"));
        }
        if !ids.insert(id) {
            return invalid(&format!("duplicate component id {id:?}"));
        }
    }
    if !ids.contains("root") {
        return invalid("no component has id \"root\"");
    }
    if !matches!(serde_json::from_str(&s.data_json), Ok(Value::Object(_))) {
        return invalid("data is not a JSON object");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_store_passes_check_archived() {
        let dir = tempfile::tempdir().unwrap();
        drop(SurfaceStore::open(dir.path()).unwrap());
        let c = Connection::open(dir.path().join(SURFACES_DB)).unwrap();
        check_archived(&c).unwrap();
    }

    #[test]
    fn ids_are_random_hex() {
        let a = new_id().unwrap();
        assert_eq!(a.len(), 20);
        assert!(a[4..].bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(a, new_id().unwrap());
    }
}
