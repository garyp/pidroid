//! The approval card of a proposed source change, built in Rust from a staged proposal and the
//! candidate report that passed. It is the source-change twin of the extension install card
//! ([`crate::ext::proposal::ProposalCard`]): the user sees the files, a diff of each against the source they run now,
//! the smoke results and when it applies, and answers Install or Reject. The core builds every field; the agent's
//! description, paths and the sandbox's smoke text are untrusted, so each has card-unsafe characters replaced and a
//! length cap, and the UI shows them as plain text.
//!
//! The diff is the extension card's ([`card_diff`]: a preview, and the whole in a spool), against the effective source:
//! a commit that would silently revert an approved edit shows as a diff the user can see. There is no
//! fingerprint on this card (spec decision 5).

use pidroid_bundle::Tree;

use super::candidate::{CandidateReport, SmokeStep};
use super::derived::Derived;
use super::overlay::hex_sha256;
use super::proposal::StagedSource;
use crate::datadir::{diff_cache_dir, diff_guard_dir};
use crate::ext::proposal::{
    card_diff, clean, provider_entries, CardRow, Change, ProviderCardEntry, MAX_DESCRIPTION_CHARS,
};
use crate::ext::secrets::{secret_entries, ExtSecretDecl, SecretCardEntry};
use crate::review::diff;
use std::collections::BTreeMap;
use std::path::Path;

/// The base's commit as the card shows it, in characters.
pub const COMMIT_CHARS: usize = 12;
/// A file's hash as the card shows it, in hex digits.
pub const HASH_CHARS: usize = 12;

/// What the card says about a file, against the source the user runs now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FileStatus {
    Edited,
    New,
    Deleted,
}

impl FileStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Edited => "edited",
            Self::New => "new",
            Self::Deleted => "deleted",
        }
    }
}

/// One file the change touches.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CardFile {
    /// The tree path (`src/host.ts`), cleaned and cut.
    pub path: String,
    /// Its size after the change (0 when deleted).
    pub bytes: u64,
    /// The first 12 hex digits of the SHA-256 of the file in the APK's base; empty when the base has no such file.
    pub base_hash12: String,
    pub status: FileStatus,
}

/// The card of a proposed source change. `policy.db` keeps it (`reviews.card_json`, [`super::proposal_store`]), so a field added here
/// needs `#[serde(default)]` to read a released build's row.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SourceCard {
    /// [`StagedSource::id`], which an answer names.
    pub id: String,
    /// The agent's words, at most [`MAX_DESCRIPTION_CHARS`] characters.
    pub description: String,
    /// Every file that differs from the current source, in path order.
    pub files: Vec<CardFile>,
    /// The first rows of the diff of each against the current source (the effective tree), as the extension card's
    /// ([`crate::ext::proposal::PREVIEW_ROWS`]).
    pub preview: Vec<CardRow>,
    /// The rows of the whole diff.
    pub diff_rows: u64,
    /// Names the whole diff ([`crate::review::diff`]).
    pub diff_digest: String,
    /// The files whose change the diff cannot show. Install then needs a second tap.
    pub diff_unreadable: u64,
    /// The candidate built (always true: a card is only built for a passed report).
    pub build_ok: bool,
    /// The smoke steps, in order, details cleaned ([`super::candidate`] bounds them, marking a cut).
    pub smoke: Vec<SmokeStep>,
    /// Always true: an installed change applies once the agent is idle.
    pub applies_when_idle: bool,
    /// The built-in model providers the change adds, changes or drops, in built-in then id order (the
    /// install card's provider entries; a declaration the change leaves alone is not listed).
    pub providers: Vec<ProviderCardEntry>,
    /// The secrets the change adds, changes or drops in the built-ins' declarations.
    #[serde(default)]
    pub secrets: Vec<SecretCardEntry>,
    /// The shipped commit the change is against (the APK's), at most [`COMMIT_CHARS`] characters.
    pub from_commit: String,
    /// The proposed commit, at most [`COMMIT_CHARS`] characters.
    pub commit: String,
    /// The first lines of the commit messages since the shipped commit, oldest first, each cleaned: the newest
    /// [`super::proposal::MAX_MESSAGES`].
    pub messages: Vec<String>,
    /// How many earlier commits `messages` does not list.
    #[serde(default)]
    pub unlisted_commits: u64,
    /// How many files outside `runtime-js/src`, anywhere in the repository, the commit changes. They are not installed.
    pub outside_src: u64,
    /// An earlier change of the user's that this one is not built on, so that installing it loses it.
    #[serde(default)]
    pub leaves_out: Option<LeftOut>,
    /// When the card was built, in Unix milliseconds; `None` in a stored card that has none.
    #[serde(default)]
    pub created_ms: Option<i64>,
}

/// The change of the user's that a proposed one leaves out ([`SourceCard::leaves_out`]).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LeftOut {
    /// What the agent said that change was for, as its own card showed it.
    pub description: String,
    /// It is not running: it waits to be checked against an updated PiDroid ([`super::reconcile::check_waiting`]).
    pub waiting: bool,
}

/// The secret entries of the candidate's built-in declarations against the running build's, by name over all the
/// built-ins: a secret one of them drops while another still declares it is not dropped.
fn secret_changes(candidate: Option<&Derived>) -> Vec<SecretCardEntry> {
    let Some(new) = candidate else {
        return Vec::new();
    };
    let by_name = |d: &Derived| -> Vec<ExtSecretDecl> {
        d.secrets
            .values()
            .flatten()
            .map(|s| (s.name.clone(), s.clone()))
            .collect::<BTreeMap<_, _>>()
            .into_values()
            .collect()
    };
    secret_entries(
        &by_name(&super::derived::current()),
        Some(RUNNING_CODE),
        &by_name(new),
    )
    .into_iter()
    .filter(|e| e.change != Change::Same)
    .collect()
}

/// What the running code calls itself in a provider entry's `Changed from …` line.
const RUNNING_CODE: &str = "the code running now";

/// The provider entries of the candidate's built-in declarations against the running build's.
fn provider_changes(candidate: Option<&Derived>) -> Vec<ProviderCardEntry> {
    let Some(new) = candidate else {
        return Vec::new();
    };
    let old = super::derived::current();
    let mut names: Vec<&String> = old.providers.keys().chain(new.providers.keys()).collect();
    names.sort();
    names.dedup();
    let none = Vec::new();
    names
        .into_iter()
        .flat_map(|n| {
            provider_entries(
                old.providers.get(n).unwrap_or(&none),
                Some(RUNNING_CODE),
                new.providers.get(n).unwrap_or(&none),
            )
        })
        .filter(|e| e.change != Change::Same)
        .collect()
}

pub(crate) fn cut_chars(s: &str, max: usize) -> String {
    clean(&s.chars().take(max).collect::<String>())
}

/// [`cut_chars`], saying so when something was left out.
pub(crate) fn marked_cut(s: &str, max: usize) -> String {
    let mut out = cut_chars(s, max);
    if s.chars().nth(max).is_some() {
        out.push_str(" [\u{2026}]");
    }
    out
}

pub(crate) fn new_id() -> Result<String, String> {
    let mut raw = [0u8; 8];
    getrandom::fill(&mut raw).map_err(|e| format!("random: {e}"))?;
    Ok(crate::ext::store::hex(&raw))
}

/// The `src/` files of `t`.
fn src_files(t: &Tree) -> BTreeMap<String, Vec<u8>> {
    t.files
        .iter()
        .filter(|(p, _)| p.starts_with("src/"))
        .map(|(p, b)| (p.clone(), b.clone()))
        .collect()
}

/// The card of `staged`, whose candidate `report` passed, against `effective` (the source the user runs now: the base
/// with the active overlay) and `base` (the APK's base tree, which the overlay applies to). `commit` is the shipped
/// commit the change is against. `Err`, for the core's log and never a card, when the report did not pass or is not of `staged`.
pub fn card(
    staged: &StagedSource,
    effective: &Tree,
    base: &Tree,
    report: &CandidateReport,
    commit: &str,
    root: &Path,
) -> Result<SourceCard, String> {
    if !report.passed {
        return Err("a card is only built for a candidate that passed".into());
    }
    if report.digest != staged.proposed.digest
        || report.based_on != staged.based_on
        || report.base_commit != staged.base_commit
    {
        return Err("the candidate report is not of this proposal".into());
    }
    let candidate = staged
        .proposed
        .overlay
        .apply(base)
        .map_err(|e| format!("the edits do not apply to the base: {e}"))?;
    let (old, new) = (src_files(effective), src_files(&candidate));
    // Only what differs: a carried-over edit the candidate leaves alone is not part of this answer.
    let mut paths: Vec<&String> = old.keys().chain(new.keys()).collect();
    paths.sort();
    paths.dedup();
    let changed: Vec<&String> = paths
        .into_iter()
        .filter(|p| old.get(*p) != new.get(*p))
        .collect();
    let files = changed
        .iter()
        .map(|p| {
            let status = match (old.get(*p), new.get(*p)) {
                (_, None) => FileStatus::Deleted,
                (None, Some(_)) => FileStatus::New,
                _ => FileStatus::Edited,
            };
            CardFile {
                path: clean(p),
                bytes: new.get(*p).map_or(0, |b| b.len() as u64),
                base_hash12: base
                    .files
                    .get(*p)
                    .map(|b| hex_sha256(b).chars().take(HASH_CHARS).collect())
                    .unwrap_or_default(),
                status,
            }
        })
        .collect();
    let (before, after) = diff_sides(effective, &candidate);
    let bounds = diff::Bounds::new(diff::memory_budget(), diff_guard_dir(root));
    let shown = card_diff(&diff_cache_dir(root), bounds, None, &before, &after);
    Ok(SourceCard {
        leaves_out: None,
        created_ms: Some(crate::policy::now_ms()),
        id: staged.id.clone(),
        description: cut_chars(staged.description.trim(), MAX_DESCRIPTION_CHARS),
        files,
        preview: shown.preview,
        diff_rows: shown.rows,
        diff_digest: shown.digest,
        diff_unreadable: shown.unreadable.len() as u64,
        build_ok: report.build.is_ok(),
        smoke: report
            .smoke
            .iter()
            .map(|s| SmokeStep {
                name: s.name.clone(),
                ok: s.ok,
                detail: clean(&s.detail),
            })
            .collect(),
        applies_when_idle: true,
        providers: provider_changes(report.derived.as_ref()),
        secrets: secret_changes(report.derived.as_ref()),
        from_commit: cut_chars(commit, COMMIT_CHARS),
        commit: cut_chars(&staged.proposed.commit, COMMIT_CHARS),
        messages: staged.proposed.messages.iter().map(|m| clean(m)).collect(),
        unlisted_commits: staged.proposed.unlisted_commits as u64,
        outside_src: staged.proposed.outside_src as u64,
    })
}

/// The two sides of the diff of `candidate` against `effective`: the files under `src/` that differ.
pub(crate) fn diff_sides(effective: &Tree, candidate: &Tree) -> (diff::Files, diff::Files) {
    let (old, new) = (src_files(effective), src_files(candidate));
    let pick = |from: &diff::Files, other: &diff::Files| {
        from.iter()
            .filter(|(p, b)| other.get(*p) != Some(b))
            .map(|(p, b)| (p.clone(), b.clone()))
            .collect()
    };
    (pick(&old, &new), pick(&new, &old))
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::jsbuild::overlay::{Overlay, OverlayEntry};
    use crate::jsbuild::proposal::ProposedCommit;
    use crate::review::diff::{Row, Spool};
    use std::sync::Arc;

    fn tree(files: &[(&str, &str)]) -> Tree {
        Tree {
            files: files
                .iter()
                .map(|(p, b)| (p.to_string(), b.as_bytes().to_vec()))
                .collect(),
        }
    }

    fn base() -> Tree {
        tree(&[
            ("src/a.ts", "a1\na2\n"),
            ("src/b.ts", "b\n"),
            ("build-config.json", "{}"),
        ])
    }

    fn staged(overlay: Overlay, description: &str) -> StagedSource {
        StagedSource {
            id: new_id().unwrap(),
            origin: Default::default(),
            description: description.into(),
            proposed: Arc::new(ProposedCommit::for_test(overlay)),
            based_on: None,
            base_commit: "0123456789abcdef".into(),
        }
    }

    fn edited(base: &Tree, path: &str, text: &str) -> (String, OverlayEntry) {
        (
            path.to_string(),
            OverlayEntry::Edited {
                bytes: text.as_bytes().to_vec(),
                base_hash: hex_sha256(&base.files[path]),
            },
        )
    }

    fn overlay(entries: Vec<(String, OverlayEntry)>) -> Overlay {
        Overlay {
            files: entries.into_iter().collect(),
        }
    }

    fn passed(s: &StagedSource) -> CandidateReport {
        CandidateReport::for_test(
            s,
            true,
            vec![SmokeStep {
                name: "boot".into(),
                ok: true,
                detail: "ok\u{202e}".into(),
            }],
        )
    }

    /// The card of `s` against `effective`, and every row of its diff.
    fn built(s: &StagedSource, effective: &Tree, base: &Tree) -> (SourceCard, Vec<Row>) {
        let dir = tempfile::tempdir().unwrap();
        let c = card(s, effective, base, &passed(s), "c", dir.path()).unwrap();
        let spool = Spool::at(&diff_cache_dir(dir.path()), &c.diff_digest).unwrap();
        let rows = (0..spool.summary().chunks)
            .flat_map(|n| spool.chunk(n).unwrap())
            .collect();
        (c, rows)
    }

    fn has(rows: &[Row], kind: &str, text: &str) -> bool {
        rows.iter().any(|r| r.kind == kind && r.text == text)
    }

    #[test]
    fn a_long_diff_is_previewed_on_the_card_and_whole_in_the_spool() {
        let b = base();
        let big: String = (0..5_000).map(|i| format!("line {i}\n")).collect();
        let s = staged(overlay(vec![edited(&b, "src/a.ts", &big)]), "big");
        let (c, rows) = built(&s, &b, &b);
        assert_eq!(c.preview.len(), crate::ext::proposal::PREVIEW_ROWS);
        assert!(c.diff_rows > 5_000, "{}", c.diff_rows);
        assert_eq!(c.diff_rows, rows.len() as u64);
        assert_eq!(c.diff_unreadable, 0);
        assert!(has(&rows, "added", "+line 4999"));
        assert!(has(&rows, "removed", "-a2"));
        assert!(rows.iter().any(|r| r.kind == "header"));
        assert!(rows.iter().any(|r| r.kind == "hunk"));
    }

    #[test]
    fn card_never_built_for_a_failed_candidate() {
        let b = base();
        let s = staged(overlay(vec![edited(&b, "src/a.ts", "x\n")]), "d");
        let failed = CandidateReport::for_test(&s, false, vec![]);
        assert!(card(&s, &b, &b, &failed, "c", Path::new("unused")).is_err());
        // Nor for another proposal's report.
        let other = staged(overlay(vec![edited(&b, "src/b.ts", "y\n")]), "d");
        assert!(card(&s, &b, &b, &passed(&other), "c", Path::new("unused")).is_err());
    }

    #[test]
    fn card_cuts_no_path_detail_or_message() {
        let b = base();
        let path = format!("src/{}.ts", "p".repeat(300));
        let mut o = Overlay::default();
        o.files.insert(
            path.clone(),
            OverlayEntry::New {
                bytes: b"n\n".to_vec(),
            },
        );
        let mut s = staged(o, "long");
        let message = format!("{} [\u{2026}]", "m".repeat(200));
        let proposed = Arc::make_mut(&mut s.proposed);
        proposed.messages = vec![message.clone()];
        proposed.unlisted_commits = 7;
        let detail = "s".repeat(400);
        let report = CandidateReport::for_test(
            &s,
            true,
            vec![SmokeStep {
                name: "boot".into(),
                ok: true,
                detail: detail.clone(),
            }],
        );
        let dir = tempfile::tempdir().unwrap();
        let c = card(&s, &b, &b, &report, "c", dir.path()).unwrap();
        assert_eq!(c.files[0].path, path);
        assert_eq!(c.smoke[0].detail, detail);
        assert_eq!(c.messages, [message]);
        assert_eq!(c.unlisted_commits, 7);
    }

    #[test]
    fn card_lists_a_new_builtin_provider() {
        use crate::ext::{ExtOrigin, ExtProviderDecl};
        // The running build's facts, which hold its built-ins' providers in a test-hooks build.
        let mut candidate = (*crate::jsbuild::derived::current()).clone();
        assert!(provider_changes(Some(&candidate)).is_empty());
        candidate.providers.insert(
            "zz-card-test".into(),
            vec![ExtProviderDecl {
                tool_origins: vec![],
                id: "ext-zz-card-test".into(),
                name: "Zed".into(),
                key_hint: None,
                key: None,
                origins: vec![ExtOrigin {
                    origin: "https://zed.example".into(),
                    path_prefix: None,
                    methods: None,
                    local_network: false,
                }],
            }],
        );
        let got = provider_changes(Some(&candidate));
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[0].lines,
            [
                "Adds a model provider: Zed",
                "It can reach without asking: zed.example."
            ]
        );
        assert!(provider_changes(None).is_empty());
    }

    #[test]
    fn card_lists_base_hash_per_file() {
        let b = base();
        let mut o = overlay(vec![edited(&b, "src/a.ts", "new a\n")]);
        o.files.insert(
            "src/new.ts".into(),
            OverlayEntry::New {
                bytes: b"n\n".to_vec(),
            },
        );
        let s = staged(o, "two");
        let dir = tempfile::tempdir().unwrap();
        let c = card(&s, &b, &b, &passed(&s), "0123456789abcdefXYZ", dir.path()).unwrap();
        assert_eq!(c.from_commit, "0123456789ab");
        assert!(c.applies_when_idle && c.build_ok);
        let a = &c.files[0];
        assert_eq!(
            (a.path.as_str(), a.status),
            ("src/a.ts", FileStatus::Edited)
        );
        assert_eq!(a.base_hash12, hex_sha256(&b.files["src/a.ts"])[..12]);
        assert_eq!(a.bytes, 6);
        let n = &c.files[1];
        assert_eq!((n.path.as_str(), n.status), ("src/new.ts", FileStatus::New));
        assert_eq!(n.base_hash12, "");
        // Smoke text is cleaned.
        assert_eq!(c.smoke[0].detail, "ok\u{FFFD}");
    }

    #[test]
    fn card_for_a_deleted_file() {
        let b = base();
        let s = staged(
            overlay(vec![(
                "src/b.ts".into(),
                OverlayEntry::Deleted {
                    base_hash: hex_sha256(&b.files["src/b.ts"]),
                },
            )]),
            "drop b",
        );
        let (c, rows) = built(&s, &b, &b);
        assert_eq!(c.files.len(), 1);
        assert_eq!(c.files[0].status, FileStatus::Deleted);
        assert_eq!(c.files[0].bytes, 0);
        assert_eq!(c.files[0].base_hash12, hex_sha256(b"b\n")[..12]);
        assert!(has(&rows, "removed", "-b"));
    }

    /// The overlay is whole: a commit made without an approved edit would revert it. The card diffs against what the
    /// user runs now, so the revert shows, and a carried-over edit the candidate keeps does not.
    #[test]
    fn card_diffs_against_the_effective_source() {
        let b = base();
        // The user runs a.ts edited ("approved") and b.ts edited ("kept").
        let mut eff = b.clone();
        eff.files.insert("src/a.ts".into(), b"approved\n".to_vec());
        eff.files.insert("src/b.ts".into(), b"kept\n".to_vec());
        // The candidate keeps b.ts, and the commit puts a.ts back to the base's text: no overlay entry for it.
        let s = staged(overlay(vec![edited(&b, "src/b.ts", "kept\n")]), "stale");
        let (c, rows) = built(&s, &eff, &b);
        assert_eq!(c.files.len(), 1, "{:?}", c.files);
        assert_eq!(c.files[0].path, "src/a.ts");
        assert!(has(&rows, "removed", "-approved"));
        assert!(has(&rows, "added", "+a1"));
    }

    #[test]
    fn card_text_from_the_agent_is_cleaned_and_capped() {
        let b = base();
        let desc = format!("see\u{202e} this {}", "d".repeat(400));
        let s = staged(overlay(vec![edited(&b, "src/a.ts", "x\n")]), &desc);
        let (c, _) = built(&s, &b, &b);
        assert_eq!(c.description.chars().count(), MAX_DESCRIPTION_CHARS);
        assert!(c.description.starts_with("see\u{FFFD} this"));
    }
}
