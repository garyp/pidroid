//! `surfaces.db`: the surfaces pinned to Home (spec §7.4).
//!
//! It lives at `<data>/db/surfaces.db` (exported and restored with every `db/**.db`), but the
//! SQLite facade refuses its name, so the runtime can never open it. The running agent owns
//! the one read-write connection ([`SurfaceStore`], under the data directory's lock); Home is
//! read with a fresh read-only connection ([`read_home`]), also before any agent starts, so it
//! renders without the runtime. A missing file is an empty Home.
//!
//! Only the trusted UI pins and unpins ([`SurfaceStore::pin`] checks the catalog id, shape and
//! size, [`crate::a2ui::validate_components`]; the renderer checks each component against
//! the catalog). The runtime can change pinned surfaces, never pin or unpin them, two ways: an extension
//! refreshes pinned data through `pidroid:surface` `update()` ([`SurfaceStore::update_data`]),
//! addressed by the A2UI `surfaceId` a surface was pinned from (its `surface_key`), scoped to
//! the pin's conversation when the caller names one (F12); and the a2ui built-in's
//! `render_ui` updates a surface in place, its pinned copies too, through `apply()`
//! ([`SurfaceStore::apply_messages`], scoped to the conversation). Both are capped, all or
//! nothing. Every write ticks [`SurfaceStore::changes`], which Home follows.
//!
//! The same file holds the extensions' UI slot entries (`ui_slots`, [`crate::ui_slots`]), so
//! they show while the JS runtime is suspended.
//!
//! One schema, tagged `PRAGMA user_version = 3` ([`SURFACES_VERSION`]). A file at
//! [`RELEASE_2_0_0`], the version 2.0.0 shipped, is migrated when the store opens it; any other
//! stored version is refused with [`SurfaceError::Version`] (`AGENTS.md`, "Data compatibility").

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::config::DbConfig;
use rusqlite::{params, Connection, OpenFlags};
use serde_json::Value;
use tokio::sync::watch;

use crate::a2ui::{apply_pointer, remove_pointer, validate_components};

/// The store's file name, in the data directory's `db/`.
pub const SURFACES_DB: &str = "surfaces.db";
/// The one schema version this build reads and writes.
pub const SURFACES_VERSION: i64 = 3;
/// The version PiDroid 2.0.0 writes: [`SCHEMA`] alone, no `ui_slots`.
pub const RELEASE_2_0_0: i64 = 2;
/// The only A2UI catalog accepted in 1c (`BasicCatalog.v1_0Id`).
pub const BASIC_CATALOG_V1: &str =
    "https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json";
/// Most surfaces pinned at once.
pub const MAX_SURFACES: usize = 50;
/// Largest `components_json` plus `data_json`, in bytes.
pub const MAX_SURFACE_BYTES: usize = 256 * 1024;
/// Largest `value` of one data update, as JSON, in bytes (proposal).
pub const MAX_UPDATE_VALUE_BYTES: usize = 64 * 1024;
/// Largest `messages` of one `surface_apply` call, as JSON, in bytes (`MAX_UI_JSON`: a
/// `render_ui` result's details are smaller).
pub const MAX_APPLY_BYTES: usize = 64 * 1024;
/// Longest surface key or conversation id (`^[A-Za-z0-9_-]{1,64}$`).
pub const MAX_KEY_LEN: usize = 64;

/// A row's components plus data, in bytes (as stored; `CAST` counts bytes, not characters).
const SIZE: &str = "length(CAST(components AS BLOB)) + length(CAST(data AS BLOB))";
/// How long a statement waits for another connection's lock (an export snapshot, say).
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// The schema of [`RELEASE_2_0_0`], exactly as 2.0.0 wrote it: never edit it, not even the
/// whitespace inside a statement; a change goes in [`SINCE_2_0_0`] and the migration. A fresh
/// store runs it and then [`SINCE_2_0_0`], as the migration does, so both store the same schema
/// text ([`check_archived`] compares it).
const SCHEMA: &str = r#"
    CREATE TABLE surfaces (
        id TEXT PRIMARY KEY,
        position INTEGER NOT NULL,
        catalog_id TEXT NOT NULL,
        components TEXT NOT NULL,
        data TEXT NOT NULL,
        updated_ms INTEGER NOT NULL,
        surface_key TEXT NOT NULL,
        conversation_id TEXT
    );
"#;

/// What [`SURFACES_VERSION`] adds to [`RELEASE_2_0_0`]'s schema.
const SINCE_2_0_0: &str = r#"
    CREATE TABLE ui_slots (
        slot TEXT NOT NULL,
        ext TEXT NOT NULL,
        key TEXT NOT NULL,
        conversation_id TEXT NOT NULL DEFAULT '',
        catalog_id TEXT NOT NULL,
        components TEXT NOT NULL,
        data TEXT NOT NULL,
        ord INTEGER NOT NULL,
        set_ms INTEGER NOT NULL,
        PRIMARY KEY (slot, ext, key, conversation_id)
    );
"#;

#[derive(Debug, thiserror::Error)]
pub enum SurfaceError {
    #[error("invalid surface: {0}")]
    Invalid(String),
    #[error("LimitExceeded: at most {MAX_SURFACES} pinned surfaces")]
    Full,
    /// A data update over [`MAX_UPDATE_VALUE_BYTES`], or one that would take a surface over
    /// [`MAX_SURFACE_BYTES`].
    #[error("LimitExceeded: {0}")]
    TooLarge(String),
    #[error("no surface {0}")]
    NotFound(String),
    #[error(
        "surfaces.db has version {0}, but this build reads only version {SURFACES_VERSION}: clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage)"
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
    /// The A2UI `surfaceId` the surface was pinned from (`^[A-Za-z0-9_-]{1,64}$`); data
    /// updates address it by this.
    pub surface_key: String,
    /// The conversation it was pinned from (same pattern), if known.
    pub conversation_id: Option<String>,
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
    pub surface_key: String,
    pub conversation_id: Option<String>,
}

/// The read-write connection, owned by the running [`crate::agent::Agent`].
pub struct SurfaceStore {
    conn: Mutex<Connection>,
    /// Bumped after every committed write ([`SurfaceStore::changes`]).
    changes: watch::Sender<u64>,
}

impl SurfaceStore {
    /// Opens `db_dir/surfaces.db`, creating it (and `db_dir`) at the current version if needed and
    /// migrating one at [`RELEASE_2_0_0`]; any other stored version is [`SurfaceError::Version`]
    /// and the file is left untouched.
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
                tx.execute_batch(SINCE_2_0_0)?;
                tx.pragma_update(None, "user_version", SURFACES_VERSION)?;
                tx.commit()?;
            }
            RELEASE_2_0_0 => {
                let tx = c.transaction()?;
                tx.execute_batch(SINCE_2_0_0)?;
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
            changes: watch::Sender::new(0),
        })
    }

    /// Ticks after every committed pin, unpin or data update (the value counts them).
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    pub(crate) fn changed(&self) {
        self.changes.send_modify(|n| *n = n.wrapping_add(1));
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
            "INSERT INTO surfaces(id, position, catalog_id, components, data, updated_ms, \
             surface_key, conversation_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                last.unwrap_or(0) + 1,
                s.catalog_id,
                s.components_json,
                s.data_json,
                ms(now_ms),
                s.surface_key,
                s.conversation_id,
            ],
        )?;
        tx.commit()?;
        drop(c);
        self.changed();
        Ok(id)
    }

    /// Sets `value` at JSON Pointer `pointer` ([`apply_pointer`]: A2UI `updateDataModel`
    /// semantics) in the data of every surface pinned with key `surface_key` and, when
    /// `conversation_id` is given, from that conversation (F12). Returns how many changed (0
    /// when none matches). All or nothing: a bad key or pointer is [`SurfaceError::Invalid`];
    /// a `value` over [`MAX_UPDATE_VALUE_BYTES`], or a result that would take any of them over
    /// [`MAX_SURFACE_BYTES`], is [`SurfaceError::TooLarge`]; either way nothing changes.
    pub fn update_data(
        &self,
        surface_key: &str,
        conversation_id: Option<&str>,
        pointer: &str,
        value: Value,
        now_ms: u64,
    ) -> Result<usize, SurfaceError> {
        check_key("surface key", surface_key)?;
        if let Some(c) = conversation_id {
            check_key("conversation id", c)?;
        }
        let size = serde_json::to_string(&value)
            .map_err(|e| SurfaceError::Invalid(e.to_string()))?
            .len();
        if size > MAX_UPDATE_VALUE_BYTES {
            return Err(SurfaceError::TooLarge(format!(
                "a {size}-byte value; one update carries at most {MAX_UPDATE_VALUE_BYTES}"
            )));
        }
        // The pointer is checked even when no surface matches.
        apply_pointer(
            &mut Value::Object(Default::default()),
            pointer,
            value.clone(),
        )
        .map_err(SurfaceError::Invalid)?;
        let mut c = self.lock();
        let tx = c.transaction()?;
        let rows: Vec<(String, String, String)> = {
            let mut stmt = tx.prepare(
                "SELECT id, components, data FROM surfaces \
                 WHERE surface_key = ?1 AND (?2 IS NULL OR conversation_id = ?2)",
            )?;
            let rows = stmt.query_map(params![surface_key, conversation_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (id, components, data) in &rows {
            let mut data: Value = serde_json::from_str(data)
                .map_err(|e| SurfaceError::Invalid(format!("surface {id} data: {e}")))?;
            apply_pointer(&mut data, pointer, value.clone()).map_err(SurfaceError::Invalid)?;
            let data = data.to_string();
            // Stored data must stay readable (serde_json reads at most 128 levels back).
            if let Err(e) = serde_json::from_str::<Value>(&data) {
                return Err(SurfaceError::Invalid(format!(
                    "the update would make surface {id} data unreadable: {e}"
                )));
            }
            let size = components.len() + data.len();
            if size > MAX_SURFACE_BYTES {
                return Err(SurfaceError::TooLarge(format!(
                    "the update would make surface {id} {size} bytes of components and data; \
                     at most {MAX_SURFACE_BYTES}"
                )));
            }
            tx.execute(
                "UPDATE surfaces SET data = ?1, updated_ms = ?2 WHERE id = ?3",
                params![data, ms(now_ms), id],
            )?;
        }
        tx.commit()?;
        drop(c);
        if !rows.is_empty() {
            self.changed();
        }
        Ok(rows.len())
    }

    /// Applies A2UI v1.0 messages (`render_ui`'s, through host function `surface_apply`) to
    /// the pins of conversation `conversation_id` whose `surface_key` is the message's
    /// `surfaceId`, in order:
    /// - `createSurface` resets the pin to the new surface: its `catalogId` (which must be
    ///   [`BASIC_CATALOG_V1`], as [`SurfaceStore::pin`] requires), its `components` (else `[]`)
    ///   and its `dataModel` (else `{}`);
    /// - `updateComponents` upserts its components by `id` (a known id is replaced in place,
    ///   a new one goes last);
    /// - `updateDataModel` sets `value` at `path` (default `"/"`; [`apply_pointer`]), or
    ///   removes `path` when `value` is absent or `null` ([`remove_pointer`]);
    /// - `deleteSurface` leaves the pin: only the user unpins.
    ///
    /// Each changed pin is checked again ([`validate_components`], a data object, at most
    /// [`MAX_SURFACE_BYTES`]). Any other message, a bad key or pointer, or a failed check
    /// changes nothing ([`SurfaceError::Invalid`], or [`SurfaceError::TooLarge`] for the cap).
    /// Returns how many pins changed; [`SurfaceStore::changes`] ticks when that is not 0.
    pub fn apply_messages(
        &self,
        conversation_id: &str,
        messages: &[Value],
        now_ms: u64,
    ) -> Result<usize, SurfaceError> {
        check_key("conversation id", conversation_id)?;
        let ops = messages
            .iter()
            .enumerate()
            .map(|(i, m)| {
                surface_op(m).map_err(|why| SurfaceError::Invalid(format!("message {i}: {why}")))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut c = self.lock();
        let tx = c.transaction()?;
        // The pins each key names, read once, in Home order; `changed` marks those written.
        let mut pins: BTreeMap<String, Vec<Pin>> = BTreeMap::new();
        for (i, (key, op)) in ops.into_iter().enumerate() {
            if !pins.contains_key(&key) {
                let mut stmt = tx.prepare(
                    "SELECT id, catalog_id, components, data FROM surfaces \
                     WHERE surface_key = ?1 AND conversation_id = ?2 ORDER BY position",
                )?;
                let rows = stmt
                    .query_map(params![key, conversation_id], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                    })?
                    .collect::<rusqlite::Result<Vec<(String, String, String, String)>>>()?;
                let read = rows
                    .into_iter()
                    .map(|(id, catalog_id, components, data)| {
                        Pin::read(id, catalog_id, &components, &data)
                    })
                    .collect::<Result<_, _>>()?;
                pins.insert(key.clone(), read);
            }
            for pin in pins.get_mut(&key).expect("read above") {
                pin.apply(&op)
                    .map_err(|why| SurfaceError::Invalid(format!("message {i}: {why}")))?;
            }
        }
        let mut written = 0;
        for pin in pins.values().flatten().filter(|p| p.changed) {
            let (components, data) = pin.checked()?;
            tx.execute(
                "UPDATE surfaces SET catalog_id = ?1, components = ?2, data = ?3, updated_ms = ?4 \
                 WHERE id = ?5",
                params![pin.catalog_id, components, data, ms(now_ms), pin.id],
            )?;
            written += 1;
        }
        tx.commit()?;
        drop(c);
        if written > 0 {
            self.changed();
        }
        Ok(written)
    }

    /// Removes surface `id` from Home.
    pub fn unpin(&self, id: &str) -> Result<(), SurfaceError> {
        let n = self
            .lock()
            .execute("DELETE FROM surfaces WHERE id = ?1", [id])?;
        if n == 0 {
            return Err(SurfaceError::NotFound(id.to_owned()));
        }
        self.changed();
        Ok(())
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A fresh read-only connection to `db_dir/surfaces.db` and its version ([`SURFACES_VERSION`],
/// or [`RELEASE_2_0_0`] until the store migrates it: the same `surfaces`, no `ui_slots`), or
/// `None` when there is nothing to read yet (no file, or one created but not yet given its
/// schema, a start cut off in between). Any other stored version is [`SurfaceError::Version`].
pub(crate) fn open_read_only(db_dir: &Path) -> Result<Option<(Connection, i64)>, SurfaceError> {
    let path = db_dir.join(SURFACES_DB);
    if !path.exists() {
        return Ok(None);
    }
    let c = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    harden(&c)?;
    c.busy_timeout(BUSY_TIMEOUT)?;
    match user_version(&c)? {
        v @ (SURFACES_VERSION | RELEASE_2_0_0) => Ok(Some((c, v))),
        0 => Ok(None),
        other => Err(SurfaceError::Version(other)),
    }
}

/// The pinned surfaces in Home order, read with a fresh read-only connection (no agent
/// needed). A missing file, or one never given a schema, is an empty Home. Read defensively,
/// since the file may come from a restored archive: rows over [`MAX_SURFACE_BYTES`] are
/// skipped and at most [`MAX_SURFACES`] are returned.
pub fn read_home(db_dir: &Path) -> Result<Vec<StoredSurface>, SurfaceError> {
    let Some((c, _)) = open_read_only(db_dir)? else {
        return Ok(vec![]);
    };
    let mut stmt = c.prepare(&format!(
        "SELECT id, catalog_id, components, data, updated_ms, surface_key, conversation_id \
         FROM surfaces \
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
                surface_key: r.get(5)?,
                conversation_id: r.get(6)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Checks an untrusted `surfaces.db` (an archive's): its version must be [`SURFACES_VERSION`] or
/// [`RELEASE_2_0_0`] (an export made by 2.0.0, migrated when the store first opens it), its
/// `sqlite_schema` rows exactly those of a fresh store of that version (so it carries no extra table,
/// index, view or trigger that [`SurfaceStore`] would then run), and its rows within what a
/// pin allows: at most [`MAX_SURFACES`], none over [`MAX_SURFACE_BYTES`].
pub(crate) fn check_archived(c: &Connection) -> Result<(), SurfaceError> {
    let version = user_version(c)?;
    let fresh = Connection::open_in_memory()?;
    match version {
        SURFACES_VERSION => fresh.execute_batch(&format!("{SCHEMA}{SINCE_2_0_0}"))?,
        RELEASE_2_0_0 => fresh.execute_batch(SCHEMA)?,
        _ => return Err(SurfaceError::Version(version)),
    }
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

fn ms(now_ms: u64) -> i64 {
    i64::try_from(now_ms).unwrap_or(i64::MAX)
}

/// `^[A-Za-z0-9_-]{1,64}$`, else [`SurfaceError::Invalid`] naming `what`.
pub(crate) fn check_key(what: &str, key: &str) -> Result<(), SurfaceError> {
    let ok = (1..=MAX_KEY_LEN).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !ok {
        return Err(SurfaceError::Invalid(format!(
            "{what} {:?} is not 1 to {MAX_KEY_LEN} of A-Z, a-z, 0-9, _ and -",
            key.chars().take(MAX_KEY_LEN + 1).collect::<String>()
        )));
    }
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

/// One A2UI v1.0 message, as [`SurfaceStore::apply_messages`] applies it.
enum SurfaceOp {
    Create {
        catalog_id: String,
        components: Vec<Value>,
        data: Value,
    },
    Components(Vec<Value>),
    SetData {
        path: String,
        value: Value,
    },
    RemoveData {
        path: String,
    },
    Delete,
}

/// `m`'s `surfaceId` and what it does, or why it is not an A2UI v1.0 surface message.
fn surface_op(m: &Value) -> Result<(String, SurfaceOp), String> {
    let Some(o) = m.as_object() else {
        return Err("not an object".into());
    };
    if o.get("version").and_then(Value::as_str) != Some("1.0") {
        return Err("not an A2UI v1.0 message".into());
    }
    let mut kinds = o.iter().filter(|(k, _)| k.as_str() != "version");
    let (Some((kind, body)), None) = (kinds.next(), kinds.next()) else {
        return Err("not one surface message".into());
    };
    let Some(body) = body.as_object() else {
        return Err(format!("{kind} is not an object"));
    };
    let Some(key) = body.get("surfaceId").and_then(Value::as_str) else {
        return Err(format!("{kind} has no string surfaceId"));
    };
    check_key("surface key", key).map_err(|e| e.to_string())?;
    let list = |what: &str| match body.get(what) {
        None => Ok(vec![]),
        Some(Value::Array(a)) => Ok(a.clone()),
        Some(_) => Err(format!("{kind}.{what} is not a list")),
    };
    let op = match kind.as_str() {
        "createSurface" => SurfaceOp::Create {
            catalog_id: body
                .get("catalogId")
                .and_then(Value::as_str)
                .ok_or("createSurface has no string catalogId")?
                .to_owned(),
            components: list("components")?,
            data: match body.get("dataModel") {
                None => Value::Object(Default::default()),
                Some(d @ Value::Object(_)) => d.clone(),
                Some(_) => return Err("createSurface.dataModel is not an object".into()),
            },
        },
        "updateComponents" => {
            if !body.get("components").is_some_and(Value::is_array) {
                return Err("updateComponents.components is not a list".into());
            }
            SurfaceOp::Components(list("components")?)
        }
        "updateDataModel" => {
            let path = match body.get("path") {
                None => "/".to_owned(),
                Some(Value::String(p)) => p.clone(),
                Some(_) => return Err("updateDataModel.path is not a string".into()),
            };
            // v1.0 removes the entry for `null` as for no value (web_core `DataModel.set`).
            match body.get("value") {
                Some(Value::Null) | None => SurfaceOp::RemoveData { path },
                Some(value) => SurfaceOp::SetData {
                    path,
                    value: value.clone(),
                },
            }
        }
        "deleteSurface" => SurfaceOp::Delete,
        other => return Err(format!("{other:?} is not a surface message")),
    };
    Ok((key.to_owned(), op))
}

/// A pin as [`SurfaceStore::apply_messages`] changes it.
struct Pin {
    id: String,
    catalog_id: String,
    components: Vec<Value>,
    data: Value,
    changed: bool,
}

impl Pin {
    fn read(
        id: String,
        catalog_id: String,
        components: &str,
        data: &str,
    ) -> Result<Self, SurfaceError> {
        let bad =
            |what: &str, e: String| SurfaceError::Invalid(format!("surface {id} {what}: {e}"));
        let components = match serde_json::from_str(components) {
            Ok(Value::Array(a)) => a,
            Ok(_) => return Err(bad("components", "not a list".into())),
            Err(e) => return Err(bad("components", e.to_string())),
        };
        let data = serde_json::from_str(data).map_err(|e| bad("data", e.to_string()))?;
        Ok(Self {
            id,
            catalog_id,
            components,
            data,
            changed: false,
        })
    }

    fn apply(&mut self, op: &SurfaceOp) -> Result<(), String> {
        match op {
            SurfaceOp::Create {
                catalog_id,
                components,
                data,
            } => {
                if catalog_id != BASIC_CATALOG_V1 {
                    return Err(format!(
                        "catalog {catalog_id:?} is not the basic catalog v1.0"
                    ));
                }
                self.catalog_id = catalog_id.clone();
                self.components = vec![];
                self.upsert(components)?;
                self.data = data.clone();
            }
            SurfaceOp::Components(components) => self.upsert(components)?,
            SurfaceOp::SetData { path, value } => {
                apply_pointer(&mut self.data, path, value.clone())?
            }
            SurfaceOp::RemoveData { path } => remove_pointer(&mut self.data, path)?,
            SurfaceOp::Delete => return Ok(()),
        }
        self.changed = true;
        Ok(())
    }

    /// Replaces each of `components` with a known `id` in place; adds the others last.
    fn upsert(&mut self, components: &[Value]) -> Result<(), String> {
        for (i, c) in components.iter().enumerate() {
            let Some(id) = c.get("id").and_then(Value::as_str) else {
                return Err(format!("component {i} has no string id"));
            };
            match self
                .components
                .iter_mut()
                .find(|k| k.get("id").and_then(Value::as_str) == Some(id))
            {
                Some(known) => *known = c.clone(),
                None => self.components.push(c.clone()),
            }
        }
        Ok(())
    }

    /// The pin's components and data as stored, once they pass the pin checks.
    fn checked(&self) -> Result<(String, String), SurfaceError> {
        let invalid = |why: String| SurfaceError::Invalid(format!("surface {}: {why}", self.id));
        let components = Value::Array(self.components.clone());
        validate_components(&components).map_err(invalid)?;
        if !self.data.is_object() {
            return Err(invalid("data is not a JSON object".into()));
        }
        let (components, data) = (components.to_string(), self.data.to_string());
        // Stored data must stay readable (serde_json reads at most 128 levels back).
        for json in [&components, &data] {
            serde_json::from_str::<Value>(json)
                .map_err(|e| invalid(format!("the update would make it unreadable: {e}")))?;
        }
        let size = components.len() + data.len();
        if size > MAX_SURFACE_BYTES {
            return Err(SurfaceError::TooLarge(format!(
                "the update would make surface {} {size} bytes of components and data; at most \
                 {MAX_SURFACE_BYTES}",
                self.id
            )));
        }
        Ok((components, data))
    }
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
    check_key("surface key", &s.surface_key)?;
    if let Some(c) = &s.conversation_id {
        check_key("conversation id", c)?;
    }
    let size = s.components_json.len() + s.data_json.len();
    if size > MAX_SURFACE_BYTES {
        return invalid(&format!(
            "{size} bytes of components and data; at most {MAX_SURFACE_BYTES}"
        ));
    }
    let Ok(components) = serde_json::from_str::<Value>(&s.components_json) else {
        return invalid("components is not a JSON array");
    };
    validate_components(&components).map_err(SurfaceError::Invalid)?;
    if !matches!(serde_json::from_str(&s.data_json), Ok(Value::Object(_))) {
        return invalid("data is not a JSON object");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_2_0_0_is_migrated() {
        let dir = tempfile::tempdir().unwrap();
        {
            let c = Connection::open(dir.path().join(SURFACES_DB)).unwrap();
            c.execute_batch(SCHEMA).unwrap();
            c.execute(
                "INSERT INTO surfaces VALUES ('srf_1', 0, ?1, '[]', '{}', 1, 'k', NULL)",
                [BASIC_CATALOG_V1],
            )
            .unwrap();
            c.pragma_update(None, "user_version", RELEASE_2_0_0)
                .unwrap();
            check_archived(&c).unwrap();
        }
        // Until the store migrates it, the read-only readers see its surfaces and no slots.
        assert_eq!(read_home(dir.path()).unwrap().len(), 1);
        assert!(crate::ui_slots::read_slots(dir.path(), "c1", &[])
            .unwrap()
            .is_empty());
        drop(SurfaceStore::open(dir.path()).unwrap());
        let c = Connection::open(dir.path().join(SURFACES_DB)).unwrap();
        assert_eq!(user_version(&c).unwrap(), SURFACES_VERSION);
        check_archived(&c).unwrap();
        assert_eq!(read_home(dir.path()).unwrap().len(), 1);
    }

    #[test]
    fn fresh_store_passes_check_archived() {
        let dir = tempfile::tempdir().unwrap();
        drop(SurfaceStore::open(dir.path()).unwrap());
        let c = Connection::open(dir.path().join(SURFACES_DB)).unwrap();
        check_archived(&c).unwrap();
    }

    #[test]
    fn archive_with_slot_rows_passes_check_archived() {
        let dir = tempfile::tempdir().unwrap();
        drop(SurfaceStore::open(dir.path()).unwrap());
        let c = Connection::open(dir.path().join(SURFACES_DB)).unwrap();
        c.execute(
            "INSERT INTO ui_slots VALUES ('status', 'e', 'k', '', ?1, '[]', '{}', 0, 1)",
            [BASIC_CATALOG_V1],
        )
        .unwrap();
        check_archived(&c).unwrap();
        // 2.0.0's version has no `ui_slots`, so a file claiming it with one is refused.
        c.execute("PRAGMA user_version = 2", []).unwrap();
        assert!(matches!(check_archived(&c), Err(SurfaceError::Sql(_))));
        c.execute("PRAGMA user_version = 1", []).unwrap();
        assert!(matches!(check_archived(&c), Err(SurfaceError::Version(1))));
    }

    #[test]
    fn ids_are_random_hex() {
        let a = new_id().unwrap();
        assert_eq!(a.len(), 20);
        assert!(a[4..].bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(a, new_id().unwrap());
    }
}
