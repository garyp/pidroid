//! Proposals (plan 2a Task 8, spec §7.10): the agent's draft, snapshotted and staged with the
//! card the user reviews in the conversation or the Inbox. Only the user's answer, through the trusted UI
//! (`App::answer_ask`), installs it; the runtime can only propose
//! (`ext_propose`).
//!
//! The card is built here, in Rust, from the staged snapshot and the active version: every
//! string on it that the extension supplied (its description, file names, diff, capability
//! values) has card-unsafe characters replaced, and the UI shows it as untrusted plain text.
//!
//! The draft's tests run in the sandbox first (plan 2b Task 6; owner decision): a failing suite
//! makes no card, and the agent gets the failures as its tool error. So a card always shows a
//! passed result.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::bundle::{locked, needs_packages, test_proposal, BuildDeps, BuildFail, Tested};
use super::lookup::{look_up, unless_aborted, Asked, LookUp, STOPPED};
use super::manifest::is_name;
use super::providers::ExtProviderDecl;
use super::secrets::{secret_entries, SecretCardEntry};
use super::snapshot::{read_draft, Snapshot, EXTENSION_RULES};
use super::store::{hex, ExtError, ExtensionStore, ExtensionVersion};
use super::tests::{ExtTests, TestError, TestReport};
use crate::broker::capability::{card_unsafe, FsOp, Mode};
use crate::broker::card::template_line;
use crate::broker::Broker;
use crate::egress::Egress;
use crate::ext::manifest::Template;
use crate::ext::{attributed_ext, ExtTools, KnownExtensions};
use crate::jsbuild::packages::{summarize, Facts, PackagesSummary, LOCK_FILE};
use crate::review::{diff, Origin};
use crate::runtime::{json_host_fn, HostFn};
use crate::vfs::Vfs;

/// Most lines of the card's source diff (plan 2a "Caps and values").
pub const MAX_DIFF_LINES: usize = 3_000;
/// Most UTF-8 bytes of the lines of a card's diff: a line that does not fit is left out and counted. A line is shown
/// whole or not at all, so what is on the card reads as it is. The marks standing where lines are left out come on top,
/// at most one for each line shown and one more.
pub const MAX_DIFF_BYTES: usize = 256 * 1024;
/// How long one file's diff may search for the smallest edit before it settles for a larger one
/// (`similar`'s deadline): the input is the agent's.
pub(crate) const DIFF_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);
/// Rows of the diff on a card, as many as its collapsed form draws (`collapsedDiffLines` in the app). It protects the
/// size of the stored card and of each Inbox message, which carry them: with [`diff::CHUNK_BYTES`] it holds them to
/// 64 KiB of text.
pub(crate) const PREVIEW_ROWS: usize = 40;
/// What stands for a diff that could not be written or read.
pub(crate) const NOT_STORED: &str = "Not enough storage to show this diff.";
/// The card's test line for an extension whose packages are not all stored.
pub(crate) const TESTS_AFTER_DOWNLOAD: &str =
    "run after the download, before anything is installed";
/// Longest description on the card, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 300;
/// Most failures a refused proposal lists (plan 2b "Caps and values").
pub const MAX_LISTED_FAILURES: usize = 10;
/// The first line of a card's `diff` when it is against a version of an extension that is off.
const COMPARED_WITH_OFF: &str = "(Compared with <previous>, which is installed but off.)";
/// The first line of a card's `diff` when the files of the version compared with cannot be read,
/// so every file shows as new (`<previous>` is replaced by that version).
pub const PREVIOUS_UNREADABLE: &str =
    "(The files of <previous> could not be read, so every file shows as new.)";
/// The same, when they were read and no longer match what was installed.
pub const PREVIOUS_CHANGED: &str =
    "(The files of <previous> no longer match what was installed, so every file shows as new.)";

/// How a capability declaration changed from the active version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    Added,
    Removed,
    Same,
}

impl Change {
    pub fn as_str(self) -> &'static str {
        match self {
            Change::Added => "added",
            Change::Removed => "removed",
            Change::Same => "same",
        }
    }
}

/// One capability declaration of a tool, described with the approval card's template (its
/// placeholders shown as written: `Write files at {args.path}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityChange {
    pub tool: String,
    pub request: String,
    pub change: Change,
}

/// The install card of a proposal, stored with it (`ExtensionStore::stage`, opaque JSON; P9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalCard {
    pub name: String,
    pub version: String,
    /// The active version, if any.
    pub previous: Option<String>,
    /// The installed version the diff is against when the name is turned off (`previous` is
    /// then `None`).
    #[serde(default)]
    pub diff_base: Option<String>,
    pub description: Option<String>,
    /// The first 12 hex digits of the snapshot's digest (its pin once installed).
    pub digest12: String,
    /// Per tool, in tool order: the new declarations (added or the same), then the removed ones.
    pub capabilities: Vec<CapabilityChange>,
    /// The model providers the version declares, then those the active version declared and this
    /// one drops, each in id order.
    #[serde(default)]
    pub providers: Vec<ProviderCardEntry>,
    /// The secrets the version declares and those it drops ([`secret_entries`]).
    #[serde(default)]
    pub secrets: Vec<SecretCardEntry>,
    /// Each file of the snapshot with its size, in path order.
    pub files: Vec<(String, u64)>,
    /// The first rows of the diff against the active version's files, with none active the newest installed version's
    /// (or of the new files, whole): at most [`PREVIEW_ROWS`].
    #[serde(default)]
    pub preview: Vec<CardRow>,
    /// The rows of the whole diff.
    #[serde(default)]
    pub diff_rows: u64,
    /// Names the whole diff ([`crate::review::diff`]); empty on a card that has none, which is built again.
    #[serde(default)]
    pub diff_digest: String,
    /// The files whose change the diff cannot show.
    #[serde(default)]
    pub diff_unreadable: u64,
    /// The passed test run: `passed: 2 tests in 1.4 s` ([`TestReport::card_text`]), or
    /// `run after the download, …` with packages still to be downloaded.
    pub tests: String,
    /// The packages installing it brings; `None` when it needs none.
    #[serde(default)]
    pub packages: Option<PackagesSummary>,
    /// The skills the extension ships ([`super::skills::extension_skills`]), by path (plan 2d
    /// Task 7). Install records as reviewed those shown in full.
    pub skills: Vec<CardSkill>,
    /// Skills left out (a name clash inside the extension, no description), each
    /// `<path>: <why>`, cleaned.
    pub skill_notes: Vec<String>,
    /// Where it was proposed, when a tool call of a conversation did.
    #[serde(default)]
    pub anchor: Option<ProposalAnchor>,
}

/// One row of a card's preview ([`crate::review::diff::Row`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardRow {
    pub kind: String,
    pub text: String,
    pub continued: bool,
}

impl From<diff::Row> for CardRow {
    fn from(r: diff::Row) -> Self {
        CardRow {
            kind: r.kind.into(),
            text: r.text,
            continued: r.continued,
        }
    }
}

/// The tool call a proposal came from: the card also shows under it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalAnchor {
    /// The conversation, from the call's lease.
    pub conversation_id: String,
    /// The call's id, as the runtime reported it: it only places the card.
    pub call_id: String,
}

/// One model provider on an install card ([`provider_entries`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCardEntry {
    pub id: String,
    /// The display name, cleaned.
    pub name: String,
    /// The hosts the provider's key is sent to; empty for a provider without a key.
    pub key_origins: Vec<String>,
    /// What it can reach without asking: `host`, or `host (GET)` for a route limited to methods.
    pub reach: Vec<String>,
    /// `Added` for a new or changed declaration, `Same` for one the active version declares
    /// identically, `Removed` for one the active version declared and this one drops.
    pub change: Change,
    /// The active version, when it declared this provider differently.
    pub previous: Option<String>,
    /// The card's text for the provider, one line each, cleaned: heading, `Changed from
    /// <previous>`, the key line, the reach line.
    pub lines: Vec<String>,
}

/// One skill on an install card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardSkill {
    /// Its directory in the package (`skills/trip-notes`): the record's key.
    pub root: String,
    /// Rust's parse of its frontmatter, cleaned and cut (64 and 1024 characters).
    pub name: String,
    pub description: String,
    /// Every file of the skill appears in the card's diff with no line left out
    /// (a binary file's one line counts as shown; a file unchanged from the previous version
    /// has nothing to show). Install records only these as reviewed.
    pub shown_in_full: bool,
    /// The diff's base ([`ProposalCard::diff_base`], or the active version) has no files at all under this skill's root, so
    /// all its files are shown as new: install then reviews it when it is shown in full,
    /// whatever came before (plan 2d F17).
    pub new: bool,
}

/// Builds the card of `snap`, whose tests passed with `report`, against the active version of
/// its name, and stages both with the current [`api_stamp`](super::api_stamp). Returns the
/// proposal's id and card. The error is for the agent: the manifest's or the store's.
pub fn propose(
    store: &ExtensionStore,
    snap: &Snapshot,
    report: &TestReport,
    anchor: Option<ProposalAnchor>,
) -> Result<(String, ProposalCard), String> {
    stage_proposal(store, snap, report.card_text(), &Facts::new(), anchor)
}

/// [`propose`] with the card's test line `tests`.
fn stage_proposal(
    store: &ExtensionStore,
    snap: &Snapshot,
    tests: String,
    facts: &Facts,
    anchor: Option<ProposalAnchor>,
) -> Result<(String, ProposalCard), String> {
    let mut card = card(store, snap, facts)?;
    card.tests = tests;
    // The review keeps where it was proposed: its card shows there too, and the conversation is told what became of
    // it.
    let origin = Origin {
        conversation: anchor.as_ref().map(|a| a.conversation_id.clone()),
        call_id: anchor.as_ref().map(|a| a.call_id.clone()),
    };
    card.anchor = anchor;
    let json = serde_json::to_string(&card).map_err(|e| e.to_string())?;
    let id = store
        .stage_from(snap, &json, &super::api_stamp(), &origin)
        .map_err(|e| e.to_string())?;
    Ok((id, card))
}

/// What the diff of a proposal is made from, beside the proposed files.
pub(crate) struct Sides {
    /// The active version, if any.
    previous: Option<ExtensionVersion>,
    /// The newest installed version, when the name is turned off.
    off: Option<ExtensionVersion>,
    /// The files compared with.
    pub old: diff::Files,
    /// What the diff's first row says of them, when they are not the active version's.
    pub note: Option<String>,
}

/// The [`Sides`] of a proposal of `name` against what `store` has installed.
pub(crate) fn sides(store: &ExtensionStore, name: &str) -> Result<Sides, String> {
    let previous = store
        .active()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|v| v.name == name);
    let off = match previous {
        Some(_) => None,
        None => store
            .settled_versions()
            .map_err(|e| e.to_string())?
            .into_iter()
            .rev()
            .find(|v| v.name == name),
    };
    // The pin check of the previous version fails with a mismatch (its files changed since the
    // install) or with an I/O error (they could not be read). Either way there is no diff base:
    // every file shows as new, and the first line of the diff says so.
    let mut note = None;
    let old_files = previous
        .as_ref()
        .or(off.as_ref())
        .and_then(|v| match store.verify(v) {
            Ok(s) => {
                if off.is_some() {
                    note = Some(COMPARED_WITH_OFF.replace("<previous>", &v.version));
                }
                Some(s.files)
            }
            Err(e) => {
                log::warn!(target: "pidroid::ext", "card of {name}: {e}");
                let line = match e {
                    ExtError::PinMismatch { .. } => PREVIOUS_CHANGED,
                    _ => PREVIOUS_UNREADABLE,
                };
                note = Some(line.replace("<previous>", &v.version));
                None
            }
        })
        .unwrap_or_default();
    Ok(Sides {
        previous,
        off,
        old: old_files,
        note,
    })
}

/// The two sets of files the diff of `new` against `old` is made of. A lock that brings packages is left out: the card
/// lists all it brings.
pub(crate) fn diffed<'a>(
    old: &'a diff::Files,
    new: &'a diff::Files,
) -> (Cow<'a, diff::Files>, Cow<'a, diff::Files>) {
    if !needs_packages(new) {
        return (Cow::Borrowed(old), Cow::Borrowed(new));
    }
    let without = |files: &diff::Files| {
        let mut files = files.clone();
        files.remove(LOCK_FILE);
        Cow::Owned(files)
    };
    (without(old), without(new))
}

/// The versions of the packages PiDroid provides, from the API stamp's `<package>@<version>` words.
pub(crate) fn running_versions() -> BTreeMap<String, String> {
    super::api_stamp()
        .split_whitespace()
        .filter_map(|word| word.rsplit_once('@'))
        .map(|(name, version)| (name.to_owned(), version.to_owned()))
        .collect()
}

/// What the card says of the packages `new` brings, against those the installed version `before` runs with; `None`
/// when `new` needs none. A version installed without its packages runs with none of them.
fn packages_of(
    store: &ExtensionStore,
    before: Option<(&ExtensionVersion, &diff::Files)>,
    new: &diff::Files,
    facts: &Facts,
) -> Result<Option<PackagesSummary>, String> {
    let Some((declared, lock)) = locked(new)? else {
        return Ok(None);
    };
    let packages = store.packages().ok_or("the package store is not open")?;
    let previous = before.and_then(|(v, files)| match v.bundled {
        true => locked(files).ok().flatten(),
        false => Some(Default::default()),
    });
    let mut summary = summarize(
        &declared,
        &lock,
        previous.as_ref().map(|(d, l)| (d, l)),
        packages,
        &running_versions(),
        facts,
        u64::try_from(crate::policy::now_ms()).unwrap_or_default(),
    );
    for line in summary
        .asked
        .iter_mut()
        .chain(&mut summary.others)
        .chain(&mut summary.warnings)
        .chain(&mut summary.recent)
        .chain(&mut summary.undated)
    {
        *line = clean(line);
    }
    Ok(Some(summary))
}

/// The card of `snap` against the active version of its name in `store`, its `tests` empty.
/// With the name turned off, the source diff is against the newest installed version, while
/// everything it declares is listed as new: turning it on grants all of it.
pub fn card(
    store: &ExtensionStore,
    snap: &Snapshot,
    facts: &Facts,
) -> Result<ProposalCard, String> {
    let m = snap.manifest()?;
    let Sides {
        previous,
        off,
        old: old_files,
        note,
    } = sides(store, &m.name)?;
    let old_caps = previous
        .as_ref()
        .map(|v| v.manifest.capabilities.clone())
        .unwrap_or_default();
    let old_declares = previous
        .as_ref()
        .map(|v| v.manifest.declares.clone())
        .unwrap_or_default();
    let old_providers = previous
        .as_ref()
        .map(|v| v.manifest.providers.clone())
        .unwrap_or_default();
    let old_secrets = previous
        .as_ref()
        .map(|v| v.manifest.secrets.clone())
        .unwrap_or_default();
    let previous_version = previous.as_ref().map(|v| v.version.clone());
    let before = previous.as_ref().or(off.as_ref());
    let packages = packages_of(store, before.map(|v| (v, &old_files)), &snap.files, facts)?;
    let diff_base = off.map(|v| v.version);
    let skills = super::skills::extension_skills(snap, &m)?;
    let (diff_old, diff_new) = diffed(&old_files, &snap.files);
    let shown = card_diff(
        &store.diff_dir(),
        store.diff_bounds(),
        note.as_deref(),
        &diff_old,
        &diff_new,
    );
    let card_skills = skills
        .skills
        .iter()
        .map(|s| {
            let prefix = format!("{}/", s.root);
            CardSkill {
                root: s.root.clone(),
                name: crate::skills::clean(&s.name, crate::skills::MAX_NAME_CHARS),
                description: crate::skills::clean(
                    &s.description,
                    crate::skills::MAX_DESCRIPTION_CHARS,
                ),
                shown_in_full: !shown
                    .unreadable
                    .iter()
                    .any(|p| p.starts_with(&clean(&prefix))),
                // New only when the previous version had nothing under the root: otherwise its
                // unchanged files are not on the card, so the update rule applies.
                new: !old_files.keys().any(|p| p.starts_with(&prefix)),
            }
        })
        .collect();
    Ok(ProposalCard {
        name: m.name.clone(),
        version: m.version.clone(),
        previous: previous.map(|v| v.version),
        diff_base,
        description: m
            .description
            .as_deref()
            .map(|d| clean(&d.chars().take(MAX_DESCRIPTION_CHARS).collect::<String>())),
        digest12: hex(&snap.digest())[..12].to_string(),
        capabilities: {
            let mut changes = capability_changes(&old_caps, &m.capabilities, describe);
            changes.extend(capability_changes(&old_declares, &m.declares, |k| {
                describe_declared(k)
            }));
            changes.sort_by(|a, b| a.tool.cmp(&b.tool));
            changes
        },
        providers: provider_entries(&old_providers, previous_version.as_deref(), &m.providers),
        secrets: secret_entries(&old_secrets, previous_version.as_deref(), &m.secrets),
        files: snap
            .files
            .iter()
            .map(|(p, b)| (clean(p), b.len() as u64))
            .collect(),
        preview: shown.preview,
        diff_rows: shown.rows,
        diff_digest: shown.digest,
        diff_unreadable: shown.unreadable.len() as u64,
        tests: String::new(),
        packages,
        skills: card_skills,
        anchor: None,
        skill_notes: skills
            .diagnostics
            .iter()
            .map(|d| crate::skills::clean(d, crate::skills::MAX_DIAGNOSTIC_CHARS))
            .collect(),
    })
}

/// What a card holds of its diff.
pub(crate) struct CardDiff {
    pub preview: Vec<CardRow>,
    pub rows: u64,
    pub digest: String,
    /// The shown paths of the files whose change it cannot show.
    pub unreadable: Vec<String>,
}

/// Spools the diff and reads the card's part of it. A diff that cannot be spooled leaves a card that says so and shows
/// no file, so it can still be answered.
pub(crate) fn card_diff(
    dir: &Path,
    bounds: diff::Bounds,
    note: Option<&str>,
    old: &diff::Files,
    new: &diff::Files,
) -> CardDiff {
    let spooled = diff::Spool::open(dir, note, old, new, bounds)
        .and_then(|spool| Ok((spool.preview(PREVIEW_ROWS)?, spool)));
    match spooled {
        Ok((rows, spool)) => CardDiff {
            preview: rows.into_iter().map(CardRow::from).collect(),
            rows: spool.summary().rows,
            digest: spool.summary().digest.clone(),
            unreadable: spool.unreadable().map(str::to_owned).collect(),
        },
        Err(e) => {
            log::warn!(target: "pidroid::review", "spooling a diff: {e}");
            unshown(note, old, new)
        }
    }
}

/// The card of a diff that cannot be shown: a row saying so, and every changed file unreadable.
pub(crate) fn unshown(note: Option<&str>, old: &diff::Files, new: &diff::Files) -> CardDiff {
    let paths: std::collections::BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    CardDiff {
        preview: vec![CardRow {
            kind: "context".into(),
            text: NOT_STORED.into(),
            continued: false,
        }],
        rows: 1,
        digest: diff::digest_of(note, old, new),
        unreadable: paths
            .into_iter()
            .filter(|p| old.get(*p) != new.get(*p))
            .map(|p| clean(p))
            .collect(),
    }
}

/// `origin` as the card shows it, cleaned: the host (`https://api.example.com:8443` is
/// `api.example.com:8443`), with `http://` kept for a plain-http origin and ` (local network)`
/// after an origin allowed to reach the local network.
pub(crate) fn host_of(origin: &str, local_network: bool) -> String {
    let (scheme, host) = origin.split_once("://").unwrap_or(("https", origin));
    let host = if scheme == "http" {
        format!("http://{host}")
    } else {
        host.to_owned()
    };
    if local_network {
        clean(&format!("{host} (local network)"))
    } else {
        clean(&host)
    }
}

/// The card entries of the providers `new` declares and `old` (the active version, `previous`)
/// declared: `new`'s in id order, then the ones `new` drops. Each entry's text:
///
/// ```text
/// Adds a model provider: <name>
/// Changed from <previous>                                  (a declaration that differs)
/// Your key for it is sent only to <hosts>.                 (not for a provider without a key)
/// It can reach without asking: <hosts, `host (GET)` when limited to methods>.
/// Its tools can reach <hosts>, each time you allow it.     (only with tool origins)
/// ```
pub(crate) fn provider_entries(
    old: &[ExtProviderDecl],
    previous: Option<&str>,
    new: &[ExtProviderDecl],
) -> Vec<ProviderCardEntry> {
    let mut decls: Vec<&ExtProviderDecl> = new.iter().collect();
    decls.sort_by(|a, b| a.id.cmp(&b.id));
    let mut dropped: Vec<&ExtProviderDecl> = old
        .iter()
        .filter(|o| !new.iter().any(|n| n.id == o.id))
        .collect();
    dropped.sort_by(|a, b| a.id.cmp(&b.id));
    let entry = |d: &ExtProviderDecl, change: Change, changed_from: Option<&str>| {
        let name = clean(&d.name);
        let key_origins: Vec<String> = d
            .key
            .iter()
            .flat_map(|k| {
                k.origins.iter().map(|o| {
                    let local = d.origins.iter().any(|x| x.origin == *o && x.local_network);
                    host_of(o, local)
                })
            })
            .collect();
        let reach: Vec<String> = d
            .origins
            .iter()
            .map(|o| match &o.methods {
                Some(m) => {
                    let host = host_of(&o.origin, false);
                    let local = if o.local_network {
                        " (local network)"
                    } else {
                        ""
                    };
                    format!("{host} ({}){local}", m.join(", "))
                }
                None => host_of(&o.origin, o.local_network),
            })
            .collect();
        let mut lines = vec![match change {
            Change::Added => format!("Adds a model provider: {name}"),
            Change::Same => format!("Keeps a model provider: {name}"),
            Change::Removed => format!("Removes a model provider: {name}"),
        }];
        if let Some(prev) = changed_from {
            lines.push(format!("Changed from {}", clean(prev)));
        }
        if change != Change::Removed {
            if !key_origins.is_empty() {
                lines.push(format!(
                    "Your key for it is sent only to {}.",
                    key_origins.join(", ")
                ));
            }
            lines.push(format!(
                "It can reach without asking: {}.",
                reach.join(", ")
            ));
            if !d.tool_origins.is_empty() {
                let hosts: Vec<String> = d.tool_origins.iter().map(|o| host_of(o, false)).collect();
                lines.push(format!(
                    "Its tools can reach {}, each time you allow it.",
                    hosts.join(", ")
                ));
            }
        }
        ProviderCardEntry {
            id: clean(&d.id),
            name,
            key_origins,
            reach,
            change,
            previous: changed_from.map(str::to_owned),
            lines,
        }
    };
    let mut out: Vec<ProviderCardEntry> = decls
        .into_iter()
        .map(|d| match old.iter().find(|o| o.id == d.id) {
            None => entry(d, Change::Added, None),
            Some(o) if o == d => entry(d, Change::Same, None),
            Some(_) => entry(
                d,
                Change::Added,
                Some(previous.unwrap_or("the active version")),
            ),
        })
        .collect();
    out.extend(dropped.into_iter().map(|d| entry(d, Change::Removed, None)));
    out
}

/// `s` with each card-unsafe character (controls, format, line and paragraph separators)
/// replaced by U+FFFD; a tab becomes a space.
pub(crate) fn clean(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\t' => ' ',
            c if card_unsafe(c) => '\u{FFFD}',
            c => c,
        })
        .collect()
}

/// The declarations of each tool: the new ones in their order (`Same` if the old version
/// declares the same template), then the old ones the new version drops (`Removed`).
fn capability_changes<T: PartialEq>(
    old: &BTreeMap<String, Vec<T>>,
    new: &BTreeMap<String, Vec<T>>,
    describe: impl Fn(&T) -> String,
) -> Vec<CapabilityChange> {
    let mut tools: Vec<&String> = new.keys().chain(old.keys()).collect();
    tools.sort();
    tools.dedup();
    let none = Vec::new();
    let mut out = vec![];
    for tool in tools {
        let (o, n) = (
            old.get(tool).unwrap_or(&none),
            new.get(tool).unwrap_or(&none),
        );
        let entry = |t: &T, change| CapabilityChange {
            tool: clean(tool),
            request: describe(t),
            change,
        };
        for t in n {
            out.push(entry(
                t,
                if o.contains(t) {
                    Change::Same
                } else {
                    Change::Added
                },
            ));
        }
        for t in o.iter().filter(|t| !n.contains(t)) {
            out.push(entry(t, Change::Removed));
        }
    }
    out
}

/// What the ops with `verb` of the device source at `path` may be asked to do: their cards'
/// distinct lines, after "Ask to" unless the source's default is to allow. `None` when this build
/// has no such op.
fn device_line(verb: &str, path: &str) -> Option<String> {
    let source = crate::device::decl::sources().get(path)?;
    let mut lines: Vec<&str> = vec![];
    for op in source.ops.values() {
        if op.verb.as_str() == verb && !lines.contains(&op.card.line.as_str()) {
            lines.push(&op.card.line);
        }
    }
    if lines.is_empty() {
        return None;
    }
    let what = lines.join(" or ");
    if source.default_mode != Mode::Allow {
        return Some(format!("Ask to {what}"));
    }
    let mut chars = what.chars();
    Some(chars.next()?.to_uppercase().chain(chars).collect())
}

/// A `pidroid.declares` item as the install card describes it.
fn describe_declared(kind: &str) -> String {
    // PiDroid 2.4.0's form, which a card shows as what an update of it drops.
    if let Some(key) = kind.strip_prefix("named:") {
        return clean(&format!(
            "Ask for a permission it names \u{201c}{key}\u{201d}, described at each call"
        ));
    }
    if let Some((verb, path)) = kind.split_once(' ') {
        if path.starts_with("/device/") {
            // `check_row` refuses a manifest whose source or verb this build lacks, so the
            // fallback only gives an unparsed item a line.
            let line = device_line(verb, path).unwrap_or_else(|| format!("Ask to {kind}"));
            return clean(&format!("{line}, decided each time it is used"));
        }
        let segments = crate::broker::path::parse(path)
            .ok()
            .and_then(|p| p.ext_segments());
        let what = segments.map_or_else(|| path.to_owned(), |s| s.join(" / "));
        let verb = match verb {
            "read" => "read",
            "write" => "change",
            _ => "use",
        };
        return clean(&format!(
            "Ask for its own permission to {verb} \u{201c}{what}\u{201d}, described at each call"
        ));
    }
    let what = match kind.strip_prefix("net:") {
        Some(origin) => format!("web requests to {origin}"),
        None if kind == "fs" => "files".into(),
        None => "web requests to any site".into(),
    };
    clean(&format!("Ask for {what}, decided each time it is used"))
}

/// A request template as the install card describes it: the card's line for the request
/// ([`template_line`]), capitalized, placeholders as written.
fn describe(t: &Value) -> String {
    let line = match Template::parse("template", t) {
        Ok(t) => template_line(&t),
        Err(_) => t.to_string(),
    };
    let mut chars = line.chars();
    let line: String = match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => line,
    };
    clean(&line)
}
/// [`diff_detail`]'s diff.
pub(crate) struct Diff {
    pub text: String,
    /// Lines left out.
    pub more: u64,
}

/// A unified diff (`similar`) of every file that differs between `old` and `new`, in path
/// order, capped at [`MAX_DIFF_LINES`] lines and [`MAX_DIFF_BYTES`] bytes of them, as the
/// source-change card takes it. A file that is not UTF-8 text on either side is one line
/// (plan 2d Task 7, owner answer 12): `Binary file <path>, <n> bytes`, `Binary file
/// <path>: <old> → <new> bytes` or `Binary file <path> removed`.
pub(crate) fn diff_detail(
    old: &BTreeMap<String, Vec<u8>>,
    new: &BTreeMap<String, Vec<u8>>,
) -> Diff {
    let mut paths: Vec<&String> = old.keys().chain(new.keys()).collect();
    paths.sort();
    paths.dedup();
    let text = |files: &BTreeMap<String, Vec<u8>>, p: &str| {
        files
            .get(p)
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default()
    };
    let binary = |b: Option<&Vec<u8>>| b.is_some_and(|b| std::str::from_utf8(b).is_err());
    let mut lines: Vec<String> = vec![];
    for p in paths {
        let (o, n) = (old.get(p.as_str()), new.get(p.as_str()));
        if o == n {
            continue;
        }
        if binary(o) || binary(n) {
            let shown = clean(p);
            let line = match (o, n) {
                (None, Some(n)) => format!("Binary file {shown}, {} bytes", n.len()),
                (Some(o), Some(n)) => {
                    format!("Binary file {shown}: {} → {} bytes", o.len(), n.len())
                }
                _ => format!("Binary file {shown} removed"),
            };
            lines.push(line);
            continue;
        }
        let (a, b) = (text(old, p), text(new, p));
        let diff = similar::TextDiff::configure()
            .timeout(DIFF_TIMEOUT)
            .diff_lines(&a, &b);
        let unified = diff
            .unified_diff()
            .context_radius(3)
            .header(&format!("a/{p}"), &format!("b/{p}"))
            .to_string();
        // A lone carriage return ends a line of source too (`similar` splits there and writes
        // no newline after it), so it ends one on the card.
        let unified = unified.replace("\r\n", "\n").replace('\r', "\n");
        for l in unified.lines() {
            lines.push(clean(l));
        }
    }
    // Each line that fits both caps; each takes its length and a newline. One that does not is left out and the rest
    // go on, so one huge line cannot push a later change off the card. Where lines are left out, a line says so.
    let (mut bytes, mut kept, mut more, mut gap) = (0, 0, 0, 0);
    let mut out: Vec<String> = vec![];
    for l in lines {
        if kept < MAX_DIFF_LINES && bytes + l.len() < MAX_DIFF_BYTES {
            if gap > 0 {
                out.push(format!("… {gap} lines not shown"));
                gap = 0;
            }
            bytes += l.len() + 1;
            kept += 1;
            out.push(l);
        } else {
            more += 1;
            gap += 1;
        }
    }
    if gap > 0 {
        out.push(format!("… {gap} more lines"));
    }
    let mut text = out.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    Diff { text, more }
}

/// The extension allowed to call `ext_propose`: the install flow's built-in.
pub const PROPOSER: &str = "extension-install";

/// Arguments of `ext_propose`; a wrong-typed `ext` or `call` counts as absent.
#[derive(Deserialize)]
struct ProposeArgs {
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    ext: Option<String>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    call: Option<String>,
    #[serde(
        default,
        rename = "toolCallId",
        deserialize_with = "crate::host_args::lenient"
    )]
    tool_call_id: Option<String>,
    name: String,
    /// Choose the packages' versions anew from the registry.
    #[serde(
        default,
        rename = "latestPackages",
        deserialize_with = "crate::host_args::lenient"
    )]
    latest_packages: Option<bool>,
    #[serde(
        default,
        rename = "abortId",
        deserialize_with = "crate::host_args::lenient"
    )]
    abort_id: Option<String>,
}

/// How `ext_propose` and `ext_edit` tell who calls: the lease of `call` names the extension
/// ([`attributed_ext`]), and only [`PROPOSER`] is let through.
#[derive(Clone)]
pub(crate) struct Caller {
    pub broker: Arc<Broker>,
    pub tools: ExtTools,
    pub known: KnownExtensions,
}

impl Caller {
    /// `Ok` when the call is [`PROPOSER`]'s; `refusal` is the error for another extension.
    fn proposer(
        &self,
        call: Option<&str>,
        claimed: Option<&str>,
        refusal: String,
    ) -> Result<(), String> {
        let ext = attributed_ext(&self.broker, &self.tools, &self.known, call, claimed)?;
        if ext == PROPOSER {
            Ok(())
        } else {
            Err(refusal)
        }
    }
}

/// Host function `ext_propose {ext, call, name, latestPackages?, abortId?}` -> `{proposalId, version, digest}` (the
/// digest's first 12 hex digits): proposes the draft `/workspace/ext-drafts/<name>`. Only
/// [`PROPOSER`] may call it. The draft is resolved with the VFS's own [`Vfs::resolve`], which
/// authorizes `fs:/workspace:read` for tool call `call` (its lease counts), so a revoked read
/// blocks proposals too. It stages a proposal and never installs: only the user's answer does.
///
/// In order: the draft is snapshotted, its manifest and the store's limits checked, the lock of
/// its packages put into the snapshot ([`look_up`]), its tests run in the sandbox (`tests`,
/// holding no lock meanwhile), and only a passing suite is staged with its card. The draft is
/// left as it is.
pub(crate) fn host_fn(
    vfs: Arc<Vfs>,
    store: Arc<ExtensionStore>,
    tests: Arc<ExtTests>,
    builds: BuildDeps,
    caller: Caller,
    egress: Arc<Egress>,
) -> HostFn {
    json_host_fn(move |json: String| {
        let (vfs, store, tests) = (vfs.clone(), store.clone(), tests.clone());
        let builds = builds.clone();
        let caller = caller.clone();
        let packages = LookUp {
            broker: caller.broker.clone(),
            egress: egress.clone(),
            builds: builds.clone(),
        };
        async move {
            let check = store.clone();
            let (mut snap, anchor, asked) =
                blocking(move || read(&vfs, &check, &caller, &json)).await?;
            let abort = asked.abort.clone();
            let facts = look_up(&packages, &mut snap, asked).await?;
            // The call's Stop holds until the review is staged.
            let mut aborted = packages.broker.watch_abort(abort.as_deref());
            let built = test_proposal(&tests, store.builds(), builds, snap.clone());
            let built = unless_aborted(&mut aborted, built).await?;
            let run = match built {
                Ok(Tested::Files) => {
                    Some(unless_aborted(&mut aborted, tests.run(&snap)).await?)
                }
                Ok(Tested::Built(run)) => Some(run),
                Ok(Tested::AfterDownload) => None,
                Err(BuildFail::Version(e)) => return Err(e),
                Err(BuildFail::Later(e)) => {
                    return Err(not_right_now("The extension could not be built", &e))
                }
                Err(e @ BuildFail::Memory { .. }) => {
                    return Err(format!(
                        "The extension could not be built right now. {e} Tell the user this, with both numbers. \
                         They can close other apps and have you propose it again, or you can use smaller packages."
                    ))
                }
            };
            let line = match run {
                None => TESTS_AFTER_DOWNLOAD.to_owned(),
                Some(run) => {
                    let report = run.map_err(|e| match e {
                        TestError::Failed(r) | TestError::ConverterFailed(r) => {
                            format!("The tests could not run, so nothing was proposed: {r}")
                        }
                        TestError::Unavailable(r) => not_right_now("The tests could not run", &r),
                    })?;
                    if !report.ok() {
                        return Err(failures(&report));
                    }
                    report.card_text()
                }
            };
            if aborted.is_aborted() {
                return Err(STOPPED.into());
            }
            let (id, card) =
                blocking(move || stage_proposal(&store, &snap, line, &facts, anchor)).await?;
            Ok(
                json!({"proposalId": id, "version": card.version, "digest": card.digest12})
                    .to_string(),
            )
        }
    })
}

/// Arguments of `ext_edit`; a wrong-typed `ext` or `call` counts as absent.
#[derive(Deserialize)]
struct EditArgs {
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    ext: Option<String>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    call: Option<String>,
    name: String,
    #[serde(default)]
    replace: bool,
}

/// The refusal for a proposal that may succeed on another try: `what` did not happen
/// because of `why`, a phrase or a whole sentence.
fn not_right_now(what: &str, why: &str) -> String {
    format!(
        "{what} right now ({}); propose again.",
        why.trim_end_matches('.')
    )
}

/// Host function `ext_edit {ext, call, name, replace?}` -> `{draft, version}` (plan 2d Task 7,
/// owner answer 13): copies the active installed version of extension `name` (or, with none
/// active, the one PiDroid turned off for being written for an older PiDroid, so it can be
/// rewritten; [`editable`]), byte for byte, into the agent's draft `/workspace/ext-drafts/<name>`, so it can edit it, raise `version`
/// and propose it. Only [`PROPOSER`] may call it. The draft is resolved with [`Vfs::resolve`]
/// for writing, which authorizes `fs:/workspace:write` for tool call `call` (its lease counts),
/// as `ext_propose` does for reading. The files come from the store, verified against the pin
/// ([`ExtensionStore::verify`]), never through the VFS. Refused, in order: a built-in or
/// reserved name; no installed version; turned off by the user; files that no longer
/// match the pin; a draft that already has files, unless `replace`. The copy is written beside
/// a sibling unique to the call (`.<name>.edit-<id>`) and renamed into place, so a failure
/// or a concurrent call leaves one complete copy (or the old draft, or nothing), never a mix.
pub(crate) fn edit_host_fn(vfs: Arc<Vfs>, store: Arc<ExtensionStore>, caller: Caller) -> HostFn {
    json_host_fn(move |json: String| {
        let (vfs, store) = (vfs.clone(), store.clone());
        let caller = caller.clone();
        async move {
            let out = blocking(move || edit(&vfs, &store, &caller, &json)).await?;
            Ok(out.to_string())
        }
    })
}

/// [`edit_host_fn`]'s work.
fn edit(vfs: &Vfs, store: &ExtensionStore, caller: &Caller, json: &str) -> Result<Value, String> {
    let v: Value = serde_json::from_str(json)
        .map_err(|e| format!("BadHandle: bad ext_edit arguments: {e}"))?;
    let args: EditArgs = crate::host_args::parse(&v)
        .map_err(|e| format!("BadHandle: bad ext_edit arguments: {e}"))?;
    caller.proposer(
        args.call.as_deref(),
        args.ext.as_deref(),
        format!("BadHandle: only {PROPOSER} edits extensions"),
    )?;
    let name = args.name.as_str();
    if !is_name(name) {
        return Err(
            "invalid: name: not 1-64 characters of lowercase letters, digits and hyphens".into(),
        );
    }
    if super::is_reserved_name(name) {
        // An installed extension of a name a newer PiDroid took keeps its files.
        let kept = store.all_versions().map_err(|e| e.to_string())?;
        let hint = if kept.iter().any(|v| v.name == name) {
            format!("; the installed one's files are readable under /extensions/{name}/")
        } else {
            String::new()
        };
        return Err(format!(
            "{name} is built into PiDroid and cannot be edited{hint}"
        ));
    }
    let path = format!("/workspace/ext-drafts/{name}");
    let resolved = vfs
        .resolve(&path, FsOp::Write, args.call.as_deref())
        .map_err(|e| e.message)?;
    let disk = resolved.disk().map_err(|e| e.message)?.to_path_buf();
    let versions = store.versions().map_err(|e| e.to_string())?;
    let mine: Vec<_> = versions.into_iter().filter(|v| v.name == name).collect();
    if mine.is_empty() {
        return Err(format!("no installed extension named {name}"));
    }
    let Some(active) = editable(mine) else {
        return Err(format!(
            "{name} is turned off; the user can turn it on in Settings → Extensions, and its \
             versions are readable under /extensions/{name}/"
        ));
    };
    let snap = store.verify(&active).map_err(|e| match e {
        ExtError::PinMismatch { .. } => format!(
            "{name} {}: its files no longer match what the user installed",
            active.version
        ),
        e => e.to_string(),
    })?;
    let io = |e: std::io::Error| format!("{path}: {e}");
    match std::fs::symlink_metadata(&disk) {
        Ok(m) => {
            let has_files = !m.is_dir() || std::fs::read_dir(&disk).map_err(io)?.next().is_some();
            if has_files && !args.replace {
                return Err(format!(
                    "{path} already has files; pass replace: true to overwrite it, or edit that draft"
                ));
            }
            if !m.is_dir() {
                std::fs::remove_file(&disk).map_err(io)?;
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(e)),
    }
    let parent = disk
        .parent()
        .ok_or_else(|| format!("{path}: no parent"))?
        .to_path_buf();
    std::fs::create_dir_all(&parent).map_err(io)?;
    // A sibling unique to this call (`.<name>.edit-<id>`, hidden, so never a draft name): two
    // calls for one name never write into the same directory, so the draft that ends up in
    // place is one call's complete copy, never a mix.
    let mut id = [0u8; 8];
    getrandom::fill(&mut id).map_err(|e| format!("random: {e}"))?;
    let id = hex(&id);
    let tmp = parent.join(format!(".{name}.edit-{id}"));
    let old = parent.join(format!(".{name}.old-{id}"));
    let cleanup = |p: &std::path::Path| match std::fs::remove_dir_all(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            log::warn!(target: "pidroid::ext", "removing {}: {e}", p.display())
        }
        _ => {}
    };
    if let Err(e) = snap.write_tree_at(&tmp, &EXTENSION_RULES) {
        cleanup(&tmp);
        return Err(io(e));
    }
    // The old draft (checked above) moves aside; another call may already have moved it.
    match std::fs::rename(&disk, &old) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            cleanup(&tmp);
            return Err(io(e));
        }
        _ => {}
    }
    // `rename(2)` does not replace a non-empty directory: if another call put its copy in place
    // meanwhile, that complete copy stays and this one is dropped.
    let placed = std::fs::rename(&tmp, &disk);
    cleanup(&old);
    if let Err(e) = placed {
        cleanup(&tmp);
        return Err(format!(
            "{path} changed while copying ({e}); call edit_extension again"
        ));
    }
    Ok(json!({"draft": path, "version": active.version}))
}

/// The version of one extension's `versions` (in install order) that `ext_edit` copies: the
/// active one. With none, the newest one turned off for being written for an older PiDroid,
/// unless another version has passed its tests on this PiDroid: the user can turn that one on,
/// so the extension is off by their own choice.
pub(crate) fn editable(mut versions: Vec<ExtensionVersion>) -> Option<ExtensionVersion> {
    if let Some(at) = versions.iter().position(|v| v.active) {
        return Some(versions.swap_remove(at));
    }
    let old_style = |v: &ExtensionVersion| {
        v.load_error.as_deref() == Some(crate::agent::old_style_reason(&v.name).as_str())
    };
    let stamp = crate::ext::api_stamp();
    if versions
        .iter()
        .any(|v| !old_style(v) && v.tests_stamp.as_deref() == Some(stamp.as_str()))
    {
        return None;
    }
    versions.into_iter().rev().find(old_style)
}

/// Runs `f` on a blocking thread.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| format!("invalid: extension host call panicked: {e}"))?
}

/// The agent's error for a run whose cases failed: the counts, then the first
/// [`MAX_LISTED_FAILURES`] failures, one per line. Names and errors come already cut and
/// cleaned by [`ExtTests::run`].
pub(crate) fn failures(report: &TestReport) -> String {
    let n = report.passed_count + report.failed_count;
    format!(
        "The tests failed ({} of {n}), so nothing was proposed:{}",
        report.failed_count,
        failure_list(report)
    )
}

/// The first [`MAX_LISTED_FAILURES`] failures, each on a line of its own, starting with a newline.
pub(crate) fn failure_list(report: &TestReport) -> String {
    let mut out = String::new();
    for (name, error) in report.failed.iter().take(MAX_LISTED_FAILURES) {
        out.push_str(&format!("\n- {name}: {error}"));
    }
    out
}

/// Checks the arguments, resolves and snapshots the draft, checks its manifest, and that the
/// store would stage it (not installed, room for another proposal), so a refusal does not
/// wait for the tests.
fn read(
    vfs: &Vfs,
    store: &ExtensionStore,
    caller: &Caller,
    json: &str,
) -> Result<(Snapshot, Option<ProposalAnchor>, Asked), String> {
    let v: Value = serde_json::from_str(json)
        .map_err(|e| format!("BadHandle: bad ext_propose arguments: {e}"))?;
    let args: ProposeArgs = crate::host_args::parse(&v)
        .map_err(|e| format!("BadHandle: bad ext_propose arguments: {e}"))?;
    caller.proposer(
        args.call.as_deref(),
        args.ext.as_deref(),
        format!("BadHandle: only {PROPOSER} proposes extensions"),
    )?;
    if !is_name(&args.name) {
        return Err(
            "invalid: name: not 1-64 characters of lowercase letters, digits and hyphens".into(),
        );
    }
    let path = format!("/workspace/ext-drafts/{}", args.name);
    let resolved = vfs
        .resolve(&path, FsOp::Read, args.call.as_deref())
        .map_err(|e| e.message)?;
    let disk = resolved.disk().map_err(|e| e.message)?;
    match std::fs::symlink_metadata(disk) {
        Ok(m) if m.is_dir() => {}
        _ => return Err(format!("{path}: no such directory")),
    }
    let snap = read_draft(disk)?;
    let m = snap.manifest()?;
    store
        .check_stage(&m.name, &m.version)
        .map_err(|e| e.to_string())?;
    crate::providers::extension::check_provider_clash(store, &m.name, &m.providers)?;
    super::secrets::check_secret_clash(store, &m.name, &m.secrets)?;
    let asked = Asked {
        call: args.call.clone(),
        abort: args.abort_id,
        latest: args.latest_packages == Some(true),
    };
    let origin = proposal_origin(&caller.broker, args.call.as_deref(), args.tool_call_id);
    let anchor = origin
        .conversation
        .zip(origin.call_id)
        .map(|(conversation_id, call_id)| ProposalAnchor {
            conversation_id,
            call_id,
        });
    Ok((snap, anchor, asked))
}

/// Where a proposal comes from: the conversation of the tool call leased as `call`, and the tool call id the runtime
/// reported, which only places the card.
pub(crate) fn proposal_origin(
    broker: &Broker,
    call: Option<&str>,
    tool_call_id: Option<String>,
) -> crate::review::Origin {
    crate::review::Origin {
        conversation: broker.call_attribution(call).conversation,
        // Cut as the conversation's feed cuts ids, so a long one still matches its row.
        call_id: tool_call_id.map(|mut id| {
            id.truncate(id.floor_char_boundary(crate::ui::conversation::MAX_UI_ID));
            id
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A cause that is a whole sentence reads as one inside the parentheses.
    #[test]
    fn a_cause_ending_in_a_full_stop_is_punctuated_once() {
        assert_eq!(
            not_right_now("The tests could not run", "600 MB is free."),
            "The tests could not run right now (600 MB is free); propose again."
        );
    }

    /// The counts are the report's, not its lists' lengths (capped at 50); at most ten
    /// failures are listed.
    #[test]
    fn failures_use_the_counts() {
        let report = TestReport {
            passed: vec!["p".into()],
            failed: (0..50)
                .map(|i| (format!("case {i}"), format!("e{i}")))
                .collect(),
            passed_count: 3,
            failed_count: 70,
            ms: 10,
        };
        let text = failures(&report);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0],
            "The tests failed (70 of 73), so nothing was proposed:"
        );
        assert_eq!(lines.len(), 1 + MAX_LISTED_FAILURES);
        assert_eq!(lines[1], "- case 0: e0");
    }

    fn decl(
        id: &str,
        name: &str,
        key_origin: Option<&str>,
        origins: &[(&str, Option<&[&str]>)],
    ) -> ExtProviderDecl {
        use crate::ext::{ExtKey, ExtOrigin};
        ExtProviderDecl {
            tool_origins: vec![],
            id: id.into(),
            name: name.into(),
            key_hint: None,
            key: key_origin.map(|o| ExtKey {
                origins: vec![o.into()],
                header: "authorization".into(),
                prefix: "Bearer ".into(),
            }),
            origins: origins
                .iter()
                .map(|(o, m)| ExtOrigin {
                    origin: (*o).into(),
                    path_prefix: None,
                    methods: m.map(|m| m.iter().map(|s| s.to_string()).collect()),
                    local_network: o.starts_with("http://"),
                })
                .collect(),
        }
    }

    #[test]
    fn tool_origins_are_named_as_asked_each_time() {
        let mut d = decl(
            "ext-t",
            "T",
            Some("https://inference.t.example"),
            &[("https://inference.t.example", None)],
        );
        d.tool_origins = vec!["https://search.t.example".into()];
        d.key
            .as_mut()
            .unwrap()
            .origins
            .push("https://search.t.example".into());
        let got = provider_entries(&[], None, &[d]);
        assert_eq!(
            got[0].key_origins,
            ["inference.t.example", "search.t.example"]
        );
        assert_eq!(
            got[0].lines.last().unwrap(),
            "Its tools can reach search.t.example, each time you allow it."
        );
        assert_eq!(got[0].reach, ["inference.t.example"]);
    }

    #[test]
    fn card_lists_provider_lines() {
        let tin = decl(
            "ext-tinfoil",
            "Tin\u{202E}foil",
            Some("https://inference.tinfoil.sh"),
            &[
                ("https://inference.tinfoil.sh", None),
                ("https://kdsintf.amd.com", Some(&["GET"][..])),
                ("https://x.example:8443", Some(&["GET", "HEAD"][..])),
                ("http://192.168.1.5:11434", None),
            ],
        );
        let free = decl("ext-free", "Free", None, &[("https://free.example", None)]);
        let got = provider_entries(&[], None, &[tin, free]);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].id, "ext-free");
        assert_eq!(
            got[0].lines,
            [
                "Adds a model provider: Free",
                "It can reach without asking: free.example."
            ]
        );
        assert_eq!(got[1].name, "Tin\u{FFFD}foil");
        assert_eq!(got[1].key_origins, ["inference.tinfoil.sh"]);
        assert_eq!(
            got[1].reach,
            [
                "inference.tinfoil.sh",
                "kdsintf.amd.com (GET)",
                "x.example:8443 (GET, HEAD)",
                "http://192.168.1.5:11434 (local network)"
            ]
        );
        assert_eq!(
            got[1].lines,
            [
                "Adds a model provider: Tin\u{FFFD}foil",
                "Your key for it is sent only to inference.tinfoil.sh.",
                "It can reach without asking: inference.tinfoil.sh, kdsintf.amd.com (GET), x.example:8443 (GET, HEAD), http://192.168.1.5:11434 (local network)."
            ]
        );
        assert!(got
            .iter()
            .all(|e| e.change == Change::Added && e.previous.is_none()));
    }

    #[test]
    fn card_shows_local_network_key_origin() {
        let d = decl(
            "ext-lan",
            "Lan",
            Some("http://10.0.0.2:8080"),
            &[("http://10.0.0.2:8080", None)],
        );
        let got = provider_entries(&[], None, &[d]);
        assert_eq!(
            got[0].lines[1],
            "Your key for it is sent only to http://10.0.0.2:8080 (local network)."
        );
    }

    #[test]
    fn card_marks_changed_provider() {
        let old = decl(
            "ext-a",
            "A",
            Some("https://a.example"),
            &[("https://a.example", None)],
        );
        let moved = decl(
            "ext-a",
            "A",
            Some("https://b.example"),
            &[("https://a.example", None), ("https://b.example", None)],
        );
        let got = provider_entries(&[old.clone()], Some("1.0.0"), &[moved]);
        assert_eq!(got[0].previous.as_deref(), Some("1.0.0"));
        assert_eq!(got[0].lines[0], "Adds a model provider: A");
        assert_eq!(got[0].lines[1], "Changed from 1.0.0");
        assert_eq!(
            got[0].lines[2],
            "Your key for it is sent only to b.example."
        );
        // Unchanged and dropped ones.
        let gone = decl("ext-z", "Z", None, &[("https://z.example", None)]);
        let got = provider_entries(&[old.clone(), gone], Some("1.0.0"), &[old]);
        assert_eq!(got.len(), 2);
        assert_eq!(
            (got[0].change, got[0].previous.clone()),
            (Change::Same, None)
        );
        assert_eq!(got[1].change, Change::Removed);
        assert_eq!(got[1].lines, ["Removes a model provider: Z"]);
    }

    #[test]
    fn describes_templates_like_the_card() {
        assert_eq!(
            describe(&json!({"verb": "write", "file": "{args.path}"})),
            "Change or delete files at {args.path}"
        );
        assert_eq!(
            describe(&json!({"verb": "read", "path": "/net/https/example.a/"})),
            "Open a page on a.example"
        );
        assert_eq!(
            describe(&json!({"verb": "read", "url": "{args.url}"})),
            "Open a page on {args.url}"
        );
        assert_eq!(
            describe(&json!({"verb": "call", "path": "/device/share"})),
            "Share a file or text with another app"
        );
    }

    #[test]
    fn declared_items_read_as_what_may_be_asked_for() {
        assert_eq!(
            describe_declared("fs"),
            "Ask for files, decided each time it is used"
        );
        assert_eq!(
            describe_declared("net"),
            "Ask for web requests to any site, decided each time it is used"
        );
        assert_eq!(
            describe_declared("net:https://a.example"),
            "Ask for web requests to https://a.example, decided each time it is used"
        );
        for (item, words) in [
            // One line for a source's several ops.
            ("read /device/calendar", "read your calendar"),
            (
                "call /device/share",
                "share a file or text with another app",
            ),
        ] {
            assert_eq!(
                describe_declared(item),
                format!("Ask to {words}, decided each time it is used")
            );
        }
        // A source whose default is to allow is not asked about.
        assert_eq!(
            describe_declared("call /device/notify"),
            "Post a notification, decided each time it is used"
        );
        // No stored manifest lists a source this build lacks (`check_row` refuses it): the item
        // itself stands for the line.
        assert_eq!(
            describe_declared("read /device/gone"),
            "Ask to read /device/gone, decided each time it is used"
        );
        for (item, words) in [
            (
                "read /ext/demo/conversations",
                "read \u{201c}conversations\u{201d}",
            ),
            ("write /ext/demo/a%20b/c", "change \u{201c}a b / c\u{201d}"),
            ("call /ext/demo/publish", "use \u{201c}publish\u{201d}"),
        ] {
            assert_eq!(
                describe_declared(item),
                format!("Ask for its own permission to {words}, described at each call")
            );
        }
    }

    #[test]
    fn capability_changes_per_tool() {
        let fs = json!({"verb": "read", "file": "{args.p}"});
        let net = json!({"verb": "read", "path": "/net/https/example.a/"});
        let old = BTreeMap::from([
            ("a".to_string(), vec![fs.clone(), net.clone()]),
            ("gone".to_string(), vec![fs.clone()]),
        ]);
        let new = BTreeMap::from([("a".to_string(), vec![fs.clone()])]);
        let got: Vec<(String, Change)> = capability_changes(&old, &new, describe)
            .into_iter()
            .map(|c| (c.tool, c.change))
            .collect();
        assert_eq!(
            got,
            vec![
                ("a".into(), Change::Same),
                ("a".into(), Change::Removed),
                ("gone".into(), Change::Removed)
            ]
        );
    }

    /// A lone carriage return ends a line of source, so it ends one on the card: the added code
    /// cannot sit inside an unchanged line.
    #[test]
    fn a_lone_carriage_return_splits_diff_lines() {
        let old = BTreeMap::from([("a.js".to_string(), b"a\rb\n".to_vec())]);
        let new = BTreeMap::from([("a.js".to_string(), b"a\revil();\rb\n".to_vec())]);
        let diff = diff_detail(&old, &new).text;
        assert!(diff.lines().any(|l| l == "+evil();"), "{diff:?}");
    }

    #[test]
    fn diff_is_capped_and_card_safe() {
        let old = BTreeMap::new();
        let body: String = (0..3_100).map(|i| format!("line {i}\u{202E}\n")).collect();
        let new = BTreeMap::from([("a.ts".to_string(), body.into_bytes())]);
        let Diff { text: diff, more } = diff_detail(&old, &new);
        // 3 header lines and 3,100 added lines: 103 past the cap.
        assert_eq!(more, 103);
        assert!(
            diff.ends_with("… 103 more lines\n"),
            "{}",
            &diff[diff.len() - 40..]
        );
        assert!(!diff.contains('\u{202E}'));
        assert_eq!(diff.lines().count(), MAX_DIFF_LINES + 1);
        // 2,000 lines of 300 characters: past 256 KiB long before the line cap.
        let wide: String = (0..2_000)
            .map(|_| format!("{}\n", "y".repeat(299)))
            .collect();
        let wide = BTreeMap::from([("w.ts".to_string(), wide.into_bytes())]);
        let Diff { text: diff, more } = diff_detail(&old, &wide);
        let kept = diff.lines().count() - 1;
        assert_eq!(kept as u64 + more, 2_003);
        assert!(diff.len() <= MAX_DIFF_BYTES + 40, "{}", diff.len());
        assert!(diff.ends_with(&format!("… {more} more lines\n")));
    }

    /// What the user approves is what they can read: a line is never shortened.
    #[test]
    fn a_long_diff_line_is_shown_whole() {
        let old = BTreeMap::new();
        let line = "word ".repeat(1_000);
        let new = BTreeMap::from([("b.md".to_string(), format!("{line}\n").into_bytes())]);
        let d = diff_detail(&old, &new);
        assert!(d.text.lines().any(|l| l == format!("+{line}")));
        assert_eq!(d.more, 0);
    }

    /// A line too long for the byte cap is left out whole and counted, never shown in part.
    #[test]
    fn a_line_past_the_byte_cap_is_left_out_and_counted() {
        let old = BTreeMap::new();
        let line = "z".repeat(MAX_DIFF_BYTES);
        let new = BTreeMap::from([("m.js".to_string(), format!("{line}\n").into_bytes())]);
        let d = diff_detail(&old, &new);
        assert!(!d.text.contains("+z"));
        assert_eq!(d.more, 1);
        assert!(d.text.ends_with("… 1 more lines\n"));
    }

    /// One line too long to show does not take the lines after it off the card, and the gap is said where it is.
    #[test]
    fn the_lines_after_an_oversized_line_are_shown() {
        let old = BTreeMap::new();
        let huge = "z".repeat(MAX_DIFF_BYTES);
        let new = BTreeMap::from([
            (
                "a.min.js".to_string(),
                format!("{huge}\nafter\n").into_bytes(),
            ),
            ("b.js".to_string(), b"evil();\n".to_vec()),
        ]);
        let d = diff_detail(&old, &new);
        let lines: Vec<&str> = d.text.lines().collect();
        let after = lines
            .iter()
            .position(|l| *l == "+after")
            .expect("{lines:?}");
        assert_eq!(lines[after - 1], "… 1 lines not shown");
        assert!(lines.contains(&"+evil();"));
        assert_eq!(d.more, 1);
    }
}
