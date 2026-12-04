//! Rust's review record for skills (plan 2d Task 2; owner answer 2): a user skill reaches the
//! prompt and the composer only while the user has approved exactly its current files and left
//! it on.
//!
//! - **Hash.** A skill directory's hash is the extension snapshot's digest
//!   ([`crate::ext::Snapshot::digest`]: SHA-256 over its regular files in path order, each
//!   `path \0 len(u64 big-endian) bytes`) of the directory read under [`SKILL_RULES`]. A
//!   directory past a cap has none and is [`SkillState::TooLarge`].
//! - **Record.** `<data>/config/skills.json`, outside the VFS, written only by trusted UI (and
//!   test hooks), atomically: `{"version":1,"skills":{"<key>":{"hashes":{"<version>":"<hex>"},
//!   "on":true}}}`. Keys are [`SkillKey`]s; a user skill has the one version `user`. Any other
//!   `version` is refused with "delete the data directory" (CLAUDE.md: no migration). It is
//!   exported and restored with the rest of `config/` ([`crate::export`]).
//! - **Host functions** for the `skills` built-in only ([`SKILLS_EXT`]): `skills_check` answers
//!   which discovered directories are approved and on, with each one's current hash and, for
//!   one that is on, its `SKILL.md` text from the same read the hash was computed over (the
//!   built-in parses the listed name and description from that text only), and the record's
//!   generation, which moves on every record change (plan 2d F8; the built-in does not use it
//!   today: it asks for the states on every request, so it caches none);
//!   `ui_skills` carries the discovered index for Settings, cleaned and capped, merged with the
//!   record into [`Skills::watch`]. A built-in row is shown only while
//!   `/resources/skills/<dir>/SKILL.md` is a file in the read-only resources tree.
//!
//!   The `ext: "skills"` caller check is advisory, not a boundary: `ext` is the name JS
//!   reports, so a compromised runtime can name `skills` (as `surface_apply`'s doc says of
//!   its own check, `agent.rs`). Neither function grants anything or writes the record.
//! - **Hash cache.** Hashes are cached per directory, keyed on every regular file's relative
//!   path, size, mtime, ctime and inode (plan 2d F4), and reused only while all of them match.
//!   As git's index does with "racily clean" entries, a directory with a file changed within
//!   the last [`RACY_WINDOW`] is never cached: file times tick coarsely, so a same-size edit
//!   right after the hash could otherwise keep its times.
//!
//! JS only discovers and formats; the filter on [`Skills::check`] is UX, not a boundary against
//! a compromised runtime, which can already read `/files` (plan 2d, Security).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::io::{Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::broker::capability::card_unsafe;
use crate::ext::manifest::{is_name, is_version};
use crate::ext::snapshot::{check_path_within, is_segment, read_with, ReadError, Rules};
use crate::ext::snapshot::EXTENSION_RULES;
use crate::runtime::{json_host_fn, HostFn, HostTable};
use crate::ui::api::types::UiSkill;

/// One skill directory: at most 256 regular files of at most 1 MiB each and 4 MiB in all, at
/// most 8 path segments, any file type (assets may be binary).
pub const SKILL_RULES: Rules = Rules {
    max_files: 256,
    max_file_bytes: 1024 * 1024,
    max_total_bytes: 4 * 1024 * 1024,
    max_depth: 8,
    file_types: None,
    utf8_only: false,
};
/// The record format this build reads and writes.
pub const RECORD_VERSION: u32 = 1;
/// The record's file, in the configuration directory.
pub const RECORD_FILE: &str = "skills.json";
/// The largest record read, written, exported or restored.
pub const MAX_RECORD_BYTES: usize = 1024 * 1024;
/// The one built-in that may call the skill host functions.
pub const SKILLS_EXT: &str = "skills";
/// Where the user's skills live: `/files/skills/<dir>/SKILL.md`, one level deep (plan 2d F5).
pub const USER_SKILLS: &str = "/files/skills";
/// Where the built-in skills live.
pub const BUILTIN_SKILLS: &str = "/resources/skills";
/// The version every user skill is recorded under.
pub const USER_VERSION: &str = "user";
/// Most directories one `skills_check` names.
pub const MAX_CHECK_DIRS: usize = 256;
/// Largest `ui_skills` push, in bytes of JSON.
pub const MAX_UI_SKILLS_BYTES: usize = 512 * 1024;
/// Most skills one `ui_skills` push carries.
pub const MAX_UI_SKILLS: usize = 512;
/// The caps `ui_skills` cuts each string to, in characters.
pub const MAX_NAME_CHARS: usize = 64;
pub const MAX_DESCRIPTION_CHARS: usize = 1024;
pub const MAX_DIAGNOSTIC_CHARS: usize = 300;
/// Most diagnostics kept per skill.
pub const MAX_DIAGNOSTICS: usize = 32;
/// A directory with a file changed more recently than this is hashed on every check.
pub const RACY_WINDOW: Duration = Duration::from_secs(2);
/// Most directories whose hashes are cached; past it the cache starts over.
const MAX_CACHED: usize = 1024;
/// Most `SKILL.md` text the hash cache keeps; past it the cache starts again.
const MAX_CACHED_TEXT_BYTES: usize = 16 * 1024 * 1024;
/// Most `skillMd` text one `skills_check` answer carries (16 of the largest `SKILL.md`s).
pub const MAX_CHECK_TEXT_BYTES: usize = 16 * 1024 * 1024;
/// Most bytes of `SKILL.md` a skill invoked from the composer may have (plan 2d Caps,
/// `MAX_INVOKE_BYTES`); the runtime checks the same.
pub const MAX_INVOKE_BYTES: usize = 128 * 1024;

const LOG: &str = "pidroid::skills";

/// A skill's state for the prompt, the composer and Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillState {
    /// Approved with exactly these files, and on: listed.
    On,
    /// Approved with these files, turned off by the user.
    Off,
    /// Never approved (for this version).
    NeedsReview,
    /// Approved, but its files changed since.
    Changed,
    /// Past a [`SKILL_RULES`] cap: never listed.
    TooLarge,
    /// Another skill holds its name (the built-in decides precedence).
    NameTaken,
}

impl SkillState {
    /// The token the host functions and the UI carry.
    pub fn code(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
            Self::NeedsReview => "needs_review",
            Self::Changed => "changed",
            Self::TooLarge => "too_large",
            Self::NameTaken => "name_taken",
        }
    }

    /// Settings' text for the state; [`TakenBy::text`] gives the full text of `NameTaken`.
    pub fn text(self) -> &'static str {
        match self {
            Self::On => "On",
            Self::Off => "Off",
            Self::NeedsReview => "Needs review",
            Self::Changed => "Changed since review",
            Self::TooLarge => "Too large",
            Self::NameTaken => "Name taken",
        }
    }
}

/// A skill in the record: `user/<dir>` (`/files/skills/<dir>`), or `ext/<extension>/<root>`,
/// where `skill` is the skill directory's path inside the extension package (e.g.
/// `skills/trip-notes`; plan 2d Task 7 records these).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SkillKey {
    User(String),
    Ext { extension: String, skill: String },
}

impl fmt::Display for SkillKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::User(name) => write!(f, "user/{name}"),
            Self::Ext { extension, skill } => write!(f, "ext/{extension}/{skill}"),
        }
    }
}

impl FromStr for SkillKey {
    type Err = String;

    /// `user/<segment>` or `ext/<extension name>/<path>` (at most an extension's depth).
    fn from_str(s: &str) -> Result<Self, String> {
        let bad = || format!("{:?} is not a skill key", cut(s, 200));
        match s.split_once('/') {
            Some(("user", name)) if is_segment(name) => Ok(Self::User(name.into())),
            Some(("ext", rest)) => {
                let (extension, skill) = rest.split_once('/').ok_or_else(bad)?;
                if !is_name(extension) || check_path_within(skill, EXTENSION_RULES.max_depth).is_err()
                {
                    return Err(bad());
                }
                Ok(Self::Ext {
                    extension: extension.into(),
                    skill: skill.into(),
                })
            }
            _ => Err(bad()),
        }
    }
}

/// Why the record could not be read or changed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SkillsError {
    /// Another record format (no migration: CLAUDE.md).
    #[error("skills.json version {0} is not supported; delete the data directory")]
    Version(u64),
    /// The record is not one this build wrote.
    #[error("skills.json is unreadable ({0}); delete the data directory")]
    Corrupt(String),
    /// No such skill in the record, or none to approve.
    #[error("{0}")]
    NotFound(String),
    #[error("skills.json: {0}")]
    Io(String),
    /// [`Skills::check_invocable`]: no skill of that name is on (the name cleaned and cut).
    #[error("NotFound: no skill named {0} is on")]
    NotOn(String),
    /// [`Skills::check_invocable`]: its `SKILL.md` is over [`MAX_INVOKE_BYTES`].
    #[error("LimitExceeded: skill {name} is {bytes} bytes; at most {MAX_INVOKE_BYTES} can be used from the composer. Ask the agent to read it instead.")]
    InvokeTooLarge { name: String, bytes: usize },
}

/// One skill's record entry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    /// The approved hash per version (`user` for a user skill).
    hashes: BTreeMap<String, [u8; 32]>,
    on: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredRecord {
    #[allow(dead_code)]
    version: u64,
    skills: BTreeMap<String, StoredEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredEntry {
    hashes: BTreeMap<String, String>,
    on: bool,
}

/// The review record (`<config>/skills.json`; module docs). Every change is written before it
/// takes effect in memory: a failed write changes nothing.
#[derive(Debug)]
pub struct SkillRecord {
    path: PathBuf,
    skills: BTreeMap<SkillKey, Entry>,
}

impl SkillRecord {
    /// Reads `<config_dir>/skills.json` (an empty record when absent). Another version is
    /// [`SkillsError::Version`]; anything malformed [`SkillsError::Corrupt`].
    pub fn open(config_dir: &Path) -> Result<Self, SkillsError> {
        let path = config_dir.join(RECORD_FILE);
        let skills = match std::fs::File::open(&path) {
            Ok(f) => {
                let mut bytes = Vec::new();
                f.take(MAX_RECORD_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| SkillsError::Io(e.to_string()))?;
                parse_record(&bytes)?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(SkillsError::Io(e.to_string())),
        };
        Ok(Self { path, skills })
    }

    /// The state of skill `key` at `version` whose files hash to `hash` (`None`: past a cap).
    pub fn state(&self, key: &SkillKey, version: &str, hash: Option<[u8; 32]>) -> SkillState {
        let Some(hash) = hash else {
            return SkillState::TooLarge;
        };
        match self.skills.get(key) {
            Some(e) => match e.hashes.get(version) {
                None => SkillState::NeedsReview,
                Some(h) if *h != hash => SkillState::Changed,
                Some(_) if !e.on => SkillState::Off,
                Some(_) => SkillState::On,
            },
            None => SkillState::NeedsReview,
        }
    }

    /// Records that the user reviewed `key` at `version` with files hashing to `hash`, and
    /// turns it on.
    pub fn approve(
        &mut self,
        key: &SkillKey,
        version: &str,
        hash: [u8; 32],
    ) -> Result<(), SkillsError> {
        if !is_version(version) {
            return Err(SkillsError::NotFound(format!(
                "{:?} is not a version",
                cut(version, 64)
            )));
        }
        let mut next = self.skills.clone();
        let e = next.entry(key.clone()).or_insert(Entry {
            hashes: BTreeMap::new(),
            on: true,
        });
        e.hashes.insert(version.into(), hash);
        e.on = true;
        self.commit(next)
    }

    /// Turns `key` on or off; [`SkillsError::NotFound`] when it was never approved.
    pub fn set_on(&mut self, key: &SkillKey, on: bool) -> Result<(), SkillsError> {
        let mut next = self.skills.clone();
        next.get_mut(key)
            .ok_or_else(|| SkillsError::NotFound(format!("no skill {key} in the record")))?
            .on = on;
        self.commit(next)
    }

    /// Removes `key` (a deleted skill); nothing when it is not recorded.
    pub fn forget(&mut self, key: &SkillKey) -> Result<(), SkillsError> {
        if !self.skills.contains_key(key) {
            return Ok(());
        }
        let mut next = self.skills.clone();
        next.remove(key);
        self.commit(next)
    }

    /// Writes `next` atomically (a synced temporary file in the same directory, renamed over
    /// the record, then the directory synced), then keeps it.
    fn commit(&mut self, next: BTreeMap<SkillKey, Entry>) -> Result<(), SkillsError> {
        let bytes = serialize(&next);
        if bytes.len() > MAX_RECORD_BYTES {
            return Err(SkillsError::Io(format!(
                "the record would be {} bytes, over {MAX_RECORD_BYTES}",
                bytes.len()
            )));
        }
        let io = |e: std::io::Error| SkillsError::Io(e.to_string());
        let dir = self.path.parent().expect("the record has a directory");
        std::fs::create_dir_all(dir).map_err(io)?;
        let mut tmp = tempfile::Builder::new()
            .prefix(".skills-")
            .tempfile_in(dir)
            .map_err(io)?;
        tmp.write_all(&bytes).map_err(io)?;
        tmp.as_file().sync_all().map_err(io)?;
        tmp.persist(&self.path).map_err(|e| io(e.error))?;
        crate::datadir::sync_dir(dir).map_err(io)?;
        self.skills = next;
        Ok(())
    }
}

fn serialize(skills: &BTreeMap<SkillKey, Entry>) -> Vec<u8> {
    let map: serde_json::Map<String, Value> = skills
        .iter()
        .map(|(k, e)| {
            let hashes: serde_json::Map<String, Value> = e
                .hashes
                .iter()
                .map(|(v, h)| (v.clone(), Value::String(hex(h))))
                .collect();
            (k.to_string(), json!({"hashes": hashes, "on": e.on}))
        })
        .collect();
    json!({"version": RECORD_VERSION, "skills": map})
        .to_string()
        .into_bytes()
}

/// Checks a record's bytes as [`SkillRecord::open`] would (a restore checks the archive's).
pub(crate) fn check_record(bytes: &[u8]) -> Result<(), SkillsError> {
    parse_record(bytes).map(|_| ())
}

/// Parses a record's bytes, checking the version first, then every key, version and hash.
fn parse_record(bytes: &[u8]) -> Result<BTreeMap<SkillKey, Entry>, SkillsError> {
    let corrupt = |e: String| SkillsError::Corrupt(e);
    if bytes.len() > MAX_RECORD_BYTES {
        return Err(corrupt(format!("over {MAX_RECORD_BYTES} bytes")));
    }
    let v: Value = serde_json::from_slice(bytes).map_err(|e| corrupt(e.to_string()))?;
    match v.get("version").and_then(Value::as_u64) {
        Some(n) if n == u64::from(RECORD_VERSION) => {}
        Some(n) => return Err(SkillsError::Version(n)),
        None => return Err(corrupt("no version".into())),
    }
    let stored: StoredRecord = serde_json::from_value(v).map_err(|e| corrupt(e.to_string()))?;
    let mut out = BTreeMap::new();
    for (key, e) in stored.skills {
        let parsed: SkillKey = key.parse().map_err(corrupt)?;
        let mut hashes = BTreeMap::new();
        for (version, h) in e.hashes {
            if !is_version(&version) {
                return Err(corrupt(format!("{key}: {version:?} is not a version")));
            }
            let h = unhex(&h).ok_or_else(|| corrupt(format!("{key}: a hash is not SHA-256 hex")))?;
            hashes.insert(version, h);
        }
        out.insert(parsed, Entry { hashes, on: e.on });
    }
    Ok(out)
}

/// The hash of the skill directory `dir`: its [`SKILL_RULES`] snapshot's digest.
pub fn hash_dir(dir: &Path) -> Result<[u8; 32], ReadError> {
    Ok(read_with(dir, &SKILL_RULES)?.digest())
}

/// Lowercase hex.
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// At most `n` characters of `s`.
fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `s` as untrusted plain text for Settings: tabs and line breaks become spaces, other
/// card-unsafe characters (controls, format characters such as bidi overrides, separators)
/// U+FFFD; then cut to `max` characters.
pub(crate) fn clean(s: &str, max: usize) -> String {
    s.chars()
        .map(|c| match c {
            '\t' | '\n' | '\r' => ' ',
            c if card_unsafe(c) => '\u{FFFD}',
            c => c,
        })
        .take(max)
        .collect()
}

/// Where a skill comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Builtin,
    User,
}

impl Source {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "builtin" => Some(Self::Builtin),
            "user" => Some(Self::User),
            _ => None,
        }
    }
    fn code(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::User => "user",
        }
    }
    fn text(self) -> &'static str {
        match self {
            Self::Builtin => "Built in",
            Self::User => "Your skill",
        }
    }
}

/// The skill that holds a listed skill's name (plan 2d F6), as the built-in reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum TakenBy {
    Builtin,
    User(String),
    Extension(String),
}

impl TakenBy {
    /// Settings' text for [`SkillState::NameTaken`].
    fn text(&self) -> String {
        match self {
            Self::Builtin => "Name taken by a built-in skill".into(),
            Self::User(name) => format!("Name taken by your skill {name}"),
            Self::Extension(ext) => format!("Name taken by extension {ext}"),
        }
    }
}

/// One skill of the last `ui_skills` push, checked and cleaned.
#[derive(Debug, Clone)]
struct Listed {
    name: String,
    description: String,
    /// The directory's last segment (under [`USER_SKILLS`] or [`BUILTIN_SKILLS`]).
    dir: String,
    source: Source,
    diagnostics: Vec<String>,
    scripts: i64,
    taken_by: Option<TakenBy>,
}

/// What hashing a directory gave.
enum Hashed {
    /// The hash, and the directory's `SKILL.md` from the same read, if it is there and UTF-8.
    Hash([u8; 32], Option<Arc<str>>),
    /// Past a [`SKILL_RULES`] cap, or holding something other than regular files.
    TooLarge,
    /// Not there (or not a directory), or unreadable right now.
    Absent,
}

/// One regular file's identity for the hash cache.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stamp {
    rel: PathBuf,
    len: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
    ino: u64,
}

/// The user's skills' review state for one data directory: the record, the hash cache, the
/// built-in's last index and its merged view for Settings. Its methods block on file I/O.
pub struct Skills {
    vfs_root: PathBuf,
    record: Mutex<SkillRecord>,
    /// Moves on every record change ([`Skills::generation`]).
    generation: AtomicU64,
    cache: Mutex<HashMap<PathBuf, (Vec<Stamp>, [u8; 32], Option<Arc<str>>)>>,
    racy: Mutex<Duration>,
    /// Directories hashed (cache misses), for tests.
    hashed: AtomicU64,
    listing: Mutex<Vec<Listed>>,
    /// Held across each merge and its publish, so an older view never replaces a newer one.
    publish: Mutex<()>,
    ui: watch::Sender<Arc<Vec<UiSkill>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Skills {
    /// Opens the record in `config_dir` ([`SkillRecord::open`]); `vfs_root` holds the mounts.
    pub fn open(config_dir: &Path, vfs_root: &Path) -> Result<Arc<Self>, SkillsError> {
        Ok(Arc::new(Self {
            vfs_root: vfs_root.to_path_buf(),
            record: Mutex::new(SkillRecord::open(config_dir)?),
            generation: AtomicU64::new(1),
            cache: Mutex::new(HashMap::new()),
            racy: Mutex::new(RACY_WINDOW),
            hashed: AtomicU64::new(0),
            listing: Mutex::new(Vec::new()),
            publish: Mutex::new(()),
            ui: watch::Sender::new(Arc::new(Vec::new())),
        }))
    }

    /// The record's generation: it moves on every change ([`Skills::approve`],
    /// [`Skills::set_on`], [`Skills::forget`]), and `skills_check` returns it.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// The skills for Settings: the built-in's last index merged with the record, published
    /// again on every push and record change.
    pub fn watch(&self) -> watch::Receiver<Arc<Vec<UiSkill>>> {
        self.ui.subscribe()
    }

    /// The state of user skill `key` now (its files hashed, or the cached hash).
    pub fn state(&self, key: &SkillKey) -> SkillState {
        let SkillKey::User(name) = key else {
            return SkillState::NeedsReview;
        };
        let hash = match self.hash_user(name) {
            Hashed::Hash(h, _) => Some(h),
            Hashed::TooLarge => None,
            Hashed::Absent => return SkillState::NeedsReview,
        };
        lock(&self.record).state(key, USER_VERSION, hash)
    }

    /// [`SkillRecord::approve`], then a new generation and view.
    pub fn approve(
        &self,
        key: &SkillKey,
        version: &str,
        hash: [u8; 32],
    ) -> Result<(), SkillsError> {
        lock(&self.record).approve(key, version, hash)?;
        self.changed();
        Ok(())
    }

    /// [`SkillRecord::set_on`], then a new generation and view.
    pub fn set_on(&self, key: &SkillKey, on: bool) -> Result<(), SkillsError> {
        lock(&self.record).set_on(key, on)?;
        self.changed();
        Ok(())
    }

    /// [`SkillRecord::forget`], then a new generation and view.
    pub fn forget(&self, key: &SkillKey) -> Result<(), SkillsError> {
        lock(&self.record).forget(key)?;
        self.changed();
        Ok(())
    }

    /// Test-only (plan 2d F7): approves user skill `key` with its files as they are now and
    /// returns their hash.
    #[cfg(feature = "test-hooks")]
    pub fn debug_approve_current(&self, key: &SkillKey) -> Result<[u8; 32], SkillsError> {
        let SkillKey::User(name) = key else {
            return Err(SkillsError::NotFound(format!("{key} is not a user skill")));
        };
        let Hashed::Hash(h, _) = self.hash_user(name) else {
            return Err(SkillsError::NotFound(format!(
                "{USER_SKILLS}/{name} is missing or too large"
            )));
        };
        self.approve(key, USER_VERSION, h)?;
        Ok(h)
    }

    /// Test-only: the racy window ([`RACY_WINDOW`]); zero caches files written just now.
    #[cfg(feature = "test-hooks")]
    pub fn debug_set_racy_window(&self, window: Duration) {
        *lock(&self.racy) = window;
    }

    /// Test-only: how many times a directory was hashed (not taken from the cache).
    #[cfg(feature = "test-hooks")]
    pub fn debug_hash_count(&self) -> u64 {
        self.hashed.load(Ordering::SeqCst)
    }

    fn changed(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.publish();
    }

    /// `skills_check`'s answer for `dirs` (each already checked to be `/files/skills/<dir>`):
    /// each directory that is there, once, with its name, hash (`null` past a cap) and state,
    /// and the generation read before the states. A directory that is on also carries
    /// `skillMd`: its `SKILL.md` from the very read the hash was computed over (exact; `null`
    /// when not UTF-8; at most [`SKILL_RULES`]' 1 MiB per file), so the text the built-in lists is the text the
    /// user reviewed. Past [`MAX_CHECK_TEXT_BYTES`] of texts in one answer, later ones are
    /// `null` (not listed: the built-in asks for few dirs at a time).
    fn check(&self, dirs: &[String]) -> Value {
        let generation = self.generation();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut text_bytes = 0usize;
        for dir in dirs {
            if !seen.insert(dir.as_str()) {
                continue;
            }
            let name = user_dir(dir).expect("checked by the host function");
            let (hash, md) = match self.hash_user(name) {
                Hashed::Hash(h, md) => (Some(h), md),
                Hashed::TooLarge => (None, None),
                Hashed::Absent => continue,
            };
            let key = SkillKey::User(name.into());
            let state = lock(&self.record).state(&key, USER_VERSION, hash);
            let mut entry = json!({
                "dir": dir,
                "name": name,
                "hash": hash.map(|h| hex(&h)),
                "state": state.code(),
            });
            if state == SkillState::On {
                let md = md.filter(|t| text_bytes + t.len() <= MAX_CHECK_TEXT_BYTES);
                text_bytes += md.as_ref().map_or(0, |t| t.len());
                entry["skillMd"] = md.map_or(Value::Null, |t| Value::String(t.to_string()));
            }
            out.push(entry);
        }
        json!({ "skills": out, "generation": generation })
    }

    /// Whether skill `name` may be invoked from the composer now (plan 2d Task 4): a built-in
    /// (F26: `/resources/skills/<name>/SKILL.md` is a file in the read-only resources tree), or
    /// a user skill the last `ui_skills` push lists under that name, with no name clash, whose
    /// directory is approved and on with its current files ([`SkillRecord::state`] over a
    /// fresh hash) and whose `SKILL.md`, from that same read, is UTF-8 and at most
    /// [`MAX_INVOKE_BYTES`]. Otherwise [`SkillsError::NotOn`] or
    /// [`SkillsError::InvokeTooLarge`]. The runtime checks again when it builds the block,
    /// from the text `skills_check` sends; this check is Rust's own gate, so a refused name
    /// never reaches the runtime.
    pub fn check_invocable(&self, name: &str) -> Result<(), SkillsError> {
        let shown = || clean(name, MAX_NAME_CHARS);
        if is_segment(name) && self.builtin_exists(name) {
            return Ok(());
        }
        let dir = lock(&self.listing)
            .iter()
            .find(|l| l.source == Source::User && l.name == name && l.taken_by.is_none())
            .map(|l| l.dir.clone());
        let Some(dir) = dir else {
            return Err(SkillsError::NotOn(shown()));
        };
        let Hashed::Hash(h, Some(md)) = self.hash_user(&dir) else {
            return Err(SkillsError::NotOn(shown()));
        };
        let key = SkillKey::User(dir);
        if lock(&self.record).state(&key, USER_VERSION, Some(h)) != SkillState::On {
            return Err(SkillsError::NotOn(shown()));
        }
        if md.len() > MAX_INVOKE_BYTES {
            return Err(SkillsError::InvokeTooLarge {
                name: shown(),
                bytes: md.len(),
            });
        }
        Ok(())
    }

    /// Whether `/resources/skills/<dir>/SKILL.md` is a regular file on disk.
    fn builtin_exists(&self, dir: &str) -> bool {
        std::fs::symlink_metadata(self.vfs_root.join("resources/skills").join(dir).join("SKILL.md"))
            .is_ok_and(|m| m.is_file())
    }

    /// Hashes `/files/skills/<name>`, through the cache.
    fn hash_user(&self, name: &str) -> Hashed {
        let root = self.vfs_root.join("files/skills");
        match std::fs::symlink_metadata(&root) {
            Ok(m) if m.is_dir() => {}
            _ => return Hashed::Absent,
        }
        self.hash(&root.join(name))
    }

    fn hash(&self, dir: &Path) -> Hashed {
        match std::fs::symlink_metadata(dir) {
            Ok(m) if m.is_dir() => {}
            _ => return Hashed::Absent,
        }
        let racy = *lock(&self.racy);
        let stamps = stamps(dir, racy);
        if let Some(stamps) = &stamps {
            if let Some((cached, h, md)) = lock(&self.cache).get(dir) {
                if cached == stamps {
                    return Hashed::Hash(*h, md.clone());
                }
            }
        }
        self.hashed.fetch_add(1, Ordering::SeqCst);
        match read_with(dir, &SKILL_RULES) {
            Ok(snapshot) => {
                let h = snapshot.digest();
                let md: Option<Arc<str>> = snapshot
                    .files
                    .get("SKILL.md")
                    .and_then(|b| std::str::from_utf8(b).ok())
                    .map(Arc::from);
                let mut cache = lock(&self.cache);
                match stamps {
                    Some(stamps) => {
                        let text: usize = cache
                            .values()
                            .map(|(_, _, t)| t.as_ref().map_or(0, |t| t.len()))
                            .sum();
                        let adding = md.as_ref().map_or(0, |t| t.len());
                        if cache.len() >= MAX_CACHED || text + adding > MAX_CACHED_TEXT_BYTES {
                            cache.clear();
                        }
                        cache.insert(dir.to_path_buf(), (stamps, h, md.clone()));
                    }
                    None => {
                        cache.remove(dir);
                    }
                }
                Hashed::Hash(h, md)
            }
            Err(ReadError::Rules(_)) => Hashed::TooLarge,
            Err(ReadError::Io(e)) => {
                log::warn!(target: LOG, "hashing {}: {e}", dir.display());
                Hashed::Absent
            }
        }
    }

    /// Merges the last listing with the record and publishes it.
    fn publish(&self) {
        let _one = lock(&self.publish);
        let listing = lock(&self.listing).clone();
        let view: Vec<UiSkill> = listing.iter().map(|l| self.view(l)).collect();
        self.ui.send_replace(Arc::new(view));
    }

    fn view(&self, l: &Listed) -> UiSkill {
        let (state, state_text) = match (&l.taken_by, l.source) {
            (Some(t), _) => (SkillState::NameTaken, t.text()),
            (None, Source::Builtin) => (SkillState::On, SkillState::On.text().into()),
            (None, Source::User) => {
                let s = self.state(&SkillKey::User(l.dir.clone()));
                (s, s.text().into())
            }
        };
        UiSkill {
            name: l.name.clone(),
            description: l.description.clone(),
            source: l.source.code().into(),
            source_text: l.source.text().into(),
            state: state.code().into(),
            state_text,
            diagnostics: l.diagnostics.clone(),
            scripts: l.scripts,
        }
    }

    /// The host functions `skills_check` and `ui_skills`, for the `skills` built-in only.
    pub fn host_fns(self: &Arc<Self>) -> HostTable {
        let mut t = HostTable::new();
        t.insert("skills_check".into(), skills_check_fn(self.clone()));
        t.insert("ui_skills".into(), ui_skills_fn(self.clone()));
        t
    }
}

/// The file stamps of every regular file under `dir`, in path order; `None` when the walk
/// fails, meets anything but files and directories, or a file changed within `racy` (then the
/// directory is not cached).
fn stamps(dir: &Path, racy: Duration) -> Option<Vec<Stamp>> {
    let now = SystemTime::now();
    let mut out = Vec::new();
    let walk = walkdir::WalkDir::new(dir)
        .min_depth(1)
        .follow_links(false)
        .sort_by_file_name();
    for (i, entry) in walk.into_iter().enumerate() {
        // A directory past the caps is read (and refused) instead.
        if i > SKILL_RULES.max_files * 4 {
            return None;
        }
        let entry = entry.ok()?;
        let ft = entry.file_type();
        if ft.is_dir() {
            continue;
        }
        if !ft.is_file() {
            return None;
        }
        let m = entry.metadata().ok()?;
        let at = |s: i64, ns: i64| {
            UNIX_EPOCH + Duration::new(u64::try_from(s).unwrap_or(0), ns.clamp(0, 999_999_999) as u32)
        };
        let newest = at(m.mtime(), m.mtime_nsec()).max(at(m.ctime(), m.ctime_nsec()));
        if newest + racy > now {
            return None;
        }
        out.push(Stamp {
            rel: entry.path().strip_prefix(dir).ok()?.to_path_buf(),
            len: m.len(),
            mtime: (m.mtime(), m.mtime_nsec()),
            ctime: (m.ctime(), m.ctime_nsec()),
            ino: m.ino(),
        });
    }
    Some(out)
}

/// The `<dir>` of `/files/skills/<dir>` (one path segment), if `dir` is that.
fn user_dir(dir: &str) -> Option<&str> {
    dir.strip_prefix("/files/skills/").filter(|d| is_segment(d))
}

/// The `<dir>` of `/resources/skills/<dir>`, if `dir` is that.
fn builtin_dir(dir: &str) -> Option<&str> {
    dir.strip_prefix("/resources/skills/").filter(|d| is_segment(d))
}

/// Refuses a caller other than the `skills` built-in (plan 2d F16, as `ext_propose` does).
fn caller(v: &Value, name: &str) -> Result<(), String> {
    if v.get("ext").and_then(Value::as_str) != Some(SKILLS_EXT) {
        return Err(format!("BadHandle: only {SKILLS_EXT} calls {name}"));
    }
    Ok(())
}

/// Runs `f` on a blocking thread.
async fn blocking<T: Send + 'static>(
    what: &'static str,
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| format!("BadHandle: {what} panicked: {e}"))
}

/// Host function `skills_check` `{ext: "skills", dirs: [string]}` ->
/// `{skills: [{dir, name, hash, state, skillMd?}], generation}`. Each dir must be `/files/skills/<dir>`
/// (one segment of `[A-Za-z0-9._-]`; plan 2d F5), else the call is `invalid`; more than
/// [`MAX_CHECK_DIRS`] is `LimitExceeded`. A directory that is not there is left out; `name` is
/// its last segment; `hash` is `null` past a cap; `state` is a [`SkillState::code`]; `skillMd`
/// (only when `state` is `on`) is the `SKILL.md` text hashed with it, or `null` ([`Skills::check`]).
/// `generation` moves on every record change (plan 2d F8).
fn skills_check_fn(skills: Arc<Skills>) -> HostFn {
    json_host_fn(move |json: String| {
        let skills = skills.clone();
        async move {
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad skills_check arguments: {e}"))?;
            caller(&v, "skills_check")?;
            let dirs = v
                .get("dirs")
                .and_then(Value::as_array)
                .ok_or("BadHandle: skills_check needs dirs: [string]")?;
            if dirs.len() > MAX_CHECK_DIRS {
                return Err(format!(
                    "LimitExceeded: {} dirs; one check names at most {MAX_CHECK_DIRS}",
                    dirs.len()
                ));
            }
            let mut list = Vec::with_capacity(dirs.len());
            for d in dirs {
                let d = d.as_str().ok_or("BadHandle: skills_check needs dirs: [string]")?;
                if user_dir(d).is_none() {
                    return Err(format!(
                        "invalid: {:?} is not a {USER_SKILLS}/<dir> directory",
                        clean(d, 200)
                    ));
                }
                list.push(d.to_owned());
            }
            let out = blocking("skills_check", move || skills.check(&list)).await?;
            Ok(out.to_string())
        }
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ListedArg {
    name: String,
    description: String,
    dir: String,
    source: String,
    diagnostics: Vec<String>,
    #[serde(deserialize_with = "crate::host_args::safe_uint")]
    scripts: u64,
    #[serde(default)]
    taken_by: Option<TakenArg>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TakenArg {
    source: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    extension: Option<String>,
}

/// Checks and cleans one `ui_skills` item.
fn listed(a: ListedArg) -> Result<Listed, String> {
    let source = Source::parse(&a.source).ok_or_else(|| {
        format!(
            "BadHandle: ui_skills source {:?} is not builtin or user",
            clean(&a.source, 64)
        )
    })?;
    let dir = match source {
        Source::Builtin => builtin_dir(&a.dir),
        Source::User => user_dir(&a.dir),
    }
    .ok_or_else(|| {
        format!(
            "BadHandle: ui_skills dir {:?} is not a {} skill directory",
            clean(&a.dir, 200),
            source.code()
        )
    })?;
    let taken_by = match a.taken_by {
        None => None,
        Some(t) => Some(match t.source.as_str() {
            "builtin" => TakenBy::Builtin,
            "user" => TakenBy::User(clean(t.name.as_deref().unwrap_or(""), MAX_NAME_CHARS)),
            "extension" => TakenBy::Extension(clean(
                t.extension.as_deref().unwrap_or(""),
                MAX_NAME_CHARS,
            )),
            other => {
                return Err(format!(
                    "BadHandle: ui_skills takenBy source {:?} is not builtin, user or extension",
                    clean(other, 64)
                ))
            }
        }),
    };
    Ok(Listed {
        name: clean(&a.name, MAX_NAME_CHARS),
        description: clean(&a.description, MAX_DESCRIPTION_CHARS),
        dir: dir.to_owned(),
        source,
        diagnostics: a
            .diagnostics
            .iter()
            .take(MAX_DIAGNOSTICS)
            .map(|d| clean(d, MAX_DIAGNOSTIC_CHARS))
            .collect(),
        scripts: a.scripts.min(SKILL_RULES.max_files as u64) as i64,
        taken_by,
    })
}

/// Host function `ui_skills` `{ext: "skills", skills: [{name, description, dir, source,
/// diagnostics: [string], scripts, takenBy: {source, name?, extension?} | null}]}` -> `{}`:
/// the built-in's discovered index for Settings. More than [`MAX_UI_SKILLS_BYTES`] of JSON or
/// [`MAX_UI_SKILLS`] skills is `LimitExceeded`; a malformed item (unknown fields, a `source`
/// other than `builtin` or `user`, a `dir` outside that source's directory) is `BadHandle`.
/// Strings are cleaned and cut ([`MAX_NAME_CHARS`], [`MAX_DESCRIPTION_CHARS`],
/// [`MAX_DIAGNOSTIC_CHARS`]); a `builtin` row whose `/resources/skills/<dir>/SKILL.md` is not
/// a file is dropped; then the index is merged with the record ([`Skills::watch`]).
/// A refused push changes nothing.
fn ui_skills_fn(skills: Arc<Skills>) -> HostFn {
    json_host_fn(move |json: String| {
        let skills = skills.clone();
        async move {
            if json.len() > MAX_UI_SKILLS_BYTES {
                return Err(format!(
                    "LimitExceeded: ui_skills is {} bytes; at most {MAX_UI_SKILLS_BYTES}",
                    json.len()
                ));
            }
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad ui_skills arguments: {e}"))?;
            caller(&v, "ui_skills")?;
            let items = v
                .get("skills")
                .and_then(Value::as_array)
                .ok_or("BadHandle: ui_skills needs skills: [...]")?;
            if items.len() > MAX_UI_SKILLS {
                return Err(format!(
                    "LimitExceeded: {} skills; one push carries at most {MAX_UI_SKILLS}",
                    items.len()
                ));
            }
            let mut list = Vec::with_capacity(items.len());
            for item in items {
                let a: ListedArg = crate::host_args::parse(item)
                    .map_err(|e| format!("BadHandle: bad ui_skills item: {e}"))?;
                list.push(listed(a)?);
            }
            blocking("ui_skills", move || {
                // A built-in row only for a built-in skill that is there (Task 2 review M4):
                // JS cannot write `/resources`, so a pushed row cannot invent one.
                let mut list = list;
                list.retain(|l| l.source != Source::Builtin || skills.builtin_exists(&l.dir));
                *lock(&skills.listing) = list;
                skills.publish();
            })
            .await?;
            Ok("{}".to_string())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_replaces_and_cuts() {
        assert_eq!(clean("a\u{202e}b\tc\r\nd", 100), "a\u{fffd}b c  d");
        assert_eq!(clean("€€€", 2), "€€");
    }

    #[test]
    fn hex_round_trips() {
        let h = [0xab; 32];
        assert_eq!(unhex(&hex(&h)), Some(h));
        assert_eq!(unhex(&hex(&h).to_uppercase()), None);
        assert_eq!(unhex("ab"), None);
    }
}
