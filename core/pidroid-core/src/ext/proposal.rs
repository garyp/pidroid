//! Proposals (plan 2a Task 8, spec §7.10): the agent's draft, snapshotted and staged with the
//! card the user reviews in the Inbox. Only the user's answer, through the trusted UI
//! (`App::answer_extension_proposal`), installs it; the runtime can only propose
//! (`ext_propose`).
//!
//! The card is built here, in Rust, from the staged snapshot and the active version: every
//! string on it that the extension supplied (its description, file names, diff, capability
//! values) has card-unsafe characters replaced, and the UI shows it as untrusted plain text.
//!
//! The draft's tests run in the sandbox first (plan 2b Task 6; owner decision): a failing suite
//! makes no card, and the agent gets the failures as its tool error. So a card always shows a
//! passed result.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::manifest::is_name;
use super::snapshot::{read_draft, Snapshot, EXTENSION_RULES};
use super::store::{hex, ExtError, ExtensionStore};
use super::tests::{ExtTests, TestError, TestReport};
use crate::broker::capability::{card_unsafe, fill_card_template, FsOp};
use crate::runtime::{json_host_fn, HostFn};
use crate::vfs::Vfs;

/// Most lines of the card's source diff (plan 2a "Caps and values").
pub const MAX_DIFF_LINES: usize = 3_000;
/// Longest diff line, in characters; the rest is cut.
pub const MAX_DIFF_LINE_CHARS: usize = 300;
/// Most UTF-8 bytes of the card's diff (fix round 1): lines past it are left out and counted.
pub const MAX_DIFF_BYTES: usize = 256 * 1024;
/// How long one file's diff may search for the smallest edit before it settles for a larger one
/// (`similar`'s deadline): the input is the agent's.
const DIFF_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);
/// Longest description on the card, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 300;
/// Most failures a refused proposal lists (plan 2b "Caps and values").
pub const MAX_LISTED_FAILURES: usize = 10;
/// The first line of a card's `diff` when the active version's files cannot be read, so every
/// file shows as new (`<previous>` is replaced by that version).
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
    pub description: Option<String>,
    /// The first 12 hex digits of the snapshot's digest (its pin once installed).
    pub digest12: String,
    /// Per tool, in tool order: the new declarations (added or the same), then the removed ones.
    pub capabilities: Vec<CapabilityChange>,
    /// Each file of the snapshot with its size, in path order.
    pub files: Vec<(String, u64)>,
    /// A unified diff against the active version's files (or of the new files, whole), at most
    /// [`MAX_DIFF_LINES`] lines of at most [`MAX_DIFF_LINE_CHARS`] characters.
    pub diff: String,
    /// How many diff lines were left out, past [`MAX_DIFF_LINES`] or [`MAX_DIFF_BYTES`]
    /// (`… N more lines` ends the diff then).
    pub diff_truncated: u64,
    /// The passed test run: `passed: 2 tests in 1.4 s` ([`TestReport::card_text`]).
    pub tests: String,
    /// The skills the extension ships ([`super::skills::extension_skills`]), by path (plan 2d
    /// Task 7). Install records as reviewed those shown in full.
    pub skills: Vec<CardSkill>,
    /// Skills left out (a name clash inside the extension, no description), each
    /// `<path>: <why>`, cleaned.
    pub skill_notes: Vec<String>,
}

/// One skill on an install card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardSkill {
    /// Its directory in the package (`skills/trip-notes`): the record's key.
    pub root: String,
    /// Rust's parse of its frontmatter, cleaned and cut (64 and 1024 characters).
    pub name: String,
    pub description: String,
    /// Every file of the skill appears in the card's diff with no line cut and none left out
    /// (a binary file's one line counts as shown; a file unchanged from the previous version
    /// has nothing to show). Install records only these as reviewed.
    pub shown_in_full: bool,
    /// The diff's base (the active version) has no files at all under this skill's root, so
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
) -> Result<(String, ProposalCard), String> {
    let mut card = card(store, snap)?;
    card.tests = report.card_text();
    let json = serde_json::to_string(&card).map_err(|e| e.to_string())?;
    let id = store
        .stage(snap, &json, super::api_stamp())
        .map_err(|e| e.to_string())?;
    Ok((id, card))
}

/// The card of `snap` against the active version of its name in `store`, its `tests` empty.
pub fn card(store: &ExtensionStore, snap: &Snapshot) -> Result<ProposalCard, String> {
    let m = snap.manifest()?;
    let previous = store
        .active()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|v| v.name == m.name);
    // The pin check of the previous version fails with a mismatch (its files changed since the
    // install) or with an I/O error (they could not be read). Either way there is no diff base:
    // every file shows as new, and the first line of the diff says so.
    let mut note = None;
    let old_files = previous
        .as_ref()
        .and_then(|v| match store.verify(v) {
            Ok(s) => Some(s.files),
            Err(e) => {
                log::warn!(target: "pidroid::ext", "card of {}: {e}", m.name);
                let line = match e {
                    ExtError::PinMismatch { .. } => PREVIOUS_CHANGED,
                    _ => PREVIOUS_UNREADABLE,
                };
                note = Some(line.replace("<previous>", &v.version));
                None
            }
        })
        .unwrap_or_default();
    let old_caps = previous
        .as_ref()
        .map(|v| v.manifest.capabilities.clone())
        .unwrap_or_default();
    let skills = super::skills::extension_skills(snap, &m)?;
    let shown = diff_detail(&old_files, &snap.files);
    let (mut diff, diff_truncated) = (shown.text, shown.more);
    if let Some(note) = note {
        diff = format!("{note}\n{diff}");
    }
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
                shown_in_full: !shown.cut.iter().any(|p| p.starts_with(&prefix)),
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
        description: m
            .description
            .as_deref()
            .map(|d| clean(&d.chars().take(MAX_DESCRIPTION_CHARS).collect::<String>())),
        digest12: hex(&snap.digest())[..12].to_string(),
        capabilities: capability_changes(&old_caps, &m.capabilities),
        files: snap
            .files
            .iter()
            .map(|(p, b)| (clean(p), b.len() as u64))
            .collect(),
        diff,
        diff_truncated,
        tests: String::new(),
        skills: card_skills,
        skill_notes: skills
            .diagnostics
            .iter()
            .map(|d| crate::skills::clean(d, crate::skills::MAX_DIAGNOSTIC_CHARS))
            .collect(),
    })
}

/// `s` with each card-unsafe character (controls, format, line and paragraph separators)
/// replaced by U+FFFD; a tab becomes a space.
fn clean(s: &str) -> String {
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
fn capability_changes(
    old: &BTreeMap<String, Vec<Value>>,
    new: &BTreeMap<String, Vec<Value>>,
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
        let entry = |t: &Value, change| CapabilityChange {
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

/// A request template as the approval card would describe the request: its kind's card
/// template filled with the template's fields, placeholders as written.
fn describe(t: &Value) -> String {
    let kind = t["kind"].as_str().unwrap_or_default();
    let mut fields: Vec<(String, String)> = t
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.as_str() != "kind")
        .map(|(k, v)| {
            let v = match v {
                Value::String(s) => s.clone(),
                v => v.to_string(),
            };
            (k.clone(), v)
        })
        .collect();
    // A `net` template may give only its URL; the runtime derives the origin from it.
    if kind == "net" && t.get("origin").is_none() {
        if let Some(url) = t["url"].as_str() {
            fields.push(("origin".into(), url.into()));
        }
    }
    let borrowed: Vec<(&str, &str)> = fields
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    clean(&fill_card_template(kind, &borrowed).unwrap_or_else(|| t.to_string()))
}

/// A unified diff (`similar`) of every file that differs between `old` and `new`, in path
/// order, capped at [`MAX_DIFF_LINES`] lines of [`MAX_DIFF_LINE_CHARS`] characters and
/// [`MAX_DIFF_BYTES`] bytes in all; returns it and how many lines were left out. A file that is
/// not UTF-8 text on either side is one line (plan 2d Task 7, owner answer 12): `Binary file
/// <path>, <n> bytes`, `Binary file <path>: <old> → <new> bytes` or `Binary file <path>
/// removed`. Shared with the skill proposal card ([`crate::skills::Skills::propose`], plan 2d
/// Task 6).
pub(crate) fn source_diff(
    old: &BTreeMap<String, Vec<u8>>,
    new: &BTreeMap<String, Vec<u8>>,
) -> (String, u64) {
    let d = diff_detail(old, new);
    (d.text, d.more)
}

/// [`source_diff`]'s diff, and which files the caps cut.
pub(crate) struct Diff {
    pub text: String,
    /// Lines left out.
    pub more: u64,
    /// The paths with a line cut at [`MAX_DIFF_LINE_CHARS`] or a line left out.
    pub cut: std::collections::BTreeSet<String>,
}

/// [`source_diff`], with the paths the caps cut.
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
    let mut cut = std::collections::BTreeSet::new();
    // Each line with its file.
    let mut lines: Vec<(&String, String)> = vec![];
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
            lines.push((p, line));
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
        for l in unified.lines() {
            if l.chars().count() > MAX_DIFF_LINE_CHARS {
                cut.insert(p.clone());
            }
            lines.push((
                p,
                clean(&l.chars().take(MAX_DIFF_LINE_CHARS).collect::<String>()),
            ));
        }
    }
    // The lines that fit both caps; each takes its length and a newline.
    let mut bytes = 0;
    let kept = lines
        .iter()
        .take(MAX_DIFF_LINES)
        .take_while(|(_, l)| {
            bytes += l.len() + 1;
            bytes <= MAX_DIFF_BYTES
        })
        .count();
    let more = lines.len() - kept;
    cut.extend(lines[kept..].iter().map(|(p, _)| (*p).clone()));
    let mut out: Vec<String> = lines.into_iter().take(kept).map(|(_, l)| l).collect();
    if more > 0 {
        out.push(format!("… {more} more lines"));
    }
    let mut text = out.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    Diff {
        text,
        more: more as u64,
        cut,
    }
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
    name: String,
}

/// Host function `ext_propose {ext, call, name}` -> `{proposalId, version, digest}` (the
/// digest's first 12 hex digits): proposes the draft `/workspace/ext-drafts/<name>`. Only
/// [`PROPOSER`] may call it. The draft is resolved with the VFS's own [`Vfs::resolve`], which
/// authorizes `fs:/workspace:read` for tool call `call` (its lease counts), so a revoked read
/// blocks proposals too. It stages a proposal and never installs: only the user's answer does.
///
/// In order: the draft is snapshotted, its manifest and the store's limits checked, its tests
/// run in the sandbox (`tests`, holding no lock meanwhile), and only a passing suite is staged
/// with its card.
pub(crate) fn host_fn(vfs: Arc<Vfs>, store: Arc<ExtensionStore>, tests: Arc<ExtTests>) -> HostFn {
    json_host_fn(move |json: String| {
        let (vfs, store, tests) = (vfs.clone(), store.clone(), tests.clone());
        async move {
            let check = store.clone();
            let snap = blocking(move || read(&vfs, &check, &json)).await?;
            let report = tests.run(&snap).await.map_err(|e| match e {
                TestError::Failed(r) | TestError::ConverterFailed(r) => {
                    format!("The tests could not run, so nothing was proposed: {r}")
                }
                TestError::Unavailable(r) => {
                    format!("The tests could not run right now ({r}); propose again.")
                }
            })?;
            if !report.ok() {
                return Err(failures(&report));
            }
            let (id, card) = blocking(move || propose(&store, &snap, &report)).await?;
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

/// Host function `ext_edit {ext, call, name, replace?}` -> `{draft, version}` (plan 2d Task 7,
/// owner answer 13): copies the active installed version of extension `name`, byte for byte,
/// into the agent's draft `/workspace/ext-drafts/<name>`, so it can edit it, raise `version`
/// and propose it. Only [`PROPOSER`] may call it. The draft is resolved with [`Vfs::resolve`]
/// for writing, which authorizes `fs:/workspace:write` for tool call `call` (its lease counts),
/// as `ext_propose` does for reading. The files come from the store, verified against the pin
/// ([`ExtensionStore::verify`]), never through the VFS. Refused, in order: a built-in or
/// reserved name; no installed version; no active version (turned off); files that no longer
/// match the pin; a draft that already has files, unless `replace`. The copy is written beside
/// a sibling unique to the call (`.<name>.edit-<id>`) and renamed into place, so a failure
/// or a concurrent call leaves one complete copy (or the old draft, or nothing), never a mix.
pub(crate) fn edit_host_fn(vfs: Arc<Vfs>, store: Arc<ExtensionStore>) -> HostFn {
    json_host_fn(move |json: String| {
        let (vfs, store) = (vfs.clone(), store.clone());
        async move {
            let out = blocking(move || edit(&vfs, &store, &json)).await?;
            Ok(out.to_string())
        }
    })
}

/// [`edit_host_fn`]'s work.
fn edit(vfs: &Vfs, store: &ExtensionStore, json: &str) -> Result<Value, String> {
    let v: Value = serde_json::from_str(json)
        .map_err(|e| format!("BadHandle: bad ext_edit arguments: {e}"))?;
    let args: EditArgs = crate::host_args::parse(&v)
        .map_err(|e| format!("BadHandle: bad ext_edit arguments: {e}"))?;
    if args.ext.as_deref() != Some(PROPOSER) {
        return Err(format!("BadHandle: only {PROPOSER} edits extensions"));
    }
    let name = args.name.as_str();
    if !is_name(name) {
        return Err(
            "invalid: name: not 1-64 characters of lowercase letters, digits and hyphens".into(),
        );
    }
    if super::is_reserved_name(name) {
        return Err(format!("{name} is built into PiDroid and cannot be edited"));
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
    let Some(active) = mine.into_iter().find(|v| v.active) else {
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
fn failures(report: &TestReport) -> String {
    let n = report.passed_count + report.failed_count;
    let mut out = format!(
        "The tests failed ({} of {n}), so nothing was proposed:",
        report.failed_count
    );
    for (name, error) in report.failed.iter().take(MAX_LISTED_FAILURES) {
        out.push_str(&format!("\n- {name}: {error}"));
    }
    out
}

/// Checks the arguments, resolves and snapshots the draft, checks its manifest, and that the
/// store would stage it (not installed, room for another proposal), so a refusal does not
/// wait for the tests.
fn read(vfs: &Vfs, store: &ExtensionStore, json: &str) -> Result<Snapshot, String> {
    let v: Value = serde_json::from_str(json)
        .map_err(|e| format!("BadHandle: bad ext_propose arguments: {e}"))?;
    let args: ProposeArgs = crate::host_args::parse(&v)
        .map_err(|e| format!("BadHandle: bad ext_propose arguments: {e}"))?;
    if args.ext.as_deref() != Some(PROPOSER) {
        return Err(format!("BadHandle: only {PROPOSER} proposes extensions"));
    }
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
    Ok(snap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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

    #[test]
    fn describes_templates_like_the_card() {
        assert_eq!(
            describe(&json!({"kind": "fs", "op": "write", "path": "{args.path}"})),
            "Write files at {args.path}"
        );
        assert_eq!(
            describe(&json!({"kind": "net", "origin": "https://a.example"})),
            "Connect to https://a.example"
        );
        assert_eq!(
            describe(&json!({"kind": "net", "method": "GET", "url": "{args.url}"})),
            "Make a GET request to {args.url}"
        );
        assert_eq!(
            describe(&json!({"kind": "device", "op": "share"})),
            "Use the device action share"
        );
    }

    #[test]
    fn capability_changes_per_tool() {
        let fs = json!({"kind": "fs", "op": "read", "path": "{args.p}"});
        let net = json!({"kind": "net", "origin": "https://a.example"});
        let old = BTreeMap::from([
            ("a".to_string(), vec![fs.clone(), net.clone()]),
            ("gone".to_string(), vec![fs.clone()]),
        ]);
        let new = BTreeMap::from([("a".to_string(), vec![fs.clone()])]);
        let got: Vec<(String, Change)> = capability_changes(&old, &new)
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

    #[test]
    fn diff_is_capped_and_card_safe() {
        let old = BTreeMap::new();
        let body: String = (0..3_100).map(|i| format!("line {i}\u{202E}\n")).collect();
        let new = BTreeMap::from([("a.ts".to_string(), body.into_bytes())]);
        let (diff, more) = source_diff(&old, &new);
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
        let (diff, more) = source_diff(&old, &wide);
        let kept = diff.lines().count() - 1;
        assert_eq!(kept as u64 + more, 2_003);
        assert!(diff.len() <= MAX_DIFF_BYTES + 40, "{}", diff.len());
        assert!(diff.ends_with(&format!("… {more} more lines\n")));
        let long = BTreeMap::from([("b.ts".to_string(), "x".repeat(1_000).into_bytes())]);
        let (diff, _) = source_diff(&old, &long);
        assert!(diff
            .lines()
            .all(|l| l.chars().count() <= MAX_DIFF_LINE_CHARS));
    }
}
