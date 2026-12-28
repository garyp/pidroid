//! The approval card of a proposed source change, built in Rust from a staged proposal and the
//! candidate report that passed. It is the source-change twin of the extension install card
//! ([`crate::ext::proposal::ProposalCard`]): the user sees the files, a diff of each against the source they run now,
//! the smoke results and when it applies, and answers Install or Reject. The core builds every field; the agent's
//! description, paths and the sandbox's smoke text are untrusted, so each has card-unsafe characters replaced and a
//! length cap, and the UI shows them as plain text.
//!
//! The diff is cut by the extension card's own constants and routine ([`diff_detail`]), against the effective source:
//! a commit that would silently revert an approved edit shows as a diff the user can see. There is no
//! fingerprint on this card (spec decision 5).

use pidroid_bundle::Tree;

use super::candidate::{CandidateReport, SmokeStep};
use super::derived::Derived;
use super::overlay::hex_sha256;
use super::proposal::StagedSource;
use crate::ext::proposal::{
    clean, diff_detail, provider_entries, Change, ProviderCardEntry, MAX_DESCRIPTION_CHARS,
};
use crate::ext::secrets::{secret_entries, ExtSecretDecl, SecretCardEntry};
use std::collections::BTreeMap;

/// Longest file path on the card, in characters.
pub const MAX_PATH_CHARS: usize = 200;
/// Longest smoke detail on the card, in characters.
pub const MAX_SMOKE_DETAIL_CHARS: usize = 200;
/// The base's commit as the card shows it, in characters.
pub const COMMIT_CHARS: usize = 12;
/// Longest commit message line on the card, in characters.
pub const MAX_MESSAGE_CHARS: usize = 200;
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

/// What a diff line is, for colouring.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DiffKind {
    /// `--- a/path` and `+++ b/path`.
    Header,
    /// `@@ -1,3 +1,4 @@`.
    Hunk,
    Context,
    Added,
    Removed,
}

impl DiffKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Header => "header",
            Self::Hunk => "hunk",
            Self::Context => "context",
            Self::Added => "added",
            Self::Removed => "removed",
        }
    }
}

/// One line of the diff, without its trailing newline.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub text: String,
}

/// The card of a proposed source change. `policy.db` keeps it (`source_proposals.card_json`), so a field added here
/// needs `#[serde(default)]` to read a released build's row.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SourceCard {
    /// For `answer_source_proposal`: random, and new for every proposal.
    pub id: String,
    /// The agent's words, at most [`MAX_DESCRIPTION_CHARS`] characters.
    pub description: String,
    /// Every file that differs from the current source, in path order.
    pub files: Vec<CardFile>,
    /// A unified diff of each, against the current source (the effective tree), cut by the extension card's rules.
    pub diff: Vec<DiffLine>,
    /// Diff lines the user does not see whole: left out past the line or byte cap, plus shown lines cut at the
    /// character cap. Install then needs a second tap.
    pub truncated: u64,
    /// The candidate built (always true: a card is only built for a passed report).
    pub build_ok: bool,
    /// The smoke steps, in order, details cleaned and cut.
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
    /// The first lines of the commit messages since the shipped commit, oldest first, each cleaned and cut
    /// ([`MAX_MESSAGE_CHARS`]).
    pub messages: Vec<String>,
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

fn id() -> Result<String, String> {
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
                path: cut_chars(p, MAX_PATH_CHARS),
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
    let pick = |m: &BTreeMap<String, Vec<u8>>| -> BTreeMap<String, Vec<u8>> {
        changed
            .iter()
            .filter_map(|p| m.get(*p).map(|b| ((*p).clone(), b.clone())))
            .collect()
    };
    let shown = diff_detail(&pick(&old), &pick(&new));
    let mut lines: Vec<&str> = shown.text.lines().collect();
    if shown.more > 0 {
        // diff_detail's own `… N more lines` ends its text; `truncated` says it.
        lines.pop();
    }
    let diff = diff_lines(&lines);
    Ok(SourceCard {
        leaves_out: None,
        created_ms: Some(crate::policy::now_ms()),
        id: id()?,
        description: cut_chars(staged.description.trim(), MAX_DESCRIPTION_CHARS),
        files,
        diff,
        truncated: shown.more + shown.cut_lines,
        build_ok: report.build.is_ok(),
        smoke: report
            .smoke
            .iter()
            .map(|s| SmokeStep {
                name: s.name.clone(),
                ok: s.ok,
                detail: cut_chars(&s.detail, MAX_SMOKE_DETAIL_CHARS),
            })
            .collect(),
        applies_when_idle: true,
        providers: provider_changes(report.derived.as_ref()),
        secrets: secret_changes(report.derived.as_ref()),
        from_commit: cut_chars(commit, COMMIT_CHARS),
        commit: cut_chars(&staged.proposed.commit, COMMIT_CHARS),
        messages: staged
            .proposed
            .messages
            .iter()
            .map(|m| cut_chars(m, MAX_MESSAGE_CHARS))
            .collect(),
        outside_src: staged.proposed.outside_src as u64,
    })
}

/// Each line of a unified diff with its kind. A line of the source can start like a file header
/// (`-- a/x` removed reads `--- a/x`), so a header is told by where it stands: the `---`,
/// `+++`, `@@` run that starts a file.
fn diff_lines(lines: &[&str]) -> Vec<DiffLine> {
    let starts = |i: usize, prefix: &str| lines.get(i).is_some_and(|l| l.starts_with(prefix));
    let mut in_hunk = false;
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            if starts(i, "--- a/") && starts(i + 1, "+++ b/") && starts(i + 2, "@@") {
                in_hunk = false;
            }
            let kind = if l.starts_with("@@") {
                in_hunk = true;
                DiffKind::Hunk
            } else if !in_hunk {
                if l.starts_with("---") || l.starts_with("+++") {
                    DiffKind::Header
                } else {
                    DiffKind::Context
                }
            } else if l.starts_with('+') {
                DiffKind::Added
            } else if l.starts_with('-') {
                DiffKind::Removed
            } else {
                DiffKind::Context
            };
            DiffLine {
                kind,
                text: l.to_string(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_lines_that_look_like_a_header_keep_their_kind() {
        let kinds: Vec<DiffKind> = diff_lines(&[
            "--- a/x.ts",
            "+++ b/x.ts",
            "@@ -1,2 +1,2 @@",
            "--- a/x",
            "+++ b/x",
            "+++n;",
            "--x;",
        ])
        .into_iter()
        .map(|l| l.kind)
        .collect();
        use DiffKind::*;
        assert_eq!(
            kinds,
            [Header, Header, Hunk, Removed, Added, Added, Removed]
        );
    }
    use crate::jsbuild::overlay::{Overlay, OverlayEntry};
    use crate::jsbuild::proposal::ProposedCommit;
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

    #[test]
    fn card_diff_cuts_like_the_extension_card() {
        let b = base();
        let big: String = (0..5_000).map(|i| format!("line {i}\n")).collect();
        let s = staged(overlay(vec![edited(&b, "src/a.ts", &big)]), "big");
        let c = card(&s, &b, &b, &passed(&s), "0123456789abcdef").unwrap();
        assert!(c.truncated > 0, "{}", c.truncated);
        assert!(c.diff.len() <= crate::ext::proposal::MAX_DIFF_LINES);
        assert!(c
            .diff
            .iter()
            .all(|l| l.kind != DiffKind::Context || l.text.len() < 400));
        // A line past the character cap is cut and counted, though no line is left out.
        let long = format!(
            "{}\n",
            "x".repeat(crate::ext::proposal::MAX_DIFF_LINE_CHARS + 50)
        );
        let s = staged(overlay(vec![edited(&b, "src/a.ts", &long)]), "long");
        let c = card(&s, &b, &b, &passed(&s), "c").unwrap();
        assert_eq!(c.truncated, 1);
        // A small change is cut nowhere.
        let s = staged(
            overlay(vec![edited(&b, "src/a.ts", "a1\nchanged\n")]),
            "small",
        );
        let c = card(&s, &b, &b, &passed(&s), "c").unwrap();
        assert_eq!(c.truncated, 0);
        assert!(c
            .diff
            .iter()
            .any(|l| l.kind == DiffKind::Added && l.text == "+changed"));
        assert!(c
            .diff
            .iter()
            .any(|l| l.kind == DiffKind::Removed && l.text == "-a2"));
        assert!(c.diff.iter().any(|l| l.kind == DiffKind::Header));
        assert!(c.diff.iter().any(|l| l.kind == DiffKind::Hunk));
    }

    #[test]
    fn card_never_built_for_a_failed_candidate() {
        let b = base();
        let s = staged(overlay(vec![edited(&b, "src/a.ts", "x\n")]), "d");
        let failed = CandidateReport::for_test(&s, false, vec![]);
        assert!(card(&s, &b, &b, &failed, "c").is_err());
        // Nor for another proposal's report.
        let other = staged(overlay(vec![edited(&b, "src/b.ts", "y\n")]), "d");
        assert!(card(&s, &b, &b, &passed(&other), "c").is_err());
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
        let c = card(&s, &b, &b, &passed(&s), "0123456789abcdefXYZ").unwrap();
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
        let c = card(&s, &b, &b, &passed(&s), "c").unwrap();
        assert_eq!(c.files.len(), 1);
        assert_eq!(c.files[0].status, FileStatus::Deleted);
        assert_eq!(c.files[0].bytes, 0);
        assert_eq!(c.files[0].base_hash12, hex_sha256(b"b\n")[..12]);
        assert!(c
            .diff
            .iter()
            .any(|l| l.kind == DiffKind::Removed && l.text == "-b"));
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
        let c = card(&s, &eff, &b, &passed(&s), "c").unwrap();
        assert_eq!(c.files.len(), 1, "{:?}", c.files);
        assert_eq!(c.files[0].path, "src/a.ts");
        assert!(c
            .diff
            .iter()
            .any(|l| l.kind == DiffKind::Removed && l.text == "-approved"));
        assert!(c
            .diff
            .iter()
            .any(|l| l.kind == DiffKind::Added && l.text == "+a1"));
    }

    #[test]
    fn card_text_from_the_agent_is_cleaned_and_capped() {
        let b = base();
        let desc = format!("see\u{202e} this {}", "d".repeat(400));
        let s = staged(overlay(vec![edited(&b, "src/a.ts", "x\n")]), &desc);
        let c = card(&s, &b, &b, &passed(&s), "c").unwrap();
        assert_eq!(c.description.chars().count(), MAX_DESCRIPTION_CHARS);
        assert!(c.description.starts_with("see\u{FFFD} this"));
    }
}
