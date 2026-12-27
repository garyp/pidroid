//! UI slot entries: the A2UI surfaces extensions draw in the chat screen's slots (spec §5.2).
//!
//! They live in `surfaces.db`'s `ui_slots` table ([`SurfaceStore`]'s connection), so they keep
//! showing while the JS runtime is suspended. An entry is keyed by `(slot, ext, key, scope)`;
//! the scope is one conversation, or every conversation (stored as the empty string). A
//! conversation's entry overrides the global one with the same `(slot, ext, key)`.
//!
//! [`SurfaceStore::slots_for`] resolves what one conversation shows: stacking slots return
//! every entry, ordered by `ord`, then the extensions' load order, then key; `statusLine`
//! returns only the entry set last. Every holder of `statusLine` stays stored, so clearing the
//! newest shows the one before without any extension sending anything again.
//!
//! Every write ticks [`SurfaceStore::changes`]. The `/app` branch of an entry's data model is
//! the app's: stored data never holds one, and [`SurfaceStore::slot_update`] refuses to write it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::str::FromStr;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use crate::a2ui::{apply_pointer, validate_components};
use crate::surfaces::{
    check_key, open_read_only, SurfaceError, SurfaceStore, BASIC_CATALOG_V1,
    MAX_UPDATE_VALUE_BYTES, SURFACES_VERSION,
};

/// The app-defined catalog id slot entries may use besides [`BASIC_CATALOG_V1`].
pub const PIDROID_APP_CATALOG: &str = "pidroid-app";
/// Most keys one extension holds in one slot (across scopes).
pub const MAX_KEYS_PER_SLOT: i64 = 8;
/// Largest components plus data of one entry, in bytes.
pub const MAX_SLOT_ENTRY_BYTES: usize = 32 * 1024;

/// A UI slot, by its name in the extension API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SlotName {
    Status,
    StatusLine,
    AboveComposer,
    BelowComposer,
}

impl SlotName {
    /// The name as the extension API and the table spell it.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::StatusLine => "statusLine",
            Self::AboveComposer => "aboveComposer",
            Self::BelowComposer => "belowComposer",
        }
    }

    /// Whether the slot shows every entry (else only the entry set last).
    pub fn stacking(&self) -> bool {
        !matches!(self, Self::StatusLine)
    }
}

impl FromStr for SlotName {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        [
            Self::Status,
            Self::StatusLine,
            Self::AboveComposer,
            Self::BelowComposer,
        ]
        .into_iter()
        .find(|n| n.as_str() == s)
        .ok_or_else(|| {
            format!("{s:?} is not a slot (status, statusLine, aboveComposer or belowComposer)")
        })
    }
}

/// A surface to hold in a slot.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotSurfaceIn {
    pub catalog_id: String,
    /// A JSON array of A2UI v1.0 components.
    pub components: Value,
    /// A JSON object: the data model.
    pub data: Value,
}

/// A global surface an extension declares ([`SurfaceStore::slots_declare`]).
#[derive(Debug, Clone, PartialEq)]
pub struct SlotDecl {
    pub slot: SlotName,
    pub key: String,
    pub entry: SlotSurfaceIn,
    pub ord: i64,
}

/// A held slot entry, as [`SurfaceStore::slots_for`] resolves it.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotEntry {
    pub slot: SlotName,
    pub ext: String,
    pub key: String,
    /// The scope the entry was set in (`None`: every conversation).
    pub conversation_id: Option<String>,
    pub catalog_id: String,
    pub components: Value,
    pub data: Value,
    pub ord: i64,
    pub set_ms: i64,
}

const APP_OWNED: &str = "/app is the app's";

fn limit(why: String) -> SurfaceError {
    SurfaceError::TooLarge(why)
}

fn scope(conversation: Option<&str>) -> Result<&str, SurfaceError> {
    match conversation {
        None => Ok(""),
        Some(c) => {
            check_key("conversation id", c)?;
            Ok(c)
        }
    }
}

fn check_names(ext: &str, key: &str) -> Result<(), SurfaceError> {
    if ext.is_empty() {
        return Err(SurfaceError::Invalid("extension name is empty".into()));
    }
    check_key("slot key", key)
}

/// Whether `pointer` is `/app` or below it.
fn under_app(pointer: &str) -> bool {
    pointer == "/app" || pointer.starts_with("/app/")
}

fn has_app(data: &Value) -> bool {
    data.as_object().is_some_and(|o| o.contains_key("app"))
}

/// The entry checks; the first failure is the reason. Returns the stored JSON.
pub(crate) fn check_entry(e: &SlotSurfaceIn) -> Result<(String, String), SurfaceError> {
    if e.catalog_id != BASIC_CATALOG_V1 && e.catalog_id != PIDROID_APP_CATALOG {
        return Err(SurfaceError::Invalid(format!(
            "catalog {:?} is not the basic catalog v1.0 or {PIDROID_APP_CATALOG}",
            e.catalog_id
        )));
    }
    validate_components(&e.components).map_err(SurfaceError::Invalid)?;
    if !e.data.is_object() {
        return Err(SurfaceError::Invalid("data is not a JSON object".into()));
    }
    if has_app(&e.data) {
        return Err(SurfaceError::Invalid(APP_OWNED.into()));
    }
    let (components, data) = (e.components.to_string(), e.data.to_string());
    check_size(&components, &data)?;
    // Stored data must stay readable (serde_json reads at most 128 levels back).
    for json in [&components, &data] {
        serde_json::from_str::<Value>(json)
            .map_err(|err| SurfaceError::Invalid(format!("unreadable: {err}")))?;
    }
    Ok((components, data))
}

fn check_size(components: &str, data: &str) -> Result<(), SurfaceError> {
    let size = components.len() + data.len();
    if size > MAX_SLOT_ENTRY_BYTES {
        return Err(limit(format!(
            "a {size}-byte entry; components and data are at most {MAX_SLOT_ENTRY_BYTES}"
        )));
    }
    Ok(())
}

impl SurfaceStore {
    /// Holds `entry` at `(slot, ext, key)` in `conversation`'s scope (`None`: every
    /// conversation), replacing what was there, or clears the entry when `entry` is `None`.
    /// `ord` orders stacking slots; the entry's set time is `now_ms`. An entry is checked
    /// ([`SlotSurfaceIn`]: catalog, [`validate_components`], a data object without an `app`
    /// branch, at most [`MAX_SLOT_ENTRY_BYTES`]) and one extension holds at most
    /// [`MAX_KEYS_PER_SLOT`] keys in a slot; either way a refusal changes nothing.
    #[allow(clippy::too_many_arguments)]
    pub fn slot_set(
        &self,
        slot: SlotName,
        ext: &str,
        key: &str,
        conversation: Option<&str>,
        entry: Option<SlotSurfaceIn>,
        ord: i64,
        now_ms: u64,
    ) -> Result<(), SurfaceError> {
        check_names(ext, key)?;
        let scope = scope(conversation)?;
        let Some(entry) = entry else {
            let n = self.lock().execute(
                "DELETE FROM ui_slots \
                 WHERE slot = ?1 AND ext = ?2 AND key = ?3 AND conversation_id = ?4",
                params![slot.as_str(), ext, key, scope],
            )?;
            if n > 0 {
                self.changed();
            }
            return Ok(());
        };
        let (components, data) = check_entry(&entry)?;
        let mut c = self.lock();
        let tx = c.transaction()?;
        let row = Row {
            slot,
            ext,
            key,
            scope,
            catalog_id: &entry.catalog_id,
            components: &components,
            data: &data,
            ord,
        };
        put(&tx, &row, now_ms)?;
        tx.commit()?;
        drop(c);
        self.changed();
        Ok(())
    }

    /// Removes extension `ext`'s global entries at `remove`, then holds each of `slots` in the
    /// global scope, in one transaction. Each is checked as [`Self::slot_set`] checks it, and a
    /// refusal of any changes nothing.
    pub fn slots_declare(
        &self,
        ext: &str,
        slots: Vec<SlotDecl>,
        remove: &[(SlotName, String)],
        now_ms: u64,
    ) -> Result<(), SurfaceError> {
        let mut c = self.lock();
        let tx = c.transaction()?;
        let mut changed = 0;
        for (slot, key) in remove {
            check_names(ext, key)?;
            changed += tx.execute(
                "DELETE FROM ui_slots \
                 WHERE slot = ?1 AND ext = ?2 AND key = ?3 AND conversation_id = ''",
                params![slot.as_str(), ext, key],
            )?;
        }
        for d in slots {
            check_names(ext, &d.key)?;
            let (components, data) = check_entry(&d.entry)?;
            let row = Row {
                slot: d.slot,
                ext,
                key: &d.key,
                scope: "",
                catalog_id: &d.entry.catalog_id,
                components: &components,
                data: &data,
                ord: d.ord,
            };
            put(&tx, &row, now_ms)?;
            changed += 1;
        }
        tx.commit()?;
        drop(c);
        if changed > 0 {
            self.changed();
        }
        Ok(())
    }

    /// Sets `value` at JSON Pointer `pointer` in the data of the entry at
    /// `(slot, ext, key, conversation)` ([`apply_pointer`]: A2UI `updateDataModel` semantics).
    /// A pointer at or under `/app`, or a whole-model replace that brings an `app` branch, is
    /// [`SurfaceError::Invalid`] (`/app is the app's`); a missing entry is
    /// [`SurfaceError::NotFound`]; a `value` over [`MAX_UPDATE_VALUE_BYTES`] or a result over
    /// [`MAX_SLOT_ENTRY_BYTES`] is [`SurfaceError::TooLarge`]. A refusal changes nothing, and
    /// the entry's order and set time stay as they were.
    pub fn slot_update(
        &self,
        slot: SlotName,
        ext: &str,
        key: &str,
        conversation: Option<&str>,
        pointer: &str,
        value: Value,
    ) -> Result<(), SurfaceError> {
        check_names(ext, key)?;
        let scope = scope(conversation)?;
        if under_app(pointer) || (pointer == "/" && has_app(&value)) {
            return Err(SurfaceError::Invalid(APP_OWNED.into()));
        }
        let size = value.to_string().len();
        if size > MAX_UPDATE_VALUE_BYTES {
            return Err(limit(format!(
                "a {size}-byte value; one update carries at most {MAX_UPDATE_VALUE_BYTES}"
            )));
        }
        let mut c = self.lock();
        let tx = c.transaction()?;
        let row: Option<(String, String)> = tx
            .query_row(
                "SELECT components, data FROM ui_slots \
                 WHERE slot = ?1 AND ext = ?2 AND key = ?3 AND conversation_id = ?4",
                params![slot.as_str(), ext, key, scope],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((components, data)) = row else {
            return Err(SurfaceError::NotFound(format!(
                "slot entry {}/{ext}/{key}",
                slot.as_str()
            )));
        };
        let mut data: Value = serde_json::from_str(&data)
            .map_err(|e| SurfaceError::Invalid(format!("entry data: {e}")))?;
        apply_pointer(&mut data, pointer, value).map_err(SurfaceError::Invalid)?;
        let data = data.to_string();
        serde_json::from_str::<Value>(&data).map_err(|e| {
            SurfaceError::Invalid(format!("the update would make the data unreadable: {e}"))
        })?;
        check_size(&components, &data)?;
        tx.execute(
            "UPDATE ui_slots SET data = ?1 \
             WHERE slot = ?2 AND ext = ?3 AND key = ?4 AND conversation_id = ?5",
            params![data, slot.as_str(), ext, key, scope],
        )?;
        tx.commit()?;
        drop(c);
        self.changed();
        Ok(())
    }

    /// What `conversation` shows in every slot (module doc). `order` is the extensions' load
    /// order ([`crate::ext::loader::ExtTools::load_order`]); an extension not in it sorts
    /// after those that are, by name. Rows that cannot be read back (from a restored archive)
    /// are skipped.
    pub fn slots_for(
        &self,
        conversation: &str,
        order: &[String],
    ) -> Result<Vec<SlotEntry>, SurfaceError> {
        resolve(&self.lock(), conversation, order)
    }

    /// Deletes every entry of extension `ext`.
    pub fn slots_remove_ext(&self, ext: &str) -> Result<(), SurfaceError> {
        let n = self
            .lock()
            .execute("DELETE FROM ui_slots WHERE ext = ?1", [ext])?;
        if n > 0 {
            self.changed();
        }
        Ok(())
    }

    /// Deletes the entries of every extension not in `exts` (the loaded ones).
    pub fn slots_keep_only(&self, exts: &BTreeSet<String>) -> Result<(), SurfaceError> {
        let mut c = self.lock();
        let tx = c.transaction()?;
        let held: Vec<String> = {
            let mut stmt = tx.prepare("SELECT DISTINCT ext FROM ui_slots")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut removed = 0;
        for ext in held.iter().filter(|e| !exts.contains(*e)) {
            removed += tx.execute("DELETE FROM ui_slots WHERE ext = ?1", [ext])?;
        }
        tx.commit()?;
        drop(c);
        if removed > 0 {
            self.changed();
        }
        Ok(())
    }
}

/// A checked entry to write.
struct Row<'a> {
    slot: SlotName,
    ext: &'a str,
    key: &'a str,
    scope: &'a str,
    catalog_id: &'a str,
    components: &'a str,
    data: &'a str,
    ord: i64,
}

/// Writes `row`, unless it would give its extension more than [`MAX_KEYS_PER_SLOT`] keys in
/// the slot.
fn put(c: &Connection, row: &Row<'_>, now_ms: u64) -> Result<(), SurfaceError> {
    let others: i64 = c.query_row(
        "SELECT COUNT(DISTINCT key) FROM ui_slots \
         WHERE slot = ?1 AND ext = ?2 AND key <> ?3",
        params![row.slot.as_str(), row.ext, row.key],
        |r| r.get(0),
    )?;
    if others >= MAX_KEYS_PER_SLOT {
        return Err(limit(format!(
            "{} already holds {MAX_KEYS_PER_SLOT} keys in {}",
            row.ext,
            row.slot.as_str()
        )));
    }
    c.execute(
        "INSERT OR REPLACE INTO ui_slots(slot, ext, key, conversation_id, catalog_id, \
         components, data, ord, set_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            row.slot.as_str(),
            row.ext,
            row.key,
            row.scope,
            row.catalog_id,
            row.components,
            row.data,
            row.ord,
            i64::try_from(now_ms).unwrap_or(i64::MAX),
        ],
    )?;
    Ok(())
}

/// What `conversation` shows in every slot ([`SurfaceStore::slots_for`]), read from
/// `db_dir/surfaces.db` with a fresh read-only connection, so it works while no agent runs.
/// A missing file, or one never given a schema, shows nothing.
pub fn read_slots(
    db_dir: &Path,
    conversation: &str,
    order: &[String],
) -> Result<Vec<SlotEntry>, SurfaceError> {
    match open_read_only(db_dir)? {
        Some((c, SURFACES_VERSION)) => resolve(&c, conversation, order),
        // No file yet, or 2.0.0's, which has no slots until the store migrates it.
        _ => {
            check_key("conversation id", conversation)?;
            Ok(vec![])
        }
    }
}

/// [`SurfaceStore::slots_for`] on any connection to `surfaces.db`.
fn resolve(
    c: &Connection,
    conversation: &str,
    order: &[String],
) -> Result<Vec<SlotEntry>, SurfaceError> {
    check_key("conversation id", conversation)?;
    let rows: Vec<SlotEntry> = {
        let mut stmt = c.prepare(
            "SELECT slot, ext, key, conversation_id, catalog_id, components, data, ord, \
             set_ms FROM ui_slots WHERE conversation_id IN ('', ?1)",
        )?;
        let rows = stmt.query_map([conversation], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, i64>(8)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter_map(
                |(slot, ext, key, scope, catalog_id, components, data, ord, set_ms)| {
                    Some(SlotEntry {
                        slot: slot.parse().ok()?,
                        ext,
                        key,
                        conversation_id: (!scope.is_empty()).then_some(scope),
                        catalog_id,
                        components: serde_json::from_str(&components).ok()?,
                        data: serde_json::from_str(&data).ok()?,
                        ord,
                        set_ms,
                    })
                },
            )
            .collect()
    };
    // A conversation's entry replaces the global one with the same slot, extension, key.
    let mut by_id: BTreeMap<(SlotName, String, String), SlotEntry> = BTreeMap::new();
    for e in rows {
        let id = (e.slot, e.ext.clone(), e.key.clone());
        match by_id.get(&id) {
            Some(held) if held.conversation_id.is_some() && e.conversation_id.is_none() => {}
            _ => {
                by_id.insert(id, e);
            }
        }
    }
    let load = |ext: &str| order.iter().position(|o| o == ext).unwrap_or(usize::MAX);
    let mut stacking: Vec<SlotEntry> = vec![];
    let mut last: Option<SlotEntry> = None;
    for e in by_id.into_values() {
        if e.slot.stacking() {
            stacking.push(e);
        } else if last.as_ref().is_none_or(|l| {
            (
                e.set_ms,
                std::cmp::Reverse(load(&e.ext)),
                std::cmp::Reverse(&e.ext),
            ) > (
                l.set_ms,
                std::cmp::Reverse(load(&l.ext)),
                std::cmp::Reverse(&l.ext),
            )
        }) {
            last = Some(e);
        }
    }
    stacking.sort_by(|a, b| {
        (a.slot, a.ord, load(&a.ext), &a.ext, &a.key).cmp(&(
            b.slot,
            b.ord,
            load(&b.ext),
            &b.ext,
            &b.key,
        ))
    });
    stacking.extend(last);
    Ok(stacking)
}
