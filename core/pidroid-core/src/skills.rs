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
//!   `version` is refused with a "Clear storage" instruction (AGENTS.md, "Data compatibility"). It is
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
//! - **Settings → Skills** (plan 2d Task 5, trusted UI only): [`Skills::review`] reads a user
//!   skill's directory and [`Skills::import`] a `.zip`/`.skill` archive ([`read_archive`]) into
//!   a [`Snapshot`] staged in memory under a review id; [`Skills::approve_review`] records
//!   exactly the reviewed hash (an imported snapshot is written first, with
//!   [`Snapshot::replace_at`], and read back), and refuses with "Changed while reviewing; review
//!   again" when the files differ from what was shown. [`Skills::delete`] removes a user skill's
//!   directory and its record entry. Rust parses the name and description the review shows
//!   itself ([`frontmatter`]), never the runtime's parse.
//!
//! - **Pi packages** (plan 2f Task 7; spec "Pi package import", controller calls C0, C3–C5):
//!   [`Skills::import`] also takes a package ([`crate::pi_package::read_import`]) and stages
//!   only the items its review shows, in memory ([`Skills::approve_package`] writes them). An
//!   import never replaces anything the user has: a taken name is skipped on the review and
//!   checked again at write time, and every write is create-only ([`Snapshot::create_at`],
//!   [`crate::templates::write_new_template`]). 2d's single-skill import is unchanged.
//!
//! - **Proposals** (plan 2d Task 6, owner answer 3): host function `skill_propose` (the
//!   `skills` built-in's `propose_skill` only, [`SKILLS_EXT`]) snapshots the agent's draft
//!   `/workspace/skill-drafts/<name>`, read through the VFS under the call's lease, and stages it
//!   with its Inbox card ([`UiSkillProposal`]): at most [`MAX_PENDING_PROPOSALS`],
//!   dropped on restart (plan 2d F20). Only the user's answer in the Inbox
//!   ([`Skills::answer_proposal`]) writes it, through the same write, read-back and record path
//!   as an imported skill's Turn on.
//!
//! JS only discovers and formats; the filter on [`Skills::check`] is UX, not a boundary against
//! a compromised runtime, which can already read `/files` (plan 2d, Security).

mod diff;
mod proposal_store;
pub mod source;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::broker::capability::card_unsafe;
use crate::broker::capability::FsOp;
use crate::ext::manifest::{is_name, is_version};
use crate::ext::proposal::CardDiff;
use crate::ext::proposal::CardSkill;
use crate::ext::snapshot::EXTENSION_RULES;
use crate::ext::snapshot::{check_path_within, is_segment, read_with, ReadError, Rules};
use crate::ext::{ExtSkill, ExtensionStore, Snapshot};
use crate::pi_package::{read_import, Import, ImportRefusal, PackageRead};
use crate::runtime::{json_host_fn, HostFn, HostTable};
use crate::templates::{user_template_count, write_new_template, MAX_TEMPLATES};
use crate::ui::api::types::{
    UiImportResult, UiPackagePrompt, UiPackageReview, UiPackageSkill, UiSkill, UiSkillFile,
    UiSkillProposal, UiSkillReview, UiSkippedItem, UiTextPreview,
};
use crate::vfs::Vfs;
use source::SkillSource;

/// One skill directory: at most 256 regular files of at most 1 MiB each and 4 MiB in all, at
/// most 8 path segments, any file type (assets may be binary).
pub const SKILL_RULES: Rules = Rules {
    max_files: 256,
    max_file_bytes: 1024 * 1024,
    max_total_bytes: 4 * 1024 * 1024,
    max_depth: 8,
    file_types: None,
    utf8_only: false,
    whole_only: None,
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
/// Largest archive [`Skills::import`] reads (plan 2d Caps, "Import archive").
pub const MAX_IMPORT_ARCHIVE_BYTES: u64 = 8 * 1024 * 1024;
/// Most entries (files and directories) an imported archive may list.
pub const MAX_ARCHIVE_ENTRIES: usize = SKILL_RULES.max_files * 4;
/// Most bytes of text a review card or screen carries of `SKILL.md` or a prompt ([`UiTextPreview`]); the reader pages
/// the whole. It protects the size of a waiting card's message, sent again on every change: a preview draws 12 lines,
/// which on a tablet in landscape are under this. Not measured.
pub const PREVIEW_TEXT_BYTES: usize = 4 * 1024;
/// Largest `SKILL.md` a package's skill may have (plan 2d Caps: the install card's `MAX_DIFF_BYTES`).
pub const MAX_REVIEW_TEXT_BYTES: usize = crate::ext::proposal::MAX_DIFF_BYTES;
/// Most reviews staged at once, of either kind (a skill's or a package's; plan 2f Decision 3);
/// past it the oldest is dropped.
pub const MAX_STAGED_REVIEWS: usize = 8;
/// Most skills one package review shows (controller call C3); the rest are not shown.
pub const MAX_PACKAGE_SKILLS: usize = 32;
/// Most prompts one package review shows (C3).
pub const MAX_PACKAGE_PROMPTS: usize = 32;
/// Most review text one package review shows (C3): its skills' `SKILL.md` and its prompts'
/// bytes.
pub const MAX_PACKAGE_REVIEW_TEXT_BYTES: usize = 2 << 20;
/// Most extracted bytes of a package's selected items (every skill file and prompt text; C5):
/// past it the package is refused. With [`MAX_STAGED_REVIEWS`], staging holds at most 128 MiB.
pub const MAX_PACKAGE_EXTRACTED_BYTES: usize = 16 << 20;
/// The most characters of a package item's name, item path or reason on the review screen.
pub const MAX_PACKAGE_TEXT_CHARS: usize = 300;

const _: () = assert!(MAX_PACKAGE_SKILLS == 32 && MAX_PACKAGE_PROMPTS == 32);
const _: () = assert!(MAX_PACKAGE_REVIEW_TEXT_BYTES == 2 << 20);
const _: () = assert!(MAX_PACKAGE_EXTRACTED_BYTES == 16 << 20);

/// The plan's Copy (plan 2f), package review and import.
const NOT_SHOWN: &str = "Not shown: the package has more than fits one review";
const TEMPLATES_FULL: &str = "You have 200 prompts; delete some to import more";
const BUILTIN_TAKEN: &str = "Name taken by a built-in skill";
const NOTHING_TO_IMPORT: &str = "This package has no skills or prompts PiDroid can import.";
const OVER_EXTRACTED: &str = "The package is over 16 MiB of skills and prompts";
const REVIEW_CLOSED: &str = "This review is no longer open; review again";
const _: () = assert!(MAX_TEMPLATES == 200);

fn skill_taken(name: &str) -> String {
    format!("You already have a skill named {name}")
}

fn prompt_taken(name: &str) -> String {
    format!("You already have a prompt named {name}")
}
/// Most problems (skills that are not listed, and why) Settings shows.
pub const MAX_PROBLEMS: usize = 32;
/// Where the agent drafts skill `<name>` for `propose_skill`.
pub const SKILL_DRAFTS: &str = "/workspace/skill-drafts";
/// Most skill proposals waiting for an answer at once (as extensions', `ext::store`
/// `MAX_PENDING`).
pub const MAX_PENDING_PROPOSALS: usize = 8;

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
                if !is_name(extension)
                    || check_path_within(skill, EXTENSION_RULES.max_depth).is_err()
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
    /// Another record format (AGENTS.md, "Data compatibility").
    #[error("skills.json version {0} is not supported; clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage)")]
    Version(u64),
    /// The record is not one this build wrote.
    #[error("skills.json is unreadable ({0}); clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage)")]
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
    /// [`Skills::import`] or [`Skills::review`]: the archive or directory is not a skill PiDroid
    /// takes (plan 2d Copy, "Import refusal").
    #[error("Not a skill: {0}")]
    NotASkill(String),
    /// Fetching a skill from a git URL failed: the text is the screen's.
    #[error("{0}")]
    Fetch(String),
    /// [`Skills::approve_review`]: the files differ from the ones the review showed.
    #[error("Changed while reviewing; review again")]
    ChangedWhileReviewing,
    /// [`Skills::answer_proposal`]: the installed skill is not the one the card compared with.
    #[error(
        "The skill on your phone changed after this card was made. The changes shown are now up to date. Look again before you update."
    )]
    ProposalChanged,
    /// [`Skills::answer_proposal`]: the card has no diff yet.
    #[error("PiDroid is still comparing this skill. Try Add again in a moment.")]
    StillComparing,
    /// [`Skills::import`]: neither a skill nor a Pi package (plan 2f Copy, "Refusals").
    #[error("Not a skill or Pi package: {0}")]
    NotImportable(String),
    /// [`Skills::import`]: the whole text, shown as is: a package past a whole-archive cap or
    /// C5, one with nothing to import, or a single skill's 2d archive refusal (`Not a skill:
    /// <reason>`).
    #[error("{0}")]
    PackageRefused(String),
}

/// What [`Skills::import`] staged: a single skill (2d) or a Pi package (plan 2f).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportReview {
    Skill(UiSkillReview),
    Package(UiPackageReview),
}

/// One skill's record entry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    /// The approved hash per version (`user` for a user skill).
    hashes: BTreeMap<String, [u8; 32]>,
    on: bool,
    /// Where a user skill's approved files came from, if from a git URL.
    source: Option<SkillSource>,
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
    #[serde(default)]
    source: Option<SkillSource>,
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
        self.approve_from(key, version, hash, None)
    }

    /// [`SkillRecord::approve`], also setting where the files came from when `written` is
    /// `Some` (files written over whatever was there): the source, or `None` for files not from
    /// a git URL. `None` keeps the source recorded.
    pub fn approve_from(
        &mut self,
        key: &SkillKey,
        version: &str,
        hash: [u8; 32],
        written: Option<Option<SkillSource>>,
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
            source: None,
        });
        let before = e.hashes.insert(version.into(), hash);
        e.on = true;
        match written {
            Some(source) => e.source = source,
            // Approved with other files than were fetched: no commit names them.
            None if before.is_some_and(|b| b != hash) => {
                if let Some(source) = &mut e.source {
                    source.commit.clear();
                }
            }
            None => {}
        }
        self.commit(next)
    }

    /// Where `key`'s approved files came from, when from a git URL.
    pub fn source(&self, key: &SkillKey) -> Option<&SkillSource> {
        self.skills.get(key).and_then(|e| e.source.as_ref())
    }

    /// Records that the user reviewed `key` at `version` with files hashing to `hash` (an
    /// extension's install, plan 2d Task 7): a new key is turned on, an existing one keeps its
    /// on or off (owner answer 1, update rule).
    pub fn record_version(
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
        next.entry(key.clone())
            .or_insert(Entry {
                hashes: BTreeMap::new(),
                on: true,
                source: None,
            })
            .hashes
            .insert(version.into(), hash);
        self.commit(next)
    }

    /// Whether `key` was reviewed at `version` (with whatever hash).
    pub fn is_reviewed(&self, key: &SkillKey, version: &str) -> bool {
        self.skills
            .get(key)
            .is_some_and(|e| e.hashes.contains_key(version))
    }

    /// Whether `key` was reviewed at any version.
    pub fn has_review(&self, key: &SkillKey) -> bool {
        self.skills.get(key).is_some_and(|e| !e.hashes.is_empty())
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

    /// Removes every skill of extension `extension`, so a reinstall is reviewed afresh.
    pub fn forget_extension(&mut self, extension: &str) -> Result<(), SkillsError> {
        let mut next = self.skills.clone();
        next.retain(|key, _| !matches!(key, SkillKey::Ext { extension: e, .. } if e == extension));
        if next.len() == self.skills.len() {
            return Ok(());
        }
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
            let mut entry = json!({"hashes": hashes, "on": e.on});
            if let Some(source) = &e.source {
                entry["source"] = json!(source);
            }
            (k.to_string(), entry)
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

/// The record a restore leaves: the user's skills' entries from `user`, the extension skills'
/// from `ext`. `None` when there is neither.
pub(crate) fn merge_records(
    user: Option<&[u8]>,
    ext: Option<&[u8]>,
) -> Result<Option<Vec<u8>>, SkillsError> {
    if user.is_none() && ext.is_none() {
        return Ok(None);
    }
    let mut out = BTreeMap::new();
    for (bytes, users) in [(user, true), (ext, false)] {
        if let Some(bytes) = bytes {
            out.extend(
                parse_record(bytes)?
                    .into_iter()
                    .filter(|(k, _)| matches!(k, SkillKey::User(_)) == users),
            );
        }
    }
    Ok(Some(serialize(&out)))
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
            let h =
                unhex(&h).ok_or_else(|| corrupt(format!("{key}: a hash is not SHA-256 hex")))?;
            hashes.insert(version, h);
        }
        let source = e.source;
        out.insert(
            parsed,
            Entry {
                hashes,
                on: e.on,
                source,
            },
        );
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

pub(crate) fn unhex(s: &str) -> Option<[u8; 32]> {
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

/// `s` as untrusted plain text of several lines for the review screen: line breaks become
/// `\n`, a tab a space, every other card-unsafe character U+FFFD; then at most `max` bytes
/// (at a character boundary). Returns the text and how many bytes of it were left out.
fn clean_text(s: &str, max: usize) -> (String, usize) {
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    let cleaned: String = s
        .chars()
        .map(|c| match c {
            '\n' => '\n',
            '\t' => ' ',
            c if card_unsafe(c) => '\u{FFFD}',
            c => c,
        })
        .collect();
    if cleaned.len() <= max {
        return (cleaned, 0);
    }
    let mut end = max;
    while !cleaned.is_char_boundary(end) {
        end -= 1;
    }
    let more = cleaned.len() - end;
    (cleaned[..end].to_string(), more)
}

/// `bytes` as text: lossy UTF-8, no byte order mark, line breaks `\n`.
fn plain_text(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// The preview of the file `bytes`.
fn text_preview(bytes: &[u8]) -> UiTextPreview {
    let text = plain_text(bytes);
    let digest = crate::review::diff::text_digest(&text);
    let (text, more) = clean_text(&text, PREVIEW_TEXT_BYTES);
    UiTextPreview {
        text,
        more: more > 0,
        digest,
    }
}

/// What the review screen shows of `snapshot`, a skill for `/files/skills/<dir>` hashing to
/// `hash` (its id set by [`Skills::stage`]): the name and description Rust parsed (the name
/// falls back to `dir`, as upstream's does to the directory), the start of `SKILL.md`, every file with its size, and the scripts count (files under
/// `scripts/` not ending `.js`, as the built-in counts them).
fn review_view(dir: &str, snapshot: &Snapshot, hash: [u8; 32], replaces: bool) -> UiSkillReview {
    let bytes = snapshot
        .files
        .get("SKILL.md")
        .map_or(&[][..], Vec::as_slice);
    let md = String::from_utf8_lossy(bytes);
    let fm = frontmatter(md.strip_prefix('\u{feff}').unwrap_or(&md));
    let name = fm
        .name
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| dir.to_owned());
    UiSkillReview {
        id: String::new(),
        key: SkillKey::User(dir.to_owned()).to_string(),
        name: clean(name.trim(), MAX_NAME_CHARS),
        description: clean(
            fm.description.unwrap_or_default().trim(),
            MAX_DESCRIPTION_CHARS,
        ),
        skill_md: text_preview(bytes),
        files: snapshot
            .files
            .iter()
            .map(|(path, bytes)| UiSkillFile {
                path: clean(path, 600),
                bytes: bytes.len() as i64,
            })
            .collect(),
        scripts: snapshot
            .files
            .keys()
            .filter(|p| p.starts_with("scripts/") && !p.ends_with(".js"))
            .count() as i64,
        replaces,
        hash: hex(&hash),
        origin: None,
        preview: Vec::new(),
        diff_rows: 0,
        diff_digest: String::new(),
        diff_unreadable: 0,
    }
}

/// The Agent Skills name rule as pi-coding-agent 1.8.0 checks it (`validateName`,
/// `dist/core/skills.js` L60–75; the runtime's port is `format.ts` `validateName`), with its
/// messages. Empty when `name` is valid.
pub fn validate_name(name: &str) -> Vec<String> {
    let mut errors = Vec::new();
    let len = name.encode_utf16().count();
    if len > MAX_NAME_CHARS {
        errors.push(format!("name exceeds {MAX_NAME_CHARS} characters ({len})"));
    }
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        errors.push(
            "name contains invalid characters (must be lowercase a-z, 0-9, hyphens only)".into(),
        );
    }
    if name.starts_with('-') || name.ends_with('-') {
        errors.push("name must not start or end with a hyphen".into());
    }
    if name.contains("--") {
        errors.push("name must not contain consecutive hyphens".into());
    }
    errors
}

/// The `name` and `description` scalars of a `SKILL.md`'s frontmatter, as Rust reads them.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Frontmatter {
    pub name: Option<String>,
    pub description: Option<String>,
}

/// A minimal reader of `SKILL.md`'s frontmatter for what Settings shows: the block is found as
/// upstream finds it (pi-coding-agent 1.8.0 `dist/utils/frontmatter.js` `extractFrontmatter`:
/// a leading BOM stripped, line breaks normalised, `---` first, up to the next `\n---`), and
/// only the top-level `name:` and `description:` scalars are read: plain (continued on more
/// indented lines), single- or double-quoted on one line, or a `|`/`>` block. Anything else
/// gives `None` for that key; no other key is read.
pub fn frontmatter(text: &str) -> Frontmatter {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = Frontmatter::default();
    if !text.starts_with("---") {
        return out;
    }
    let Some(end) = text[3..].find("\n---").map(|i| i + 3) else {
        return out;
    };
    let yaml = text.get(4..end).unwrap_or("");
    let lines: Vec<&str> = yaml.split('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let slot = match key {
            "name" => &mut out.name,
            "description" => &mut out.description,
            _ => continue,
        };
        // The lines that belong to this key: the more indented (or empty) ones after it.
        let start = i;
        while i < lines.len() && (lines[i].trim().is_empty() || lines[i].starts_with([' ', '\t'])) {
            i += 1;
        }
        *slot = scalar(value.trim(), &lines[start..i]);
    }
    out
}

/// One YAML scalar: `first` (the text after `key:`) and its continuation `more` lines.
fn scalar(first: &str, more: &[&str]) -> Option<String> {
    if let Some(style) = first.chars().next().filter(|c| matches!(c, '|' | '>')) {
        let header = &first[1..];
        if !header.chars().all(|c| matches!(c, '-' | '+' | '1'..='9')) {
            return None;
        }
        let indent = more
            .iter()
            .filter(|l| !l.trim().is_empty())
            .map(|l| l.len() - l.trim_start().len())
            .min()?;
        let body: Vec<&str> = more.iter().map(|l| l.get(indent..).unwrap_or("")).collect();
        let text = if style == '|' {
            body.join("\n")
        } else {
            // Folded: lines join with a space; an empty line is a line break.
            let mut t = String::new();
            for (n, l) in body.iter().enumerate() {
                if l.is_empty() {
                    t.push('\n');
                } else {
                    if n > 0 && !t.is_empty() && !t.ends_with('\n') {
                        t.push(' ');
                    }
                    t.push_str(l);
                }
            }
            t
        };
        return Some(if header.contains('+') {
            text
        } else {
            text.trim_end_matches('\n').to_string()
        });
    }
    if let Some(rest) = first.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => return chars.as_str().trim().is_empty().then_some(out),
                '\\' => match chars.next()? {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'u' => {
                        let code: String = chars.by_ref().take(4).collect();
                        out.push(char::from_u32(u32::from_str_radix(&code, 16).ok()?)?);
                    }
                    c @ ('"' | '\\' | '/' | ' ') => out.push(c),
                    _ => return None,
                },
                c => out.push(c),
            }
        }
        return None;
    }
    if let Some(rest) = first.strip_prefix('\'') {
        let (body, after) = rest.rsplit_once('\'')?;
        if !after.trim().is_empty() {
            return None;
        }
        return Some(body.replace("''", "'"));
    }
    // Plain: up to a ` #` comment, folded with its continuation lines.
    let plain = |l: &str| -> String {
        let l = l.trim();
        match l.find(" #") {
            Some(at) => l[..at].trim_end().to_string(),
            None => l.to_string(),
        }
    };
    let mut parts: Vec<String> = Vec::new();
    if !first.is_empty() {
        parts.push(plain(first));
    }
    parts.extend(
        more.iter()
            .filter(|l| !l.trim().is_empty())
            .map(|l| plain(l)),
    );
    let text = parts.join(" ");
    if text.is_empty() || matches!(text.as_str(), "~" | "null" | "Null" | "NULL") {
        return None;
    }
    Some(text)
}

/// Reads a `.zip`/`.skill` archive (at most [`MAX_IMPORT_ARCHIVE_BYTES`]) as a skill's files,
/// in memory, under [`SKILL_RULES`]. Each entry's path must be safe by the `zip` crate's own
/// check ([`zip::read::ZipFile::enclosed_name`]: no NUL, never resolving outside), equal to the
/// raw name (that check drops a leading `/` and resolves `..`, so this refuses both), and then
/// pass PiDroid's path rules (segments of `[A-Za-z0-9._-]`, never `.` or `..`); a
/// symbolic link or encrypted entry is refused. Each file's declared size is checked against
/// the per-file cap before it is read, and the bytes read against the declared size and the
/// caps while they are read (at most one byte past either), so a size lie or a zip bomb stops
/// at the cap. The archive holds one top-level folder with the skill in it (as
/// skill-creator's `package_skill.py` packs it) or the skill's files at its root, with
/// `SKILL.md` either way. Returns the reason for the user otherwise.
pub fn read_archive(archive: &[u8]) -> Result<Snapshot, String> {
    use std::path::Component;
    if archive.len() as u64 > MAX_IMPORT_ARCHIVE_BYTES {
        return Err(format!(
            "the archive is {} bytes; at most {MAX_IMPORT_ARCHIVE_BYTES}",
            archive.len()
        ));
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(archive))
        .map_err(|e| format!("not a zip archive ({e})"))?;
    if zip.len() > MAX_ARCHIVE_ENTRIES {
        return Err(format!(
            "the archive has {} entries; at most {MAX_ARCHIVE_ENTRIES}",
            zip.len()
        ));
    }
    let rules = SKILL_RULES;
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut tops: Vec<String> = Vec::new();
    let mut reader = EntryReader::new(rules);
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| format!("entry {i}: {e}"))?;
        let raw = String::from_utf8_lossy(f.name_raw()).into_owned();
        let shown = clean(&raw, 200);
        let outside = || format!("{shown} is outside the archive's folder");
        // `enclosed_name` normalises what it accepts (zip 9.9.0 `src/path.rs` L235–274: a
        // leading `/` is dropped, `a/../b` resolves to `b`), so the name must also be exactly
        // what it gives: no root, `.` or `..` at all.
        let enclosed = f
            .enclosed_name()
            .filter(|p| p.components().all(|c| matches!(c, Component::Normal(_))))
            .ok_or_else(outside)?;
        let rel = enclosed
            .to_str()
            .ok_or_else(|| format!("{shown}: the name is not UTF-8"))?
            .replace(std::path::MAIN_SEPARATOR, "/");
        if rel != raw.strip_suffix('/').unwrap_or(&raw) {
            return Err(outside());
        }
        if f.is_symlink() {
            return Err(format!("{rel} is a symbolic link"));
        }
        if f.encrypted() {
            return Err(format!("{rel} is encrypted"));
        }
        // One level more than a skill's own: the archive's folder.
        check_path_within(&rel, rules.max_depth + 1)?;
        let top = rel.split('/').next().unwrap_or("").to_owned();
        if f.is_dir() {
            if !tops.contains(&top) {
                tops.push(top);
            }
            continue;
        }
        if files.contains_key(&rel) {
            return Err(format!("{rel} appears twice"));
        }
        let declared = f.size();
        let bytes = reader.read(&rel, declared, &mut f)?;
        if !tops.contains(&top) {
            tops.push(top);
        }
        files.insert(rel, bytes);
    }
    if files.contains_key("SKILL.md") {
        for rel in files.keys() {
            check_path_within(rel, rules.max_depth)?;
        }
        return Ok(Snapshot { files });
    }
    tops.sort();
    if tops.len() > 1 {
        return Err(format!(
            "the archive holds more than one folder ({})",
            tops.iter()
                .take(5)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let prefix = format!("{}/", tops.first().map_or("", String::as_str));
    let mut inner = BTreeMap::new();
    for (rel, bytes) in files {
        let Some(rel) = rel.strip_prefix(&prefix) else {
            return Err("the archive has no SKILL.md".into());
        };
        check_path_within(rel, rules.max_depth)?;
        inner.insert(rel.to_owned(), bytes);
    }
    if !inner.contains_key("SKILL.md") {
        return Err("the archive has no SKILL.md".into());
    }
    Ok(Snapshot { files: inner })
}

/// The per-file rules of a skill archive's entries ([`read_archive`]; a Pi package's skill
/// roots, [`crate::pi_package`]): at most `rules.max_files` files, each declaring at most
/// `rules.max_file_bytes` before it is read, read to at most one byte past its declared size
/// and holding exactly that, and at most `rules.max_total_bytes` together. The errors name the
/// file (`rel`) and the cap.
pub(crate) struct EntryReader {
    rules: Rules,
    files: usize,
    total: u64,
}

impl EntryReader {
    pub(crate) fn new(rules: Rules) -> Self {
        Self {
            rules,
            files: 0,
            total: 0,
        }
    }

    /// Reads the file `rel`, which declares `declared` bytes, from `r`.
    pub(crate) fn read(
        &mut self,
        rel: &str,
        declared: u64,
        r: &mut impl Read,
    ) -> Result<Vec<u8>, String> {
        let rules = &self.rules;
        if self.files == rules.max_files {
            return Err(format!("{rel}: more than {} files", rules.max_files));
        }
        if declared > rules.max_file_bytes {
            return Err(format!(
                "{rel}: {declared} bytes; a file may have at most {}",
                rules.max_file_bytes
            ));
        }
        let mut bytes = Vec::with_capacity(declared as usize);
        r.take(declared + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("{rel}: {e}"))?;
        let len = bytes.len() as u64;
        if len > declared {
            return Err(format!(
                "{rel} holds more than the {declared} bytes it declares"
            ));
        }
        if len < declared {
            return Err(format!(
                "{rel} holds fewer than the {declared} bytes it declares"
            ));
        }
        self.total += len;
        if self.total > rules.max_total_bytes {
            return Err(format!(
                "{rel}: the files reach {} bytes; at most {} in total",
                self.total, rules.max_total_bytes
            ));
        }
        self.files += 1;
        Ok(bytes)
    }
}

/// Where a skill comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Builtin,
    User,
    Extension,
}

impl Source {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "builtin" => Some(Self::Builtin),
            "user" => Some(Self::User),
            "extension" => Some(Self::Extension),
            _ => None,
        }
    }
    fn code(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::User => "user",
            Self::Extension => "extension",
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
    /// The directory's last segment (under [`USER_SKILLS`] or [`BUILTIN_SKILLS`]); an extension
    /// skill's directory in its package (`skills/trip-notes`).
    dir: String,
    /// An extension skill's extension and version (`/extensions/<extension>/<version>/<dir>`).
    ext: Option<(String, String)>,
    source: Source,
    diagnostics: Vec<String>,
    scripts: i64,
    taken_by: Option<TakenBy>,
}

/// What hashing a directory gave.
enum Hashed {
    /// The hash, and the directory's `SKILL.md` from the same read, if it is there and UTF-8.
    Hash([u8; 32], Option<Arc<str>>),
    /// Past a [`SKILL_RULES`] cap, or holding something other than regular files: which.
    TooLarge(String),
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
    /// Skills the built-in found but does not list, and why ([`Skills::watch_problems`]).
    problems: watch::Sender<Arc<Vec<String>>>,
    /// Reviews shown and not yet answered, oldest first ([`Skills::review`], [`Skills::import`]),
    /// of both kinds in one list (plan 2f Decision 3).
    staged: Mutex<Vec<(String, StagedReview)>>,
    /// Held across each [`Skills::approve_review`] and [`Skills::delete`], so two never write
    /// the same directory at once.
    writing: Mutex<()>,
    /// Skills the agent proposed and the user has not answered, oldest first
    /// ([`Skills::propose`]).
    proposals: Mutex<Vec<(UiSkillProposal, Staged)>>,
    /// Where they are kept across restarts ([`Skills::attach_proposals`]); none: in memory only.
    kept: OnceLock<proposal_store::ProposalStore>,
    /// Moves on every change of `proposals` ([`Skills::proposal_changes`]).
    proposal_changes: watch::Sender<u64>,
    /// Test-only ([`Skills::debug_hold_propose`]): `skill_propose` signals the first and
    /// waits for the second before it reads the draft.
    #[cfg(feature = "test-hooks")]
    hold: Mutex<Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>>,
    /// Test-only: run once, when [`Skills::review_fetched`] has read the installed skill.
    #[cfg(test)]
    after_current_read: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Test-only: the proposed skill whose comparison panics.
    #[cfg(test)]
    compare_panics: Mutex<Option<String>>,
    /// The installed extensions, whose active versions' skills are listed (plan 2d Task 7;
    /// [`Skills::attach_extensions`]). None: no extension skills.
    extensions: OnceLock<Arc<ExtensionStore>>,
    /// The skills of each installed version read so far, by `(name, version, pin)`: a version
    /// never changes once installed, and its pin is checked when it is first read.
    ext_skills: Mutex<HashMap<(String, String, String), Arc<Vec<ExtSkill>>>>,
}

/// One active extension version's skills.
struct ActiveExt {
    extension: String,
    version: String,
    skills: Arc<Vec<ExtSkill>>,
}

/// A review shown in Settings: what Turn on records.
struct Staged {
    /// The skill: `user/<dir>` (`/files/skills/<dir>`) or an extension's.
    key: SkillKey,
    /// The version it is recorded under: [`USER_VERSION`], or the extension's active version.
    version: String,
    /// An import's files, written on Turn on; `None` for a directory already there.
    snapshot: Option<Snapshot>,
    /// The hash of the files the review showed.
    hash: [u8; 32],
    /// Whether `/files/skills/<dir>` was there when the review was made.
    replaces: bool,
    /// Where `snapshot` came from, when from a git URL.
    source: Option<SkillSource>,
    /// The installed files the review or proposal card compared with: Turn on and Add are
    /// refused when they are no longer these.
    base: Option<[u8; 32]>,
    /// The diff an import's review shows (`review::diff`), when it shows one.
    diff: Option<String>,
    /// The `SKILL.md` a folder's review showed; an import's is in `snapshot`.
    md: Option<Vec<u8>>,
}

impl Staged {
    /// The `SKILL.md` the review or card shows.
    fn skill_md(&self) -> Option<&[u8]> {
        let files = self.snapshot.as_ref().map(|s| &s.files);
        let held = || files.and_then(|f| f.get("SKILL.md"));
        self.md.as_ref().or_else(held).map(Vec::as_slice)
    }
}

/// A staged review of either kind (plan 2f Decision 3).
enum StagedReview {
    Skill(Staged),
    Package(StagedPackage),
}

/// A package review's items, the only part of the package kept (C3, C5): what Import writes,
/// in order.
struct StagedPackage {
    /// Name, files and their digest, as the review showed them.
    skills: Vec<(String, Snapshot, [u8; 32])>,
    /// Name and text.
    prompts: Vec<(String, String)>,
}

fn no_longer_waiting() -> SkillsError {
    SkillsError::NotFound("This proposal is no longer waiting".into())
}

/// Refuses a proposal of `name` when [`MAX_PENDING_PROPOSALS`] of other names wait.
fn room_for(waiting: &[(UiSkillProposal, Staged)], name: &str) -> Result<(), String> {
    if waiting.iter().filter(|(p, _)| p.name != name).count() < MAX_PENDING_PROPOSALS {
        return Ok(());
    }
    Err(format!(
        "LimitExceeded: at most {MAX_PENDING_PROPOSALS} skill proposals may wait for an answer; ask the user to \
         answer one first"
    ))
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
            problems: watch::Sender::new(Arc::new(Vec::new())),
            staged: Mutex::new(Vec::new()),
            writing: Mutex::new(()),
            proposals: Mutex::new(Vec::new()),
            kept: OnceLock::new(),
            proposal_changes: watch::Sender::new(0),
            #[cfg(feature = "test-hooks")]
            hold: Mutex::new(None),
            #[cfg(test)]
            after_current_read: Mutex::new(None),
            #[cfg(test)]
            compare_panics: Mutex::new(None),
            extensions: OnceLock::new(),
            ext_skills: Mutex::new(HashMap::new()),
        }))
    }

    /// Keeps proposals in `policy` from now on, and takes back the stored ones, comparing each again in the background:
    /// one is listed once it has its diff. A proposal whose skill is already written and approved (the process ended
    /// right after Add) is removed; one only written is offered as an update. Once, on a Tokio runtime.
    pub(crate) fn attach_proposals(self: &Arc<Self>, policy: Arc<crate::policy::PolicyStore>) {
        let kept = proposal_store::ProposalStore::new(policy);
        let stored = match kept.load() {
            Ok(s) => s,
            Err(e) => {
                log::error!(target: LOG, "reading the skill proposals: {e}");
                Vec::new()
            }
        };
        let mut list = lock(&self.proposals);
        // Each proposal to compare, and whether with the installed files.
        let mut to_compare = Vec::new();
        for proposal_store::Stored {
            mut view,
            snapshot,
            hash,
            mut replaces,
        } in stored
        {
            let key = SkillKey::User(view.name.clone());
            let target = self.user_root().join(&view.name);
            let written = read_with(&target, &SKILL_RULES).is_ok_and(|s| s.digest() == hash);
            if written {
                if lock(&self.record).state(&key, USER_VERSION, Some(hash)) == SkillState::On {
                    if let Err(e) = kept.remove(&view.id) {
                        log::error!(target: LOG, "removing an added skill proposal: {e}");
                    }
                    continue;
                }
                replaces = true;
                view.replaces = true;
            }
            // Compared again, so the card shows what this build shows of a diff. A skill already written would compare
            // equal to itself: its card shows every file.
            view.diff_digest.clear();
            let md = snapshot
                .files
                .get("SKILL.md")
                .map_or(&[][..], Vec::as_slice);
            view.skill_md = text_preview(md);
            to_compare.push((view.id.clone(), !written));
            let staged = Staged {
                key,
                version: USER_VERSION.into(),
                snapshot: Some(snapshot),
                hash,
                replaces,
                source: None,
                base: None,
                diff: None,
                md: None,
            };
            list.push((view, staged));
        }
        drop(list);
        let _ = self.kept.set(kept);
        if !to_compare.is_empty() {
            let skills = self.clone();
            tokio::task::spawn_blocking(move || skills.compare_all(to_compare));
        }
    }

    /// Removes proposal `id` from the store. One that stays comes back at the next start.
    fn forget_proposal(&self, id: &str) {
        if let Some(Err(e)) = self.kept.get().map(|k| k.remove(id)) {
            log::error!(target: LOG, "removing a skill proposal: {e}");
        }
    }

    /// Lists the skills of `store`'s active versions from now on (plan 2d Task 7), and lets the
    /// store record an install's reviewed skills here ([`ExtensionStore::attach_skills`]). Once.
    pub fn attach_extensions(self: &Arc<Self>, store: Arc<ExtensionStore>) {
        store.attach_skills(Arc::downgrade(self));
        let _ = self.extensions.set(store);
    }

    /// The active extension versions with their skills, by extension name (owner answer 1:
    /// between two extensions, the one whose name sorts first wins a name). A version whose
    /// files no longer match its pin, or that cannot be read now, has none.
    fn active_extensions(&self) -> Vec<ActiveExt> {
        let Some(store) = self.extensions.get() else {
            return Vec::new();
        };
        let mut active = match store.active() {
            Ok(a) => a,
            Err(e) => {
                log::warn!(target: LOG, "extension skills: {e}");
                return Vec::new();
            }
        };
        active.sort_by(|a, b| a.name.cmp(&b.name));
        let mut out = Vec::new();
        for v in active {
            let id = (v.name.clone(), v.version.clone(), v.digest.clone());
            let cached = lock(&self.ext_skills).get(&id).cloned();
            let skills = match cached {
                Some(s) => s,
                None => {
                    let read = store
                        .verify(&v)
                        .map_err(|e| e.to_string())
                        .and_then(|snap| crate::ext::extension_skills(&snap, &v.manifest));
                    match read {
                        Ok(found) => {
                            let s = Arc::new(found.skills);
                            lock(&self.ext_skills).insert(id, s.clone());
                            s
                        }
                        Err(e) => {
                            log::warn!(target: LOG, "skills of {} {}: {e}", v.name, v.version);
                            Arc::new(Vec::new())
                        }
                    }
                }
            };
            out.push(ActiveExt {
                extension: v.name,
                version: v.version,
                skills,
            });
        }
        out
    }

    /// Whether `root` is a skill of `extension`'s active version `version`.
    fn is_active_root(&self, extension: &str, version: &str, root: &str) -> bool {
        self.active_extensions().iter().any(|a| {
            a.extension == extension
                && a.version == version
                && a.skills.iter().any(|s| s.root == root)
        })
    }

    /// The active version of `extension`, if `root` is one of its skills.
    fn active_version_of(&self, extension: &str, root: &str) -> Option<String> {
        self.active_extensions()
            .into_iter()
            .find(|a| a.extension == extension && a.skills.iter().any(|s| s.root == root))
            .map(|a| a.version)
    }

    /// `<vfs>/extensions/<extension>/<version>/<root>`.
    fn ext_path(&self, extension: &str, version: &str, root: &str) -> PathBuf {
        self.vfs_root
            .join("extensions")
            .join(extension)
            .join(version)
            .join(root)
    }

    /// The state of an extension skill at `version` with files hashing to `hash`: the
    /// record's, except that a skill reviewed at another version but not this one is
    /// [`SkillState::Changed`] (an update whose new files the card did not show in full).
    fn ext_state(&self, key: &SkillKey, version: &str, hash: Option<[u8; 32]>) -> SkillState {
        let record = lock(&self.record);
        match record.state(key, version, hash) {
            SkillState::NeedsReview if record.has_review(key) => SkillState::Changed,
            s => s,
        }
    }

    /// The `skills_extension_dirs` answer: one entry per skill of each active version, by
    /// extension name, then path.
    fn extension_dirs(&self) -> Value {
        let dirs: Vec<Value> = self
            .active_extensions()
            .iter()
            .flat_map(|a| {
                a.skills.iter().map(|s| {
                    json!({
                        "extension": a.extension,
                        "version": a.version,
                        "dir": format!("/extensions/{}/{}/{}", a.extension, a.version, s.root),
                    })
                })
            })
            .collect();
        json!({ "dirs": dirs })
    }

    /// Records an installed extension version's skills (plan 2d Task 7, from
    /// [`ExtensionStore::install`]): each skill its card showed in full is recorded as reviewed
    /// at `version` with its hash in `hashes` (by root) when it is new to the card's diff base or
    /// the version the card compared with (`previous`) was reviewed (plan 2d F17); every other one stays
    /// [`SkillState::NeedsReview`]. A new key is turned on, an existing one keeps its on or off.
    pub fn record_extension_install(
        &self,
        extension: &str,
        version: &str,
        previous: Option<&str>,
        card: &[CardSkill],
        hashes: &BTreeMap<String, [u8; 32]>,
    ) -> Result<(), SkillsError> {
        {
            let mut record = lock(&self.record);
            for c in card.iter().filter(|c| c.shown_in_full) {
                let Some(hash) = hashes.get(&c.root) else {
                    continue;
                };
                let key = SkillKey::Ext {
                    extension: extension.to_owned(),
                    skill: c.root.clone(),
                };
                let reviewed_before = previous.is_some_and(|p| record.is_reviewed(&key, p));
                if c.new || reviewed_before {
                    record.record_version(&key, version, *hash)?;
                }
            }
        }
        self.changed();
        Ok(())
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

    /// Skills the built-in found but does not list (nested too deep, a folder name Rust cannot
    /// name, no description, past the discovery cap), each as `<path>: <why>`, cleaned and cut:
    /// untrusted plain text, as of the last `ui_skills` push.
    pub fn watch_problems(&self) -> watch::Receiver<Arc<Vec<String>>> {
        self.problems.subscribe()
    }

    /// The state of user skill `key` now (its files hashed, or the cached hash).
    pub fn state(&self, key: &SkillKey) -> SkillState {
        let name = match key {
            SkillKey::User(name) => name,
            SkillKey::Ext { extension, skill } => {
                let Some(version) = self.active_version_of(extension, skill) else {
                    return SkillState::NeedsReview;
                };
                let hash = match self.hash(&self.ext_path(extension, &version, skill)) {
                    Hashed::Hash(h, _) => Some(h),
                    Hashed::TooLarge(_) => None,
                    Hashed::Absent => return SkillState::NeedsReview,
                };
                return self.ext_state(key, &version, hash);
            }
        };
        let hash = match self.hash_user(name) {
            Hashed::Hash(h, _) => Some(h),
            Hashed::TooLarge(_) => None,
            Hashed::Absent => return SkillState::NeedsReview,
        };
        lock(&self.record).state(key, USER_VERSION, hash)
    }

    /// Stages user skill `key`'s directory as it is now for review (trusted UI: Settings →
    /// Skills). [`SkillsError::NotFound`] for another kind of key or a directory that is not
    /// there; [`SkillsError::NotASkill`] past a [`SKILL_RULES`] cap or without `SKILL.md`.
    pub fn review(&self, key: &SkillKey) -> Result<UiSkillReview, SkillsError> {
        let (path, version, shown) = match key {
            SkillKey::User(dir) => (
                self.user_root().join(dir),
                USER_VERSION.to_owned(),
                format!("{USER_SKILLS}/{dir}"),
            ),
            // An extension skill of the active version, read from its installed files.
            SkillKey::Ext { extension, skill } => {
                let version = self.active_version_of(extension, skill).ok_or_else(|| {
                    SkillsError::NotFound(format!(
                        "{key}: no active version of {extension} has this skill"
                    ))
                })?;
                (
                    self.ext_path(extension, &version, skill),
                    version.clone(),
                    format!("/extensions/{extension}/{version}/{skill}"),
                )
            }
        };
        match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_dir() => {}
            _ => return Err(SkillsError::NotFound(format!("no skill at {shown}"))),
        }
        let snapshot = read_with(&path, &SKILL_RULES).map_err(|e| match e {
            ReadError::Rules(m) => SkillsError::NotASkill(self.vfs_text(&m)),
            ReadError::Io(m) => SkillsError::Io(self.vfs_text(&m)),
        })?;
        if !snapshot.files.contains_key("SKILL.md") {
            return Err(SkillsError::NotASkill("the folder has no SKILL.md".into()));
        }
        let hash = snapshot.digest();
        let dir = shown.rsplit('/').next().unwrap_or("").to_owned();
        let mut review = review_view(&dir, &snapshot, hash, true);
        review.key = key.to_string();
        let md = snapshot.files.get("SKILL.md").cloned();
        let id = self.stage(StagedReview::Skill(Staged {
            key: key.clone(),
            version,
            snapshot: None,
            hash,
            replaces: true,
            source: None,
            base: None,
            diff: None,
            md,
        }))?;
        review.id = id;
        Ok(review)
    }

    /// Reads `archive` (a picked file's bytes) as a single skill or a Pi package
    /// ([`read_import`], plan 2f) and stages its review, in memory: nothing is written until
    /// [`Skills::approve_review`] (a skill) or [`Skills::approve_package`] (a package).
    /// Neither: [`SkillsError::NotImportable`]; a package refused whole, or a single skill's
    /// archive refused by [`read_archive`]: [`SkillsError::PackageRefused`] with the whole text.
    pub fn import(&self, archive: &[u8]) -> Result<ImportReview, SkillsError> {
        match read_import(archive) {
            Ok(Import::Skill(snapshot)) => self.import_skill(snapshot).map(ImportReview::Skill),
            Ok(Import::Package(package)) => self.import_package(package).map(ImportReview::Package),
            Err(ImportRefusal::NotImportable(r)) => Err(SkillsError::NotImportable(r)),
            Err(ImportRefusal::Refused(t)) => Err(SkillsError::PackageRefused(t)),
        }
    }

    /// Stages a single skill's files ([`read_archive`]'s) for review (2d, unchanged). Its
    /// `SKILL.md` must be UTF-8 with a `name` that passes the Agent Skills name rule
    /// (pi-coding-agent 1.8.0 `validateName`, `dist/core/skills.js` L60–75; required here, since
    /// it names the directory, `/files/skills/<name>`) and is no built-in skill's, and a
    /// description. Every refusal is [`SkillsError::NotASkill`].
    fn import_skill(&self, snapshot: Snapshot) -> Result<UiSkillReview, SkillsError> {
        let name = self.checked_name(&snapshot)?;
        let hash = snapshot.digest();
        let replaces = std::fs::symlink_metadata(self.user_root().join(&name)).is_ok();
        let mut review = review_view(&name, &snapshot, hash, replaces);
        review.id = self.stage(StagedReview::Skill(Staged {
            key: SkillKey::User(name),
            version: USER_VERSION.into(),
            snapshot: Some(snapshot),
            hash,
            replaces,
            source: None,
            base: None,
            diff: None,
            md: None,
        }))?;
        Ok(review)
    }

    /// The `name` of a single skill's files that come from outside `/files`: a `SKILL.md` in
    /// UTF-8 with a `name` that passes the name rule and is no built-in skill's, and a
    /// description. Every refusal is [`SkillsError::NotASkill`].
    fn checked_name(&self, snapshot: &Snapshot) -> Result<String, SkillsError> {
        let not = |m: &str| SkillsError::NotASkill(m.into());
        let md = snapshot
            .files
            .get("SKILL.md")
            .ok_or_else(|| not("the folder has no SKILL.md"))?;
        let md = std::str::from_utf8(md).map_err(|_| not("SKILL.md is not UTF-8 text"))?;
        let fm = frontmatter(md);
        let name = fm
            .name
            .filter(|n| !n.trim().is_empty())
            .ok_or_else(|| not("SKILL.md has no name"))?;
        let errors = validate_name(&name);
        if !errors.is_empty() {
            return Err(SkillsError::NotASkill(errors.join("; ")));
        }
        if fm.description.is_none_or(|d| d.trim().is_empty()) {
            return Err(not("SKILL.md has no description"));
        }
        if self.builtin_exists(&name) {
            return Err(SkillsError::NotASkill(format!(
                "{name} is the name of a built-in skill"
            )));
        }
        Ok(name)
    }

    /// Stages the files fetched into `dir` from `source` for review. `updating` is the skill
    /// whose source is checked: the fetched skill keeps its name. When those files are
    /// already the reviewed ones installed, `source` is recorded and there is nothing to
    /// review (`None`). Nothing under `/files/skills` changes before Turn on.
    pub fn review_fetched(
        &self,
        dir: &Path,
        source: SkillSource,
        updating: Option<&SkillKey>,
    ) -> Result<Option<UiSkillReview>, SkillsError> {
        let snapshot = read_with(dir, &SKILL_RULES).map_err(|e| match e {
            ReadError::Rules(m) => SkillsError::NotASkill(self.vfs_text(&m)),
            ReadError::Io(m) => SkillsError::Io(self.vfs_text(&m)),
        })?;
        let name = self.checked_name(&snapshot)?;
        let key = SkillKey::User(name.clone());
        if let Some(old) = updating.filter(|old| **old != key) {
            return Err(SkillsError::NotASkill(format!(
                "{old} is named {name} there now; add it as a new skill"
            )));
        }
        let hash = snapshot.digest();
        let target = self.user_root().join(&name);
        let replaces = std::fs::symlink_metadata(&target).is_ok();
        let current = replaces
            .then(|| read_with(&target, &SKILL_RULES).ok())
            .flatten();
        let base = current.as_ref().map(Snapshot::digest);
        #[cfg(test)]
        if let Some(hook) = lock(&self.after_current_read).take() {
            hook();
        }
        if updating.is_some() && base == Some(hash) {
            let _one = lock(&self.writing);
            let mut record = lock(&self.record);
            if record.state(&key, USER_VERSION, Some(hash)) != SkillState::Changed
                && record.is_reviewed(&key, USER_VERSION)
            {
                let on = record.state(&key, USER_VERSION, Some(hash)) == SkillState::On;
                record.approve_from(&key, USER_VERSION, hash, Some(Some(source)))?;
                if !on {
                    record.set_on(&key, false)?;
                }
                drop(record);
                self.changed();
                return Ok(None);
            }
        }
        let mut review = review_view(&name, &snapshot, hash, replaces);
        review.origin = Some(source.view());
        let mut shown = None;
        if replaces {
            let card = self.import_card_diff(&name, current.as_ref().map(|s| &s.files), &snapshot);
            review.preview = diff::preview(&card);
            review.diff_rows = diff::count(card.rows);
            review.diff_unreadable = diff::count(card.unreadable.len() as u64);
            review.diff_digest.clone_from(&card.digest);
            shown = Some(card.digest);
        }
        review.id = self.stage(StagedReview::Skill(Staged {
            key,
            version: USER_VERSION.into(),
            snapshot: Some(snapshot),
            hash,
            replaces,
            source: Some(source),
            base,
            diff: shown,
            md: None,
        }))?;
        Ok(Some(review))
    }

    /// Where user skill `key` came from, when from a git URL.
    pub fn source(&self, key: &SkillKey) -> Option<SkillSource> {
        lock(&self.record).source(key).cloned()
    }

    /// Selects and stages a package's review (plan 2f; controller calls C0, C3, C5). In path
    /// order, skills first:
    /// - **C0**: a skill named as a built-in, or as anything at `/files/skills/<name>` (of any
    ///   type), or with a record entry `user/<name>` (an earlier import whose folder is gone),
    ///   and a prompt whose `/files/prompts/<name>.md` exists, are skipped with the Copy's
    ///   name-clash text;
    /// - **C3**: past [`MAX_PACKAGE_SKILLS`] or [`MAX_PACKAGE_PROMPTS`] of its kind, `Not shown`;
    ///   once an item's text (`SKILL.md`, a prompt) would pass
    ///   [`MAX_PACKAGE_REVIEW_TEXT_BYTES`], it and every later item are `Not shown` (spec:
    ///   "taken in path order until a limit is hit"); a prompt that would take the user's
    ///   templates ([`user_template_count`]) past [`MAX_TEMPLATES`] is skipped with
    ///   `You have 200 prompts; …`.
    ///
    /// Nothing selected: refused (`This package has no skills or prompts PiDroid can import.`).
    /// **C5**: the selected items' extracted bytes past [`MAX_PACKAGE_EXTRACTED_BYTES`]:
    /// refused. Only the selected items are staged; the rest of `package` is dropped here.
    /// Every package string on the review is cleaned ([`clean`], [`clean_text`]) and names,
    /// items and reasons cut to [`MAX_PACKAGE_TEXT_CHARS`]: [`PackageRead`] keeps paths,
    /// manifest entries and reasons raw.
    fn import_package(&self, package: PackageRead) -> Result<UiPackageReview, SkillsError> {
        let item_text = |s: &str| clean(s, MAX_PACKAGE_TEXT_CHARS);
        let mut skipped: Vec<UiSkippedItem> = package
            .skipped
            .iter()
            .map(|s| UiSkippedItem {
                item: item_text(&s.item),
                reason: item_text(&s.reason),
            })
            .collect();
        let mut skip = |item: &str, reason: &str| {
            skipped.push(UiSkippedItem {
                item: item_text(item),
                reason: item_text(reason),
            })
        };
        let mut text_bytes = 0usize;
        let mut text_full = false;
        let mut fits = |bytes: usize| {
            if !text_full && text_bytes + bytes <= MAX_PACKAGE_REVIEW_TEXT_BYTES {
                text_bytes += bytes;
                true
            } else {
                text_full = true;
                false
            }
        };

        let mut skills: Vec<(String, Snapshot, [u8; 32])> = Vec::new();
        let mut shown_skills: Vec<UiPackageSkill> = Vec::new();
        for s in package.skills {
            if let Some(reason) = self.skill_name_taken(&s.name) {
                skip(&s.root, &reason);
                continue;
            }
            let md = s
                .snapshot
                .files
                .get("SKILL.md")
                .map_or(&[][..], Vec::as_slice);
            if skills.len() >= MAX_PACKAGE_SKILLS || !fits(md.len()) {
                skip(&s.root, NOT_SHOWN);
                continue;
            }
            // Task 6 checked it is UTF-8 (`Not UTF-8: SKILL.md` otherwise).
            shown_skills.push(UiPackageSkill {
                name: item_text(&s.name),
                description: clean(s.description.trim(), MAX_DESCRIPTION_CHARS),
                skill_md: text_preview(md),
                files: s
                    .snapshot
                    .files
                    .iter()
                    .map(|(path, bytes)| UiSkillFile {
                        path: clean(path, 600),
                        bytes: bytes.len() as i64,
                    })
                    .collect(),
            });
            let hash = s.snapshot.digest();
            skills.push((s.name, s.snapshot, hash));
        }

        let files_root = self.vfs_root.join("files");
        // A `prompts` that cannot be read takes no new prompt either: count none here, and each
        // prompt's write fails on its own at Import (C4), so the skills still import.
        let have = user_template_count(&files_root).unwrap_or_else(|e| {
            log::info!(target: LOG, "counting {}: {e}", crate::templates::PROMPTS_DIR);
            0
        });
        let mut prompts: Vec<(String, String)> = Vec::new();
        let mut shown_prompts: Vec<UiPackagePrompt> = Vec::new();
        for p in package.prompts {
            if self.prompt_exists(&p.name) {
                skip(&p.path, &prompt_taken(&p.name));
                continue;
            }
            if prompts.len() >= MAX_PACKAGE_PROMPTS {
                skip(&p.path, NOT_SHOWN);
                continue;
            }
            if have + prompts.len() >= MAX_TEMPLATES {
                skip(&p.path, TEMPLATES_FULL);
                continue;
            }
            if !fits(p.text.len()) {
                skip(&p.path, NOT_SHOWN);
                continue;
            }
            shown_prompts.push(UiPackagePrompt {
                name: item_text(&p.name),
                text: text_preview(p.text.as_bytes()),
            });
            prompts.push((p.name, p.text));
        }
        drop(skip);

        if skills.is_empty() && prompts.is_empty() {
            return Err(SkillsError::PackageRefused(NOTHING_TO_IMPORT.into()));
        }
        let extracted: usize = skills
            .iter()
            .flat_map(|(_, snapshot, _)| snapshot.files.values().map(Vec::len))
            .chain(prompts.iter().map(|(_, text)| text.len()))
            .sum();
        if extracted > MAX_PACKAGE_EXTRACTED_BYTES {
            return Err(SkillsError::PackageRefused(OVER_EXTRACTED.into()));
        }
        let id = self.stage(StagedReview::Package(StagedPackage { skills, prompts }))?;
        Ok(UiPackageReview {
            id,
            name: package.name,
            version: package.version,
            ignored_parts: package.ignored_parts,
            skills: shown_skills,
            prompts: shown_prompts,
            skipped,
        })
    }

    /// Why user skill `name` cannot be imported from a package (C0): a built-in's name, or one
    /// the user has, as a folder (any entry at `/files/skills/<name>`) or in the record.
    fn skill_name_taken(&self, name: &str) -> Option<String> {
        if self.builtin_exists(name) {
            return Some(BUILTIN_TAKEN.into());
        }
        let on_disk = std::fs::symlink_metadata(self.user_root().join(name)).is_ok();
        if on_disk || lock(&self.record).has_review(&SkillKey::User(name.to_owned())) {
            return Some(skill_taken(name));
        }
        None
    }

    /// Whether `/files/prompts/<name>.md` is there, of any type (C0).
    fn prompt_exists(&self, name: &str) -> bool {
        std::fs::symlink_metadata(
            self.vfs_root
                .join("files/prompts")
                .join(format!("{name}.md")),
        )
        .is_ok()
    }

    /// Keeps a review under a fresh id, returned (dropping the oldest of either kind past
    /// [`MAX_STAGED_REVIEWS`]).
    fn stage(&self, review: StagedReview) -> Result<String, SkillsError> {
        let mut id = [0u8; 12];
        getrandom::fill(&mut id).map_err(|e| SkillsError::Io(format!("random: {e}")))?;
        let id = hex(&id);
        let mut staged = lock(&self.staged);
        if staged.len() >= MAX_STAGED_REVIEWS {
            self.drop_review_spool(&staged.remove(0).1);
        }
        staged.push((id.clone(), review));
        Ok(id)
    }

    /// Takes staged review `id` if `want` accepts its kind; otherwise it stays staged and the
    /// answer is `This review is no longer open; review again`.
    fn take_staged<T>(
        &self,
        id: &str,
        want: impl Fn(StagedReview) -> Result<T, StagedReview>,
    ) -> Result<T, SkillsError> {
        let mut list = lock(&self.staged);
        let closed = || SkillsError::NotFound(REVIEW_CLOSED.into());
        let at = list.iter().position(|(i, _)| i == id).ok_or_else(closed)?;
        let (id, review) = list.remove(at);
        let spools = diff::spools_of(&review);
        match want(review) {
            Ok(t) => {
                for digest in spools {
                    self.remove_spool(&digest);
                }
                Ok(t)
            }
            Err(review) => {
                list.insert(at, (id, review));
                Err(closed())
            }
        }
    }

    /// Turn on for review `id` (used once): an import's staged files are written to
    /// `/files/skills/<name>` ([`Snapshot::replace_at`]); then the directory is read again, and
    /// unless its hash is the reviewed one ([`SkillsError::ChangedWhileReviewing`], also when an
    /// import's target appeared or went away since the review), that hash is recorded and the
    /// skill turned on.
    pub fn approve_review(&self, id: &str) -> Result<(), SkillsError> {
        let staged = self.take_staged(id, |r| match r {
            StagedReview::Skill(s) => Ok(s),
            other => Err(other),
        })?;
        self.write_and_record(staged)
    }

    /// Import for package review `id` (used once; plan 2f, controller call C4): writes its items
    /// one by one, skills then prompts, each in path order, and returns each one's result. Each
    /// item's name is checked again just before its write (C0, [`Skills::skill_name_taken`],
    /// [`Skills::prompt_exists`]) and its write is create-only, so a name that appeared since
    /// the review, even between the check and the write, fails that item with the name-clash
    /// text and the user's files stay as they are. A skill is written with
    /// [`Snapshot::create_at`], read back, and recorded reviewed and on with the staged digest
    /// (only when the files read back are the staged ones); a prompt with
    /// [`write_new_template`]. A failure is that item's `error`; the items already written
    /// stay (no rollback).
    pub fn approve_package(&self, id: &str) -> Result<Vec<UiImportResult>, SkillsError> {
        let package = self.take_staged(id, |r| match r {
            StagedReview::Package(p) => Ok(p),
            other => Err(other),
        })?;
        let _one = lock(&self.writing);
        let result = |kind: &str, name: String, r: Result<(), String>| UiImportResult {
            kind: kind.into(),
            name: clean(&name, MAX_PACKAGE_TEXT_CHARS),
            error: r.err().map(|e| clean(&e, MAX_PACKAGE_TEXT_CHARS)),
        };
        let mut out = Vec::new();
        for (name, snapshot, hash) in package.skills {
            let r = self.write_package_skill(&name, &snapshot, hash);
            if let Err(e) = &r {
                log::info!(target: LOG, "package import: skill {name} not written: {e}");
            }
            out.push(result("skill", name, r));
        }
        let files_root = self.vfs_root.join("files");
        for (name, text) in package.prompts {
            let r = if self.prompt_exists(&name) {
                Err(prompt_taken(&name))
            } else {
                write_new_template(&files_root, &name, &text).map_err(|e| match e.kind() {
                    std::io::ErrorKind::AlreadyExists => prompt_taken(&name),
                    _ => e.to_string(),
                })
            };
            if let Err(e) = &r {
                log::info!(target: LOG, "package import: prompt {name} not written: {e}");
            }
            out.push(result("prompt", name, r));
        }
        Ok(out)
    }

    /// One skill of [`Skills::approve_package`] (`writing` held): the reason, the user's text,
    /// when it is not imported.
    fn write_package_skill(
        &self,
        name: &str,
        snapshot: &Snapshot,
        hash: [u8; 32],
    ) -> Result<(), String> {
        if let Some(reason) = self.skill_name_taken(name) {
            return Err(reason);
        }
        let path = self.user_root().join(name);
        std::fs::create_dir_all(self.user_root()).map_err(|e| e.to_string())?;
        snapshot
            .create_at(&path, &SKILL_RULES)
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::AlreadyExists => skill_taken(name),
                _ => e.to_string(),
            })?;
        lock(&self.cache).remove(&path);
        match read_with(&path, &SKILL_RULES) {
            Ok(s) if s.digest() == hash => {}
            _ => return Err(SkillsError::ChangedWhileReviewing.to_string()),
        }
        self.approve(&SkillKey::User(name.to_owned()), USER_VERSION, hash)
            .map_err(|e| e.to_string())
    }

    /// Writes `staged`'s snapshot, if it has one, to `/files/skills/<dir>`
    /// ([`Snapshot::replace_at`]: one swap, replacing any folder there), reads the directory
    /// back, and records its hash, on, only when it is the staged one
    /// ([`SkillsError::ChangedWhileReviewing`] otherwise, also when the target appeared or went
    /// away since it was staged). Turn on and Add share it.
    fn write_and_record(&self, staged: Staged) -> Result<(), SkillsError> {
        let _one = lock(&self.writing);
        self.write_and_record_locked(staged)
    }

    /// [`Skills::write_and_record`], with `writing` held.
    fn write_and_record_locked(&self, staged: Staged) -> Result<(), SkillsError> {
        let path = match &staged.key {
            SkillKey::User(dir) => self.user_root().join(dir),
            SkillKey::Ext { extension, skill } => {
                // Reviewed at the version active then: still the active one.
                if self.active_version_of(extension, skill).as_deref() != Some(&staged.version) {
                    return Err(SkillsError::ChangedWhileReviewing);
                }
                self.ext_path(extension, &staged.version, skill)
            }
        };
        if let Some(snapshot) = &staged.snapshot {
            if std::fs::symlink_metadata(&path).is_ok() != staged.replaces {
                return Err(SkillsError::ChangedWhileReviewing);
            }
            let unchanged =
                |base| matches!(read_with(&path, &SKILL_RULES), Ok(s) if s.digest() == base);
            if !staged.base.is_none_or(unchanged) {
                return Err(SkillsError::ChangedWhileReviewing);
            }
            let io = |e: std::io::Error| SkillsError::Io(format!("writing the skill: {e}"));
            std::fs::create_dir_all(self.user_root()).map_err(io)?;
            snapshot.replace_at(&path, &SKILL_RULES).map_err(io)?;
            lock(&self.cache).remove(&path);
        }
        match read_with(&path, &SKILL_RULES) {
            Ok(s) if s.digest() == staged.hash => {}
            _ => return Err(SkillsError::ChangedWhileReviewing),
        }
        let written = staged.snapshot.is_some().then_some(staged.source);
        lock(&self.record).approve_from(&staged.key, &staged.version, staged.hash, written)?;
        self.changed();
        Ok(())
    }

    /// Deletes user skill `key`: its directory under `/files/skills` and its record entry (a
    /// directory already gone is not an error). An extension's skill is never deleted here: it
    /// goes away with its extension ([`SkillsError::NotFound`]).
    pub fn delete(&self, key: &SkillKey) -> Result<(), SkillsError> {
        let SkillKey::User(dir) = key else {
            return Err(SkillsError::NotFound(
                "An extension's skill goes away with its extension; turn it off instead".into(),
            ));
        };
        let _one = lock(&self.writing);
        let path = self.user_root().join(dir);
        let io = |e: std::io::Error| SkillsError::Io(format!("deleting the skill: {e}"));
        match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_dir() => std::fs::remove_dir_all(&path).map_err(io)?,
            Ok(_) => std::fs::remove_file(&path).map_err(io)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(e)),
        }
        lock(&self.cache).remove(&path);
        lock(&self.listing).retain(|l| l.source != Source::User || l.dir != *dir);
        self.forget(key)
    }

    /// Snapshots the agent's draft `/workspace/skill-drafts/<name>` (read with the VFS's own
    /// [`Vfs::resolve`], which authorizes `fs:/workspace:read` for tool call `call`, its lease
    /// counting) and stages it with its Inbox card, replacing a proposal of the same name still
    /// waiting. The snapshot is the one hashed and later written: editing the draft afterwards
    /// changes nothing. Refused, with the reason for the agent, when `name` fails the Agent
    /// Skills name rule ([`validate_name`]) or is a built-in skill's; when the draft is not a
    /// directory, breaks a [`SKILL_RULES`] cap or has no `SKILL.md`; when its `SKILL.md` is not
    /// UTF-8, names another skill or has no description (pi-coding-agent 1.8.0
    /// `validateDescription`, `dist/core/skills.js` L80–89: required, at most 1024 characters);
    /// or when [`MAX_PENDING_PROPOSALS`] other names wait.
    pub fn propose(
        &self,
        vfs: &Vfs,
        name: &str,
        call: Option<&str>,
    ) -> Result<UiSkillProposal, String> {
        let errors = validate_name(name);
        if !errors.is_empty() {
            return Err(format!("invalid: {}", errors.join("; ")));
        }
        if self.builtin_exists(name) {
            return Err(format!("invalid: {name} is the name of a built-in skill"));
        }
        let path = format!("{SKILL_DRAFTS}/{name}");
        let resolved = vfs
            .resolve(&path, FsOp::Read, call)
            .map_err(|e| e.message)?;
        let disk = resolved.disk().map_err(|e| e.message)?;
        match std::fs::symlink_metadata(disk) {
            Ok(m) if m.is_dir() => {}
            _ => return Err(format!("{path}: no such directory")),
        }
        let snapshot = read_with(disk, &SKILL_RULES).map_err(|e| {
            let m = self.vfs_text(&e.to_string());
            if m.starts_with('/') {
                m
            } else {
                format!("{path}: {m}")
            }
        })?;
        let md = snapshot
            .files
            .get("SKILL.md")
            .ok_or_else(|| format!("{path}: the draft has no SKILL.md"))?;
        let md = std::str::from_utf8(md).map_err(|_| format!("{path}/SKILL.md: not UTF-8 text"))?;
        let fm = frontmatter(md);
        match fm.name.as_deref().map(str::trim) {
            Some(n) if n == name => {}
            Some(n) if !n.is_empty() => {
                return Err(format!(
                    "{path}/SKILL.md names the skill \"{}\"; it must be {name}, the draft folder's name",
                    clean(n, MAX_NAME_CHARS)
                ))
            }
            _ => return Err(format!("{path}/SKILL.md: name is required (name: {name})")),
        }
        let description = fm.description.unwrap_or_default();
        let description = description.trim();
        if description.is_empty() {
            return Err(format!("{path}/SKILL.md: description is required"));
        }
        let len = description.encode_utf16().count();
        if len > MAX_DESCRIPTION_CHARS {
            return Err(format!(
                "{path}/SKILL.md: description exceeds {MAX_DESCRIPTION_CHARS} characters ({len})"
            ));
        }
        // Refused before anything is compared.
        room_for(&lock(&self.proposals), name)?;
        let installed = self.installed(name);
        let card = self.proposal_card_diff(name, &installed, true, &snapshot);
        let digest = card.digest.clone();
        let staged = self.stage_proposal(name, snapshot, &installed, card);
        if staged.is_err() {
            self.remove_unused_spool(&digest);
        }
        staged
    }

    /// Stores and lists the proposal of `snapshot`, whose diff against `installed` is `card`.
    fn stage_proposal(
        &self,
        name: &str,
        snapshot: Snapshot,
        installed: &diff::Installed,
        card: CardDiff,
    ) -> Result<UiSkillProposal, String> {
        let hash = snapshot.digest();
        let replaces = installed.there;
        let review = review_view(name, &snapshot, hash, replaces);
        let mut id = [0u8; 12];
        getrandom::fill(&mut id).map_err(|e| format!("random: {e}"))?;
        let view = UiSkillProposal {
            created_ms: Some(crate::policy::now_ms()),
            id: hex(&id),
            name: name.to_owned(),
            description: review.description,
            skill_md: review.skill_md,
            files: review.files,
            preview: diff::preview(&card),
            diff_rows: diff::count(card.rows),
            diff_digest: card.digest,
            diff_unreadable: diff::count(card.unreadable.len() as u64),
            scripts: review.scripts,
            replaces,
        };
        let staged = Staged {
            key: SkillKey::User(name.to_owned()),
            version: USER_VERSION.into(),
            snapshot: Some(snapshot),
            hash,
            replaces,
            source: None,
            base: installed.digest(),
            diff: None,
            md: None,
        };
        {
            let mut list = lock(&self.proposals);
            // Again: others may have been staged while this one was compared.
            room_for(&list, name)?;
            // Stored before it shows, in place of an earlier proposal of the name.
            if let Some(kept) = self.kept.get() {
                let stored = proposal_store::Stored {
                    view: view.clone(),
                    snapshot: staged.snapshot.clone().unwrap_or_default(),
                    hash: staged.hash,
                    replaces: staged.replaces,
                };
                kept.save(&stored).map_err(|e| {
                    log::error!(target: LOG, "saving a skill proposal: {e}");
                    "PiDroid could not save the proposal. Try again.".to_string()
                })?;
            }
            for (replaced, _) in list.iter().filter(|(p, _)| p.name == name) {
                if replaced.diff_digest != view.diff_digest {
                    self.remove_spool(&replaced.diff_digest);
                }
                if replaced.skill_md.digest != view.skill_md.digest {
                    self.remove_spool(&replaced.skill_md.digest);
                }
            }
            list.retain(|(p, _)| p.name != name);
            list.push((view.clone(), staged));
        }
        self.proposal_changes.send_modify(|n| *n += 1);
        Ok(view)
    }

    /// The skill proposals waiting for an answer, oldest first. A stored one still being compared is not listed yet.
    pub fn proposals(&self) -> Vec<UiSkillProposal> {
        lock(&self.proposals)
            .iter()
            .filter(|(p, _)| !p.diff_digest.is_empty())
            .map(|(p, _)| p.clone())
            .collect()
    }

    /// Moves on every proposal staged or answered.
    pub fn proposal_changes(&self) -> watch::Receiver<u64> {
        self.proposal_changes.subscribe()
    }

    /// The user's answer to proposal `id` in the Inbox (trusted UI only; used once): `add`
    /// writes its snapshot, reads it back and records it reviewed and on ([`Skills::write_and_record`],
    /// as Turn on does for an import); otherwise it is dropped and nothing is written.
    /// [`SkillsError::NotFound`] when it is no longer waiting (answered or replaced). Add is refused, and the
    /// proposal stays, while its diff is being made ([`SkillsError::StillComparing`]) and when the installed skill
    /// is not the one the diff compared with ([`SkillsError::ProposalChanged`], after which the card shows the diff
    /// against it).
    pub fn answer_proposal(&self, id: &str, add: bool) -> Result<(), SkillsError> {
        if !add {
            self.take_proposal(id)?;
            self.forget_proposal(id);
            return Ok(());
        }
        let writing = lock(&self.writing);
        let (name, snapshot, seen) = {
            let list = lock(&self.proposals);
            let (view, staged) = list
                .iter()
                .find(|(p, _)| p.id == id)
                .ok_or_else(no_longer_waiting)?;
            if view.diff_digest.is_empty() {
                return Err(SkillsError::StillComparing);
            }
            let seen = (staged.replaces, staged.base);
            (view.name.clone(), staged.snapshot.clone(), seen)
        };
        let installed = self.installed(&name);
        if (installed.there, installed.digest()) != seen {
            drop(writing);
            if let Some(snapshot) = snapshot {
                let compares = installed.digest() != Some(snapshot.digest());
                let card = self.proposal_card_diff(&name, &installed, compares, &snapshot);
                self.put_on_card(id, &card, &installed);
            }
            return Err(SkillsError::ProposalChanged);
        }
        let staged = self.take_proposal(id)?;
        let written = self.write_and_record_locked(staged);
        self.forget_proposal(id);
        written
    }

    /// Takes proposal `id` off the list, with its spool.
    fn take_proposal(&self, id: &str) -> Result<Staged, SkillsError> {
        let (view, staged) = {
            let mut list = lock(&self.proposals);
            let at = list
                .iter()
                .position(|(p, _)| p.id == id)
                .ok_or_else(no_longer_waiting)?;
            list.remove(at)
        };
        self.remove_spool(&view.diff_digest);
        self.remove_spool(&view.skill_md.digest);
        self.proposal_changes.send_modify(|n| *n += 1);
        Ok(staged)
    }

    /// Removes the spool named `digest` unless a waiting proposal shows it.
    fn remove_unused_spool(&self, digest: &str) {
        let list = lock(&self.proposals);
        if !list.iter().any(|(p, _)| p.diff_digest == digest) {
            self.remove_spool(digest);
        }
    }

    /// Host function `skill_propose`, for this data directory's VFS `vfs`
    /// ([`propose_fn`]).
    pub fn propose_host_fn(self: &Arc<Self>, vfs: Arc<Vfs>) -> HostFn {
        propose_fn(self.clone(), vfs)
    }

    /// `<vfs>/files/skills`.
    fn user_root(&self) -> PathBuf {
        self.vfs_root.join("files/skills")
    }

    /// `m` (a read error) with the VFS root on disk spelled as the VFS's `/`.
    fn vfs_text(&self, m: &str) -> String {
        let root = format!("{}/", self.vfs_root.display());
        m.replace(&root, "/")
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

    /// [`SkillRecord::forget_extension`], then a new generation and view.
    pub fn forget_extension(&self, extension: &str) -> Result<(), SkillsError> {
        lock(&self.record).forget_extension(extension)?;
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

    /// Test-only: from now on, each `skill_propose` call notifies `reached` (the first
    /// returned) and waits for `release` before it reads the draft, so a test can cut it off.
    #[cfg(feature = "test-hooks")]
    pub fn debug_hold_propose(&self) -> (Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>) {
        let pair = (
            Arc::new(tokio::sync::Notify::new()),
            Arc::new(tokio::sync::Notify::new()),
        );
        *lock(&self.hold) = Some(pair.clone());
        pair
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
            let (name, hashed, state_of): (
                &str,
                Hashed,
                Box<dyn Fn(Option<[u8; 32]>) -> SkillState>,
            ) = match user_dir(dir) {
                Some(name) => {
                    let key = SkillKey::User(name.into());
                    (
                        name,
                        self.hash_user(name),
                        Box::new(move |h| lock(&self.record).state(&key, USER_VERSION, h)),
                    )
                }
                None => {
                    let (extension, version, root) =
                        ext_dir(dir).expect("checked by the host function");
                    let key = SkillKey::Ext {
                        extension: extension.into(),
                        skill: root.into(),
                    };
                    let version = version.to_owned();
                    (
                        root.rsplit('/').next().unwrap_or(root),
                        self.hash(&self.ext_path(extension, &version, root)),
                        Box::new(move |h| self.ext_state(&key, &version, h)),
                    )
                }
            };
            let (hash, md) = match hashed {
                Hashed::Hash(h, md) => (Some(h), md),
                Hashed::TooLarge(_) => (None, None),
                Hashed::Absent => continue,
            };
            let state = state_of(hash);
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
        let found = lock(&self.listing)
            .iter()
            .find(|l| l.source != Source::Builtin && l.name == name && l.taken_by.is_none())
            .map(|l| (l.dir.clone(), l.ext.clone()));
        let Some((dir, ext)) = found else {
            return Err(SkillsError::NotOn(shown()));
        };
        let md = match ext {
            None => {
                let Hashed::Hash(h, Some(md)) = self.hash_user(&dir) else {
                    return Err(SkillsError::NotOn(shown()));
                };
                let key = SkillKey::User(dir);
                if lock(&self.record).state(&key, USER_VERSION, Some(h)) != SkillState::On {
                    return Err(SkillsError::NotOn(shown()));
                }
                md
            }
            // An extension skill: a skill of its extension's active version, on at that
            // version with its current files (plan 2d Task 7, carried from Task 4).
            Some((extension, version)) => {
                if !self.is_active_root(&extension, &version, &dir) {
                    return Err(SkillsError::NotOn(shown()));
                }
                let Hashed::Hash(h, Some(md)) =
                    self.hash(&self.ext_path(&extension, &version, &dir))
                else {
                    return Err(SkillsError::NotOn(shown()));
                };
                let key = SkillKey::Ext {
                    extension,
                    skill: dir,
                };
                if self.ext_state(&key, &version, Some(h)) != SkillState::On {
                    return Err(SkillsError::NotOn(shown()));
                }
                md
            }
        };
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
        std::fs::symlink_metadata(
            self.vfs_root
                .join("resources/skills")
                .join(dir)
                .join("SKILL.md"),
        )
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
            Err(ReadError::Rules(m)) => Hashed::TooLarge(self.vfs_text(&m)),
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
        let mut diagnostics = l.diagnostics.clone();
        let (state, state_text) = match (&l.taken_by, l.source) {
            (Some(t), _) => (SkillState::NameTaken, t.text()),
            (None, Source::Builtin) => (SkillState::On, SkillState::On.text().into()),
            (None, Source::User | Source::Extension) => {
                let (key, hashed) = match &l.ext {
                    None => (SkillKey::User(l.dir.clone()), self.hash_user(&l.dir)),
                    Some((extension, version)) => (
                        SkillKey::Ext {
                            extension: extension.clone(),
                            skill: l.dir.clone(),
                        },
                        self.hash(&self.ext_path(extension, version, &l.dir)),
                    ),
                };
                let s = match hashed {
                    Hashed::Hash(h, _) => match &l.ext {
                        None => lock(&self.record).state(&key, USER_VERSION, Some(h)),
                        Some((_, version)) => self.ext_state(&key, version, Some(h)),
                    },
                    // Which file broke which cap (Task 2 review M3).
                    Hashed::TooLarge(why) => {
                        diagnostics.insert(0, clean(&why, MAX_DIAGNOSTIC_CHARS));
                        diagnostics.truncate(MAX_DIAGNOSTICS);
                        SkillState::TooLarge
                    }
                    Hashed::Absent => SkillState::NeedsReview,
                };
                (s, s.text().into())
            }
        };
        let (key, source_text) = match (l.source, &l.ext) {
            (Source::Builtin, _) => (format!("builtin/{}", l.dir), "Built in".to_owned()),
            (Source::User, _) | (Source::Extension, None) => (
                SkillKey::User(l.dir.clone()).to_string(),
                "Your skill".to_owned(),
            ),
            (Source::Extension, Some((extension, version))) => (
                SkillKey::Ext {
                    extension: extension.clone(),
                    skill: l.dir.clone(),
                }
                .to_string(),
                format!("From extension {extension} {version}"),
            ),
        };
        UiSkill {
            key,
            name: l.name.clone(),
            description: l.description.clone(),
            source: l.source.code().into(),
            source_text,
            state: state.code().into(),
            state_text,
            diagnostics,
            scripts: l.scripts,
            origin: (l.source == Source::User)
                .then(|| SkillKey::User(l.dir.clone()))
                .and_then(|key| lock(&self.record).source(&key).map(SkillSource::view)),
        }
    }

    /// The host functions `skills_check` and `ui_skills`, for the `skills` built-in only.
    pub fn host_fns(self: &Arc<Self>) -> HostTable {
        let mut t = HostTable::new();
        t.insert("skills_check".into(), skills_check_fn(self.clone()));
        t.insert("ui_skills".into(), ui_skills_fn(self.clone()));
        t.insert(
            "skills_extension_dirs".into(),
            extension_dirs_fn(self.clone()),
        );
        t
    }
}

/// The file stamps of every regular file under `dir`, in path order; `None` when the walk
/// fails, meets anything but files and directories, or a file changed within `racy` (then the
/// directory is not cached).
fn stamps(dir: &Path, racy: Duration) -> Option<Vec<Stamp>> {
    let now = SystemTime::now();
    use walkdir::os::unix::MetadataExt as _;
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
            UNIX_EPOCH
                + Duration::new(
                    u64::try_from(s).unwrap_or(0),
                    ns.clamp(0, 999_999_999) as u32,
                )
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

/// `(extension, version, root)` of `/extensions/<extension>/<version>/<root>`, if `dir` is
/// that: an extension name, a version, and a root of at most an extension's depth less one
/// (room for its `SKILL.md`).
fn ext_dir(dir: &str) -> Option<(&str, &str, &str)> {
    let rest = dir.strip_prefix("/extensions/")?;
    let (extension, rest) = rest.split_once('/')?;
    let (version, root) = rest.split_once('/')?;
    (is_name(extension)
        && is_version(version)
        && check_path_within(root, EXTENSION_RULES.max_depth - 1).is_ok())
    .then_some((extension, version, root))
}

/// The `<dir>` of `/resources/skills/<dir>`, if `dir` is that.
fn builtin_dir(dir: &str) -> Option<&str> {
    dir.strip_prefix("/resources/skills/")
        .filter(|d| is_segment(d))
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
                let d = d
                    .as_str()
                    .ok_or("BadHandle: skills_check needs dirs: [string]")?;
                if user_dir(d).is_none() && ext_dir(d).is_none() {
                    return Err(format!(
                        "invalid: {:?} is not a {USER_SKILLS}/<dir> directory",
                        clean(d, 200)
                    ));
                }
                list.push(d.to_owned());
            }
            // An `/extensions` directory only as a skill of its extension's active version.
            let check = skills.clone();
            let refused = blocking("skills_check", move || {
                list.iter()
                    .find(|d| ext_dir(d).is_some_and(|(e, v, r)| !check.is_active_root(e, v, r)))
                    .cloned()
                    .map_or(Ok(list), Err)
            })
            .await?;
            let list = refused.map_err(|d| {
                format!(
                    "invalid: {:?} is not a skill of an active extension version",
                    clean(&d, 200)
                )
            })?;
            let out = blocking("skills_check", move || skills.check(&list)).await?;
            Ok(out.to_string())
        }
    })
}

/// Host function `skills_extension_dirs` `{ext: "skills"}` -> `{dirs: [{extension, version,
/// dir}]}`: one entry per skill of each active extension version, `dir` being
/// `/extensions/<extension>/<version>/<root>` (plan 2d Task 7, owner answer 11: the model reads
/// the skill in place), by extension name, then path. Core-only machinery like `skills_check`.
fn extension_dirs_fn(skills: Arc<Skills>) -> HostFn {
    json_host_fn(move |json: String| {
        let skills = skills.clone();
        async move {
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad skills_extension_dirs arguments: {e}"))?;
            caller(&v, "skills_extension_dirs")?;
            let out = blocking("skills_extension_dirs", move || skills.extension_dirs()).await?;
            Ok(out.to_string())
        }
    })
}

/// Arguments of `skill_propose`; a wrong-typed `call` counts as absent.
#[derive(Deserialize)]
struct ProposeArgs {
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    call: Option<String>,
    name: String,
}

/// Host function `skill_propose` `{ext: "skills", call?, name}` -> `{proposalId}`: stages the
/// draft `/workspace/skill-drafts/<name>` as a proposal ([`Skills::propose`]). Only the
/// `skills` built-in may call it ([`SKILLS_EXT`], plan 2d F16; advisory, as for the other skill
/// host functions); anything else, or malformed arguments, is `BadHandle`. It never writes a
/// skill: only the user's answer does.
fn propose_fn(skills: Arc<Skills>, vfs: Arc<Vfs>) -> HostFn {
    json_host_fn(move |json: String| {
        let (skills, vfs) = (skills.clone(), vfs.clone());
        async move {
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad skill_propose arguments: {e}"))?;
            caller(&v, "skill_propose")?;
            let args: ProposeArgs = crate::host_args::parse(&v)
                .map_err(|e| format!("BadHandle: bad skill_propose arguments: {e}"))?;
            #[cfg(feature = "test-hooks")]
            {
                let hold = lock(&skills.hold).clone();
                if let Some((reached, release)) = hold {
                    reached.notify_one();
                    release.notified().await;
                }
            }
            let view = blocking("skill_propose", move || {
                skills.propose(&vfs, &args.name, args.call.as_deref())
            })
            .await??;
            Ok(json!({ "proposalId": view.id }).to_string())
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
            "BadHandle: ui_skills source {:?} is not builtin, user or extension",
            clean(&a.source, 64)
        )
    })?;
    let mut ext = None;
    let dir = match source {
        Source::Builtin => builtin_dir(&a.dir),
        Source::User => user_dir(&a.dir),
        Source::Extension => ext_dir(&a.dir).map(|(e, v, root)| {
            ext = Some((e.to_owned(), v.to_owned()));
            root
        }),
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
            "extension" => {
                TakenBy::Extension(clean(t.extension.as_deref().unwrap_or(""), MAX_NAME_CHARS))
            }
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
        ext,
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
/// diagnostics: [string], scripts, takenBy: {source, name?, extension?} | null}],
/// problems?: [string]}` -> `{}`: the built-in's discovered index for Settings, and the skills
/// it found but does not list, each `<path>: <why>` (at most [`MAX_PROBLEMS`] kept, each cleaned
/// and cut to [`MAX_DIAGNOSTIC_CHARS`]; [`Skills::watch_problems`]). More than [`MAX_UI_SKILLS_BYTES`] of JSON or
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
            let problems = match v.get("problems") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(a)) => a
                    .iter()
                    .map(|p| p.as_str().map(|p| clean(p, MAX_DIAGNOSTIC_CHARS)))
                    .collect::<Option<Vec<String>>>()
                    .ok_or("BadHandle: ui_skills problems must be [string]")?
                    .into_iter()
                    .take(MAX_PROBLEMS)
                    .collect(),
                Some(_) => return Err("BadHandle: ui_skills problems must be [string]".into()),
            };
            blocking("ui_skills", move || {
                // A built-in row only for a built-in skill that is there (Task 2 review M4):
                // JS cannot write `/resources`, so a pushed row cannot invent one.
                let mut list = list;
                list.retain(|l| l.source != Source::Builtin || skills.builtin_exists(&l.dir));
                // An extension row only for a skill of an active version (a push can race an
                // activation: a stale row is dropped, not refused).
                list.retain(|l| match &l.ext {
                    Some((e, v)) => skills.is_active_root(e, v, &l.dir),
                    None => l.source != Source::Extension,
                });
                *lock(&skills.listing) = list;
                skills.problems.send_replace(Arc::new(problems));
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
    fn a_source_is_kept_cleared_and_merged() {
        let dir = tempfile::tempdir().unwrap();
        // A record PiDroid 2.3.0 wrote: no source.
        let old = format!(
            r#"{{"version":1,"skills":{{"user/a":{{"hashes":{{"user":"{}"}},"on":false}}}}}}"#,
            "ab".repeat(32)
        );
        std::fs::write(dir.path().join(RECORD_FILE), old).unwrap();
        let mut record = SkillRecord::open(dir.path()).unwrap();
        let key: SkillKey = "user/a".parse().unwrap();
        assert_eq!(record.source(&key), None);
        let source = SkillSource {
            url: "https://example.com/r".into(),
            reference: String::new(),
            folder: "a".into(),
            commit: "c".repeat(40),
            kind: source::RefKind::Branch,
        };
        record
            .approve_from(&key, USER_VERSION, [1; 32], Some(Some(source.clone())))
            .unwrap();
        let reopened = SkillRecord::open(dir.path()).unwrap();
        assert_eq!(reopened.source(&key), Some(&source));
        // A restore keeps it.
        let bytes = std::fs::read(dir.path().join(RECORD_FILE)).unwrap();
        let merged = merge_records(Some(&bytes), None).unwrap().unwrap();
        assert_eq!(
            parse_record(&merged).unwrap()[&key].source,
            Some(source.clone())
        );
        // The same files reviewed again keep the commit; edited ones have none.
        record.approve(&key, USER_VERSION, [1; 32]).unwrap();
        assert_eq!(record.source(&key), Some(&source));
        record.approve(&key, USER_VERSION, [2; 32]).unwrap();
        assert_eq!(record.source(&key).unwrap().commit, "");
        // Files written from elsewhere have no source.
        record
            .approve_from(&key, USER_VERSION, [3; 32], Some(None))
            .unwrap();
        assert_eq!(record.source(&key), None);
    }

    #[test]
    fn hex_round_trips() {
        let h = [0xab; 32];
        assert_eq!(unhex(&hex(&h)), Some(h));
        assert_eq!(unhex(&hex(&h).to_uppercase()), None);
        assert_eq!(unhex("ab"), None);
    }
}
