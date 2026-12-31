//! The review cards of the Inbox (`crate::review`): what each kind's stored card shows, and the user's answer. The
//! kinds are extensions (`crate::ext::review`) and PiDroid's own code (`crate::jsbuild`, stored by its proposal).

use std::path::Path;
use std::sync::{Arc, PoisonError};

use crate::agent::Agent;
use crate::app::{App, AppError};
use crate::awake::AwakeHold;
use crate::datadir::{diff_cache_dir, diff_guard_dir};
use crate::ext::install::{prepare_install, stopped, Run};
use crate::ext::proposal::{clean, diffed, sides, CardRow, ProposalCard, NOT_STORED, PREVIEW_ROWS};
use crate::ext::review::{card_has_packages, rebuild, Extensions, Standing};
use crate::ext::ExtensionStore;
use crate::jsbuild::card::{CardFile, FileStatus};
use crate::jsbuild::packages::{PackagesSummary, RECENT_DAYS};
use crate::jsbuild::proposal_recovery::proposal_sides;
use crate::jsbuild::{history, InstallError, SourceCard, StagedSource};
use crate::review::diff::{self, memory_budget, Spool};
use crate::review::{self, Failure, Kind, Review, Start, State};
use crate::ui::api::types::{
    UiDiffFile, UiDiffLine, UiDiffOf, UiDiffSummary, UiReview, UiReviewLine, UiReviewSection,
};

/// The warning of an extension's card.
const TRUST_WARNING: &str =
    "Install only code you trust. PiDroid refuses a call an extension changes after you approve \
                             it, but that does not stop an extension written to deceive PiDroid.";

/// The answer for a review that is no longer the one the user saw.
const GONE: &str = "That proposal was already answered or replaced.";
pub(crate) const CHANGED: &str = "This proposal changed since you saw it. Look at it again.";

fn line(text: impl Into<String>) -> UiReviewLine {
    UiReviewLine {
        text: text.into(),
        strong: false,
        framed: false,
        mono: false,
    }
}

fn framed(text: impl Into<String>) -> UiReviewLine {
    UiReviewLine {
        framed: true,
        ..line(text)
    }
}

fn section(key: &str, title: Option<&str>, lines: Vec<UiReviewLine>) -> UiReviewSection {
    UiReviewSection {
        key: key.into(),
        title: title.map(str::to_owned),
        summary: None,
        lines,
        folded: vec![],
        folded_at: 0,
    }
}

/// The groups of lines of each entry, a gap between them, its first line strong.
fn entries<'a>(groups: impl Iterator<Item = &'a [String]>) -> Vec<UiReviewLine> {
    let mut out: Vec<UiReviewLine> = vec![];
    for group in groups {
        if !out.is_empty() {
            out.push(line(""));
        }
        out.extend(group.iter().enumerate().map(|(i, t)| UiReviewLine {
            strong: i == 0,
            ..line(t)
        }));
    }
    out
}

/// What the user can do about a review that cannot be applied.
const BLOCKED_NEXT: &str =
    "This can't be installed as it is. Ask the assistant to fix it and propose it again. The new \
                            proposal replaces this one.";

/// Why the last try failed, as the card says it; a blocked review says first what to do.
fn reason(review: &Review) -> Option<String> {
    let why = review.reason.as_ref()?;
    Some(if review.blocked {
        format!("{BLOCKED_NEXT}\n\n{why}")
    } else {
        why.clone()
    })
}

/// A size as a card says it.
fn size_text(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} kB", bytes.div_ceil(1_000)),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

/// The most lines of one kind about single packages that the card lists without a tap.
const LISTED_PACKAGES: usize = 3;

/// What the card says of the packages an extension brings: what it asks for, how much more that is, and where a
/// shared package is not the one asked for. The other packages are folded away. More than [`LISTED_PACKAGES`]
/// new or undated packages are each counted in one line that opens to them, in a section of its own.
fn packages_sections(packages: &PackagesSummary) -> Vec<UiReviewSection> {
    let mut lines: Vec<UiReviewLine> = packages.asked.iter().map(line).collect();
    // The line that stands for the other packages follows the asked ones.
    let folded_at = lines.len() as u32;
    let others = &packages.others;
    let needed = others.iter().filter(|l| !l.starts_with("− ")).count();
    if needed > 0 {
        let changed = others
            .iter()
            .filter(|l| l.starts_with("+ ") || l.starts_with("− ") || l.contains(" → "))
            .count();
        let changed = match changed {
            0 => String::new(),
            n => format!(" ({n} changed)"),
        };
        lines.push(line(format!("and {needed} more they need{changed}")));
    } else if !others.is_empty() {
        lines.push(line(format!("and {} no longer needed", others.len())));
    }
    lines.push(line("From npm."));
    let stored = packages.stored_bytes;
    match packages.to_download {
        0 => lines.push(line(format!(
            "Nothing to download: {} is already on the phone.",
            size_text(stored)
        ))),
        _ => {
            lines.push(line(match packages.unsized_count {
                0 => format!("Download size: {}.", size_text(packages.download_bytes)),
                n => {
                    let noun = if n == 1 { "package" } else { "packages" };
                    format!("Download size: not known yet for {n} {noun}.")
                }
            }));
            if stored > 0 {
                let stored = size_text(stored);
                lines.push(line(format!("Already on the phone: {stored}.")));
            }
        }
    }
    lines.extend(packages.warnings.iter().map(line));
    let mut counted = Vec::new();
    for (key, list, summary) in [
        (
            "recent",
            &packages.recent,
            format!(
                "{} of these packages were published in the last {RECENT_DAYS} days",
                packages.recent.len()
            ),
        ),
        (
            "undated",
            &packages.undated,
            format!(
                "The publish date of {} of these packages is unknown",
                packages.undated.len()
            ),
        ),
    ] {
        let listed = list.iter().map(line);
        if list.len() <= LISTED_PACKAGES {
            lines.extend(listed);
        } else {
            counted.push(UiReviewSection {
                summary: Some(summary),
                ..section(key, None, listed.collect())
            });
        }
    }
    let end = line(
        "This code runs as part of the extension, with the extension's permissions and no more.",
    );
    let end = if counted.is_empty() {
        lines.push(end);
        None
    } else {
        Some(section("packages-end", None, vec![end]))
    };
    let first = UiReviewSection {
        folded: others.iter().map(line).collect(),
        folded_at,
        ..section("packages", Some("Packages"), lines)
    };
    [first].into_iter().chain(counted).chain(end).collect()
}

/// The card of extension review `review`, whose stored card is `card`; `secrets` gives its secret entries' lines.
pub(crate) fn extension_card(
    review: &Review,
    card: ProposalCard,
    secrets: Vec<Vec<String>>,
) -> UiReview {
    // With the name turned off, the version it has is the diff's base alone.
    let title = match card.previous.as_ref().or(card.diff_base.as_ref()) {
        Some(previous) => format!("Update {} {previous} → {}?", card.name, card.version),
        None => format!("Install {} {}?", card.name, card.version),
    };
    let capabilities = if card.capabilities.is_empty() {
        vec![line("None")]
    } else {
        card.capabilities
            .iter()
            .map(|c| {
                // `+` added, `−` removed, a space when it is the same.
                let marker = match c.change.as_str() {
                    "added" => "+",
                    "removed" => "−",
                    _ => " ",
                };
                line(format!("{marker} {}: {}", c.tool, c.request))
            })
            .collect()
    };
    let mut sections = vec![];
    if card.diff_base.is_some() {
        let turns_on = if review.blocked {
            ""
        } else {
            " Installing this update turns it on."
        };
        let text = format!("{} is turned off.{turns_on}", card.name);
        let strong = UiReviewLine {
            strong: true,
            ..line(text)
        };
        sections.push(section("off", None, vec![strong]));
    }
    sections.push(section("capabilities", Some("Capabilities"), capabilities));
    if let Some(packages) = &card.packages {
        sections.extend(packages_sections(packages));
    }
    if !card.providers.is_empty() {
        let lines = entries(card.providers.iter().map(|p| p.lines.as_slice()));
        sections.push(section("providers", Some("Model providers"), lines));
    }
    if !secrets.is_empty() {
        let lines = entries(secrets.iter().map(Vec::as_slice));
        sections.push(section("secrets", Some("Secrets"), lines));
    }
    sections.push(section(
        "files",
        None,
        vec![line(format!("Files: {}", card.files.len()))],
    ));

    let mut notes = vec![];
    if !card.skills.is_empty() || !card.skill_notes.is_empty() {
        let cut: Vec<_> = card.skills.iter().filter(|k| !k.shown_in_full).collect();
        let mut lines: Vec<UiReviewLine> = card
            .skills
            .iter()
            .map(|k| framed(format!("{}: {}", k.name, k.description)))
            .collect();
        if !card.skills.is_empty() {
            lines.push(line(if cut.is_empty() {
                "Installing adds these skills. Their files are in the changes above."
            } else {
                "Installing adds these skills."
            }));
        }
        if !cut.is_empty() {
            lines.push(line(
                "These can't be shown here; review them in Settings → Skills after installing:",
            ));
            lines.extend(cut.iter().map(|k| framed(k.name.clone())));
        }
        if !card.skill_notes.is_empty() {
            lines.push(line("Left out"));
            lines.extend(card.skill_notes.iter().map(framed));
        }
        notes.push(section("skills", Some("Skills"), lines));
    }
    notes.push(section(
        "checks",
        None,
        vec![
            line(format!("Tests: {}", card.tests)),
            UiReviewLine {
                mono: true,
                ..line(format!("Digest: {}", card.digest12))
            },
        ],
    ));

    UiReview {
        id: review.id.clone(),
        card_digest: review.card_digest(),
        kind: review.kind.clone(),
        conversation_id: review.origin.conversation.clone(),
        call_id: review.origin.call_id.clone(),
        asks: "PiDroid asks".into(),
        title,
        says_label: "The extension says".into(),
        says: card.description,
        sections,
        preview: preview(card.preview),
        diff_rows: to_i64(card.diff_rows),
        diff_digest: card.diff_digest,
        diff_unreadable: to_i64(card.diff_unreadable),
        notes,
        warning: Some(TRUST_WARNING.into()),
        accept_label: "Install".into(),
        reason: reason(review),
        can_retry: review.retry,
        blocked: review.blocked,
        applying: review.state == State::Applying,
        progress: None,
        can_stop: false,
        attempt: review.attempts,
        replaced: review.replaced,
        created_ms: Some(review.created_ms),
    }
}

/// One file of an own-code card: where it comes from, as the APK has it.
fn file_line(f: &CardFile, commit: &str) -> String {
    let apk = if commit.is_empty() {
        "APK".to_owned()
    } else {
        format!("APK {commit}")
    };
    let (path, hash) = (&f.path, &f.base_hash12);
    match f.status {
        FileStatus::New if hash.is_empty() => format!("{path}: new file"),
        FileStatus::New => format!("{path}: new file (the APK has {hash})"),
        FileStatus::Deleted => format!("{path}: deleted (was {hash} in the {apk})"),
        FileStatus::Edited => format!("{path}: edited from {hash} ({apk})"),
    }
}

/// The card of own-code review `review`, whose stored card is `card`; `secrets` gives its secret entries' lines.
pub(crate) fn source_card(
    review: &Review,
    card: SourceCard,
    secrets: Vec<Vec<String>>,
) -> UiReview {
    let mut sections = vec![];
    let mut messages: Vec<UiReviewLine> = match card.unlisted_commits {
        0 => vec![],
        1 => vec![line(
            "1 earlier commit isn't listed here. The diff below compares this with the code running now.",
        )],
        n => vec![line(format!(
            "{n} earlier commits aren't listed here. The diff below compares this with the code running now."
        ))],
    };
    messages.extend(
        card.messages
            .iter()
            .map(|m| framed(format!("\u{2022} {m}"))),
    );
    let commit = format!("Commit {}", card.commit);
    sections.push(section("commit", Some(&commit), messages));
    let mut files: Vec<UiReviewLine> = card
        .files
        .iter()
        .map(|f| framed(file_line(f, &card.from_commit)))
        .collect();
    match card.outside_src {
        0 => {}
        1 => files.push(line(
            "1 other file in this commit isn't installed on the phone.",
        )),
        n => files.push(line(format!(
            "{n} other files in this commit aren't installed on the phone."
        ))),
    }
    let count = format!("Files: {}", card.files.len());
    sections.push(section("files", Some(&count), files));
    if !card.providers.is_empty() {
        let lines = entries(card.providers.iter().map(|p| p.lines.as_slice()));
        sections.push(section("providers", Some("Model providers"), lines));
    }
    if !secrets.is_empty() {
        let lines = entries(secrets.iter().map(Vec::as_slice));
        sections.push(section("secrets", Some("Secrets"), lines));
    }

    let passed = |ok: bool| if ok { "passed" } else { "failed" };
    let mut checks = vec![line(format!("Build: {}", passed(card.build_ok)))];
    checks.extend(
        card.smoke
            .iter()
            .map(|s| line(format!("{}: {}", s.name, passed(s.ok)))),
    );
    // A step's detail comes from running the agent's code.
    checks.extend(
        card.smoke
            .iter()
            .filter(|s| !s.ok && !s.detail.is_empty())
            .map(|s| framed(format!("{}: {}", s.name, s.detail))),
    );
    let all_passed = card.build_ok && card.smoke.iter().all(|s| s.ok);
    let checks = if all_passed {
        UiReviewSection {
            summary: Some(format!("Checks: all {} passed", checks.len())),
            ..section("checks", None, checks)
        }
    } else {
        section("checks", Some("Checks"), checks)
    };
    let mut notes = vec![checks];
    if card.applies_when_idle {
        notes.push(section(
            "applies",
            None,
            vec![line("Applies when the agent is idle")],
        ));
    }
    // Last, so that it is next to the answers it warns about.
    if let Some(left) = &card.leaves_out {
        let warning = if left.waiting {
            "This doesn't build on your earlier change below, which is still waiting to be checked after the update. Installing this one stops that check, and whatever of it isn't in this one is left out."
        } else {
            "This doesn't build on your installed change below. Installing this one replaces it, and whatever of it isn't in this one is lost."
        };
        let strong = UiReviewLine {
            strong: true,
            ..line(warning)
        };
        // What the assistant called that change.
        let lines = vec![strong, framed(left.description.clone())];
        notes.push(section("left-out", None, lines));
    }

    UiReview {
        id: review.id.clone(),
        card_digest: review.card_digest(),
        kind: review.kind.clone(),
        conversation_id: review.origin.conversation.clone(),
        call_id: review.origin.call_id.clone(),
        asks: "PiDroid asks".into(),
        title: "Change PiDroid itself?".into(),
        says_label: "The assistant says".into(),
        says: Some(card.description),
        sections,
        preview: preview(card.preview),
        diff_rows: to_i64(card.diff_rows),
        diff_digest: card.diff_digest,
        diff_unreadable: to_i64(card.diff_unreadable),
        notes,
        warning: None,
        accept_label: "Install".into(),
        reason: review.reason.clone(),
        can_retry: review.retry,
        blocked: review.blocked,
        applying: review.state == State::Applying,
        progress: None,
        can_stop: false,
        attempt: review.attempts,
        replaced: review.replaced,
        created_ms: Some(review.created_ms),
    }
}

fn preview(rows: Vec<CardRow>) -> Vec<UiDiffLine> {
    rows.into_iter()
        .map(|r| UiDiffLine {
            kind: r.kind,
            text: r.text,
            continued: r.continued,
        })
        .collect()
}

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The answer for a diff that is not the one the card names.
const REPLACED: &str = "This change was replaced. Go back to the card.";

/// The card of `review`, whose diff can be paged.
fn paged_card(review: &Review) -> Option<ProposalCard> {
    let card: ProposalCard = serde_json::from_str(review.card_json.as_deref()?).ok()?;
    (!card.diff_digest.is_empty()).then_some(card)
}

fn replaced() -> AppError {
    AppError::Invalid(REPLACED.into())
}

/// The spool of `card`, the card of `review`; see [`App::diff_spool`]. It may compare files.
fn card_spool(
    store: &ExtensionStore,
    review: &Review,
    card: &ProposalCard,
) -> Result<Spool, AppError> {
    let dir = store.diff_dir();
    if let Ok(spool) = Spool::at(&dir, &card.diff_digest) {
        follow(store, review, card, &spool)?;
        return Ok(spool);
    }
    store.before_diff_build();
    let built = (|| {
        let snap = store
            .staged(&review.id)
            .map_err(|e| AppError::Failed(e.to_string()))?;
        let sides = sides(store, &review.item).map_err(AppError::Failed)?;
        let (old, new) = diffed(&sides.old, &snap.files);
        Spool::open(&dir, sides.note.as_deref(), &old, &new, store.diff_bounds())
            .map_err(storage_error)
    })();
    // It may have been answered, replaced or built again meanwhile, and then what failed is beside the point.
    let stands = store
        .review(&review.id)
        .ok()
        .and_then(|r| paged_card(&r))
        .is_some_and(|c| c.diff_digest == card.diff_digest);
    let spool = match built {
        Ok(spool) if stands && spool.summary().digest == card.diff_digest => {
            follow(store, review, card, &spool)?;
            return Ok(spool);
        }
        built if stands => built?,
        built => {
            if let Ok(spool) = built {
                store.drop_spool(&spool.summary().digest);
            }
            return Err(replaced());
        }
    };
    // What the card compares with is not what is installed.
    store.drop_spool(&spool.summary().digest);
    if review.state == State::Waiting {
        rebuild(store, review).map_err(AppError::Failed)?;
    }
    Err(replaced())
}

/// Builds the card of waiting `review` again when it does not say what its diff's `spool` holds. The same two sides
/// can spool differently: a file the process died comparing is left out until it is compared again.
fn follow(
    store: &ExtensionStore,
    review: &Review,
    card: &ProposalCard,
    spool: &Spool,
) -> Result<(), AppError> {
    if review.state != State::Waiting {
        return Ok(());
    }
    let preview = spool.preview(PREVIEW_ROWS).map_err(storage_error)?;
    let summary = spool.summary();
    let same_preview = card
        .preview
        .iter()
        .map(|r| (r.kind.as_str(), &r.text, r.continued))
        .eq(preview.iter().map(|r| (r.kind, &r.text, r.continued)));
    let left_out = |root: &str| {
        let prefix = clean(&format!("{root}/"));
        spool.unreadable().any(|p| p.starts_with(&prefix))
    };
    let same_skills = card
        .skills
        .iter()
        .all(|s| s.shown_in_full != left_out(&s.root));
    if card.diff_rows == summary.rows
        && card.diff_unreadable == summary.unreadable
        && same_preview
        && same_skills
    {
        return Ok(());
    }
    rebuild(store, review).map_err(AppError::Failed)
}

fn storage_error(e: std::io::Error) -> AppError {
    log::warn!(target: "pidroid::review", "reading a diff: {e}");
    AppError::Failed(NOT_STORED.into())
}

/// The spool `digest` of own-code proposal `staged`, made again when it is gone; `None` when the installed source no
/// longer gives that diff. It may compare files.
fn own_spool(root: &Path, staged: &StagedSource, digest: &str) -> Result<Option<Spool>, AppError> {
    let dir = diff_cache_dir(root);
    if let Ok(spool) = Spool::at(&dir, digest) {
        return Ok(Some(spool));
    }
    let (old, new) = proposal_sides(root, staged).map_err(AppError::Failed)?;
    let bounds = diff::Bounds::new(memory_budget(), diff_guard_dir(root));
    let spool = Spool::open(&dir, None, &old, &new, bounds).map_err(storage_error)?;
    Ok((spool.summary().digest == digest).then_some(spool))
}

/// A review whose card no longer compares with what is installed, met while answering it.
pub(crate) struct StaleCard {
    store: Arc<ExtensionStore>,
    review: Review,
}

impl StaleCard {
    /// Builds the card again and refuses the answer. It compares files: the caller holds no agent slot.
    pub(crate) async fn refuse(self) -> Result<(), AppError> {
        tokio::task::spawn_blocking(move || rebuild(&self.store, &self.review))
            .await
            .map_err(|e| AppError::Failed(e.to_string()))?
            .map_err(AppError::Failed)?;
        Err(AppError::Invalid(CHANGED.into()))
    }
}

impl App {
    /// [`App::answer_review_in`] for own code: the answer is recorded, and the loop that waits for the agent to be
    /// idle installs the change and ends the review.
    fn answer_source_review_in(
        &self,
        agent: &Agent,
        review: &Review,
        accept: bool,
        card_digest: &str,
    ) -> Result<(), AppError> {
        if review.card_digest() != card_digest {
            return Err(AppError::Invalid(CHANGED.into()));
        }
        agent
            .answer_source_proposal(&review.id, accept)
            .map_err(|e| AppError::Invalid(e.to_string()))?;
        if !accept {
            self.deliver_review_notes();
        }
        Ok(())
    }

    /// What there is to page of the diff `of` (trusted UI only, as the two calls below).
    pub async fn diff_summary(&self, of: UiDiffOf) -> Result<UiDiffSummary, AppError> {
        let spool = self.diff_spool(&of, None).await?;
        let summary = spool.summary();
        Ok(UiDiffSummary {
            digest: summary.digest.clone(),
            chunks: to_i64(summary.chunks),
            rows: to_i64(summary.rows),
            unreadable: to_i64(summary.unreadable),
        })
    }

    /// A page of the files of diff `digest`, from number `from`; none past the end.
    pub async fn diff_files(
        &self,
        of: UiDiffOf,
        digest: String,
        from: i64,
    ) -> Result<Vec<UiDiffFile>, AppError> {
        let spool = self.diff_spool(&of, Some(&digest)).await?;
        let from = u64::try_from(from).unwrap_or(0);
        Ok(spool
            .files(from)
            .into_iter()
            .map(|f| UiDiffFile {
                shown: f.shown,
                change: f.change.into(),
                added: to_i64(f.added),
                removed: to_i64(f.removed),
                binary: f.binary,
                first_chunk: to_i64(f.first_chunk),
            })
            .collect())
    }

    /// The rows of chunk `chunk` of diff `digest`; none past the end.
    pub async fn diff_chunk(
        &self,
        of: UiDiffOf,
        digest: String,
        chunk: i64,
    ) -> Result<Vec<UiDiffLine>, AppError> {
        let spool = self.diff_spool(&of, Some(&digest)).await?;
        let Ok(chunk) = u64::try_from(chunk) else {
            return Ok(Vec::new());
        };
        Ok(spool
            .chunk(chunk)
            .map_err(storage_error)?
            .into_iter()
            .map(|r| UiDiffLine {
                kind: r.kind.into(),
                text: r.text,
                continued: r.continued,
            })
            .collect())
    }

    /// Compares again the files of diff `digest` that were left out because the process died comparing them, and brings
    /// the card that counts them up to date. A skill's review in Settings keeps the counts it was opened with.
    pub async fn retry_diff(&self, of: UiDiffOf, digest: String) -> Result<(), AppError> {
        let spool = self.diff_spool(&of, Some(&digest)).await?;
        if !spool.has_closed() {
            return Ok(());
        }
        let root = self.cfg.agent.data_dir.clone();
        tokio::task::spawn_blocking(move || {
            spool.retry(
                &crate::datadir::diff_cache_dir(&root),
                &crate::datadir::diff_guard_dir(&root),
            );
        })
        .await
        .map_err(|e| AppError::Failed(e.to_string()))?;
        match of.kind.as_str() {
            // Making the own-code diff again brings its card up to date.
            "review" if self.own_code_spool(&of.id, Some(&digest)).await?.is_some() => {}
            "review" => {
                let (store, review, _) = self.paged_review(&of.id).await?;
                if review.state == State::Waiting {
                    tokio::task::spawn_blocking(move || rebuild(&store, &review))
                        .await
                        .map_err(|e| AppError::Failed(e.to_string()))?
                        .map_err(AppError::Failed)?;
                }
            }
            "skill_proposal" => {
                let skills = self.running_skills().await?;
                tokio::task::spawn_blocking(move || skills.recompare(&of.id))
                    .await
                    .map_err(|e| AppError::Failed(e.to_string()))?;
            }
            // The other diffs have no card with counts that is kept: the screen makes them again.
            _ => {}
        }
        Ok(())
    }

    /// [`App::diff_spool`] of the own-code card `id`; `None` when no own-code card of that id waits. A diff that cannot
    /// be made again as the card names it is against code that does not run, and the card is withdrawn. A card that does
    /// not say what the diff holds (a file the process died comparing is left out until it is compared again) is brought
    /// up to date.
    async fn own_code_spool(
        &self,
        id: &str,
        digest: Option<&str>,
    ) -> Result<Option<Spool>, AppError> {
        let (mut card, staged) = {
            // Not held while files are compared.
            let slot = self.slot().await;
            let proposals = self.running(&slot)?.source_proposals();
            let found = proposals.waiting_review().filter(|r| r.id == id);
            let Some((review, staged)) = found.zip(proposals.waiting_proposal(id)) else {
                return Ok(None);
            };
            let card: SourceCard = review
                .card_json
                .as_deref()
                .and_then(|c| serde_json::from_str(c).ok())
                .ok_or_else(replaced)?;
            (card, staged)
        };
        if digest.is_some_and(|d| d != card.diff_digest) {
            return Err(replaced());
        }
        let root = self.cfg.agent.data_dir.clone();
        let named = card.diff_digest.clone();
        let made = tokio::task::spawn_blocking(move || {
            let Some(spool) = own_spool(&root, &staged, &named)? else {
                return Ok(None);
            };
            let preview = spool.preview(PREVIEW_ROWS).map_err(storage_error)?;
            Ok::<_, AppError>(Some((spool, preview)))
        })
        .await
        .map_err(|e| AppError::Failed(e.to_string()))??;
        let Some((spool, preview)) = made else {
            self.withdraw_stale_proposal().await;
            return Err(replaced());
        };
        let preview: Vec<CardRow> = preview.into_iter().map(Into::into).collect();
        let summary = spool.summary();
        if (card.diff_rows, card.diff_unreadable, &card.preview)
            != (summary.rows, summary.unreadable, &preview)
        {
            card.diff_rows = summary.rows;
            card.diff_unreadable = summary.unreadable;
            card.preview = preview;
            let slot = self.slot().await;
            self.running(&slot)?
                .source_proposals()
                .recard(card)
                .map_err(AppError::Failed)?;
        }
        Ok(Some(spool))
    }

    /// The spool of the diff the card `of` names, which has to be `digest` when given; made again when it is gone. A
    /// card that no longer matches what is installed is built again, and the call refused.
    async fn diff_spool(&self, of: &UiDiffOf, digest: Option<&str>) -> Result<Spool, AppError> {
        if of.kind == "js_version" {
            return self.version_spool(of, digest).await;
        }
        if matches!(
            of.kind.as_str(),
            "skill_proposal" | "skill_import" | "package_import"
        ) {
            return self.skill_spool(of, digest).await;
        }
        if of.kind != "review" {
            return Err(AppError::Invalid(format!("no diff of kind {}", of.kind)));
        }
        if let Some(spool) = self.own_code_spool(&of.id, digest).await? {
            return Ok(spool);
        }
        let (store, review, card) = self.paged_review(&of.id).await?;
        if digest.is_some_and(|d| d != card.diff_digest) {
            return Err(replaced());
        }
        tokio::task::spawn_blocking(move || card_spool(&store, &review, &card))
            .await
            .map_err(|e| AppError::Failed(e.to_string()))?
    }

    /// Review `id` with its store and card, when its diff can be paged.
    async fn paged_review(
        &self,
        id: &str,
    ) -> Result<(Arc<ExtensionStore>, Review, ProposalCard), AppError> {
        let found = {
            // Not held while files are compared.
            let slot = self.slot().await;
            let agent = self.running(&slot)?;
            let review = Extensions { agent }
                .reviews()
                .map_err(AppError::Failed)?
                .into_iter()
                .find(|r| r.id == id && r.state != State::Preparing)
                .ok_or_else(replaced)?;
            let card = paged_card(&review).ok_or_else(replaced)?;
            (agent.extensions().clone(), review, card)
        };
        Ok(found)
    }

    /// [`App::diff_spool`] for a skill proposal or a skill's or package's review: its diff, or a text of it.
    async fn skill_spool(&self, of: &UiDiffOf, digest: Option<&str>) -> Result<Spool, AppError> {
        let skills = self.running_skills().await?;
        let (of, digest) = (of.clone(), digest.map(str::to_owned));
        tokio::task::spawn_blocking(move || {
            let digest = digest.as_deref();
            let found = if of.path.is_some() || of.kind == "package_import" {
                skills.text_spool(&of, digest)
            } else if of.kind == "skill_proposal" {
                skills.proposal_spool(&of.id, digest)
            } else {
                skills.import_spool(&of.id, digest)
            };
            found.map_err(storage_error)?.ok_or_else(replaced)
        })
        .await
        .map_err(|e| AppError::Failed(e.to_string()))?
    }

    /// [`App::diff_spool`] for a file of a kept version of PiDroid's own code. It is read from the disk, so it needs no
    /// agent.
    async fn version_spool(&self, of: &UiDiffOf, digest: Option<&str>) -> Result<Spool, AppError> {
        let gone = || AppError::Invalid(InstallError::Gone.to_string());
        let id = of.id.parse::<u64>().map_err(|_| gone())?;
        let Some(path) = of.path.clone() else {
            return Err(AppError::Invalid("a version's diff is of one file".into()));
        };
        let root = self.cfg.agent.data_dir.clone();
        // The spool last made for `of`, so that a chunk is read without reading the source again.
        let made = self
            .version_diff
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .filter(|(o, d)| o == of && digest == Some(d.as_str()));
        let commit = of.commit.clone();
        let spool = tokio::task::spawn_blocking(move || {
            let dir = crate::datadir::diff_cache_dir(&root);
            if let Some(spool) = made.and_then(|(_, d)| Spool::at(&dir, &d).ok()) {
                return Ok(spool);
            }
            let sides = history::diff_sides(&root, id, commit.as_deref(), &path)
                .map_err(AppError::Invalid)?;
            Spool::open(
                &dir,
                sides.note,
                &sides.old,
                &sides.new,
                diff::Bounds::new(diff::memory_budget(), crate::datadir::diff_guard_dir(&root)),
            )
            .map_err(storage_error)
        })
        .await
        .map_err(|e| AppError::Failed(e.to_string()))??;
        let made = &spool.summary().digest;
        if digest.is_some_and(|d| d != made) {
            return Err(replaced());
        }
        *self
            .version_diff
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some((of.clone(), made.clone()));
        Ok(spool)
    }

    /// Answers review `id`, whose card had `card_digest` when the user saw it. `accept` moves it to applying and
    /// applies exactly its snapshot in the background: the outcome shows on the card, which leaves when it is in place
    /// and returns to waiting with the reason when it is not. Otherwise it ends and the proposing conversation is told.
    /// A review that is not waiting, or whose card is not the one the user saw or no longer stands, is
    /// [`AppError::Invalid`]. A card to build again is returned instead, for the caller to [`StaleCard::refuse`] once it
    /// holds no agent slot.
    pub(crate) fn answer_review_in(
        &self,
        slot: &Option<Agent>,
        id: &str,
        accept: bool,
        card_digest: &str,
    ) -> Result<Option<StaleCard>, AppError> {
        let agent = self.running(slot)?;
        let own_code = agent
            .source_proposals()
            .waiting_review()
            .filter(|r| r.id == id);
        // The dispatch by kind. An own-code review is not resumed by [`review::resume`] and has no [`Kind`]:
        // `crate::jsbuild`'s proposal recovery takes it back at start, and the agent's install loop carries out its yes.
        if let Some(review) = own_code {
            return self
                .answer_source_review_in(agent, &review, accept, card_digest)
                .map(|()| None);
        }
        let kind = Extensions { agent };
        let gone = || AppError::Invalid(GONE.into());
        let changed = || AppError::Invalid(CHANGED.into());
        let review = kind
            .reviews()
            .map_err(AppError::Failed)?
            .into_iter()
            .find(|r| r.id == id && r.state == State::Waiting)
            .ok_or_else(gone)?;
        if review.card_digest() != card_digest {
            return Err(changed());
        }
        if !accept {
            kind.dismiss(&review)
                .map_err(|e| AppError::Failed(e.to_string()))?;
            self.deliver_review_notes();
            return Ok(None);
        }
        match kind.stand(&review).map_err(AppError::Failed)? {
            Standing::Current => {}
            Standing::Withdraw(_) => {
                self.deliver_review_notes();
                return Err(changed());
            }
            Standing::Rebuild => {
                return Ok(Some(StaleCard {
                    store: agent.extensions().clone(),
                    review,
                }));
            }
        }
        let started = agent
            .extensions()
            .start_apply(id, card_digest)
            .map_err(|e| AppError::Failed(e.to_string()))?;
        match started {
            Start::Started => {}
            Start::Gone => return Err(gone()),
            Start::Changed => return Err(changed()),
        }
        let Some(app) = self.arc() else {
            return Ok(None);
        };
        if review.card_json.as_deref().is_some_and(card_has_packages) {
            // Listed and held while the slot is still held here, so no suspend or shutdown comes in between.
            let run = self.installs.start(id);
            let awake = self.cfg.agent.awake.hold();
            tokio::spawn(app.install(review, run, awake));
            return Ok(None);
        }
        tokio::spawn(async move {
            let slot = app.slot().await;
            // With no agent, the row stays applying, and the next start settles it.
            let Ok(agent) = app.running(&slot) else {
                return;
            };
            review::carry_out(&Extensions { agent }, &review).await;
            agent.deliver_review_notes().await;
        });
        Ok(None)
    }

    /// What the install of review `id` is doing and whether it can still be stopped; `None` when none is under way.
    pub fn install_state(&self, id: &str) -> Option<(String, bool)> {
        self.installs.state(id)
    }

    /// Stops the install of review `id` while nothing of it is placed yet; the review then waits again. Stop is not an
    /// answer: it does nothing to a review that is not being installed.
    pub fn stop_apply(&self, id: &str) {
        self.installs.stop(id);
    }

    /// Applies `review`, whose extension has packages: downloads, builds and tests holding no agent slot, then
    /// installs on the agent it started with. Without that agent the review stays applying, and the next start
    /// returns it to waiting.
    async fn install(self: Arc<Self>, review: Review, run: Run, _awake: AwakeHold) {
        let deps = {
            let slot = self.agent.read().await;
            let Some(agent) = slot.as_ref() else { return };
            agent.install_deps().await
        };
        let (store, prepared) = match deps {
            Ok(deps) => {
                let progress = |text: String| {
                    run.progress(&text);
                    deps.store.touch();
                };
                let prepared = prepare_install(&deps, &review, &progress, &run.stop).await;
                (deps.store.clone(), prepared)
            }
            Err(e) => {
                let slot = self.agent.read().await;
                let Some(agent) = slot.as_ref() else { return };
                let failure = Failure {
                    reason: e.to_string(),
                    retry: true,
                };
                drop(run);
                review::failed(&Extensions { agent }, &review, &failure);
                return;
            }
        };
        let slot = self.agent.read().await;
        let Some(agent) = slot
            .as_ref()
            .filter(|a| Arc::ptr_eq(a.extensions(), &store))
        else {
            return;
        };
        let kind = Extensions { agent };
        let applied = match prepared {
            Ok(built) if run.commit() => {
                store.touch();
                kind.apply_built(&review, Some(built)).await
            }
            prepared => {
                let failure = prepared.err().unwrap_or_else(stopped);
                Err(Failure {
                    reason: kind.still_on(&review.item, failure.reason),
                    ..failure
                })
            }
        };
        drop(run);
        if let Err(failure) = applied {
            review::failed(&kind, &review, &failure);
        }
        agent.deliver_review_notes().await;
    }

    /// Delivers the waiting notes to their conversations in the background.
    pub(crate) fn deliver_review_notes(&self) {
        let Some(app) = self.arc() else { return };
        tokio::spawn(async move {
            // Never `slot()`: background work does not reopen a suspended agent. The notes are stored, and the next
            // start delivers them.
            if let Some(agent) = app.agent.read().await.as_ref() {
                agent.deliver_review_notes().await;
            }
        });
    }

    /// After a start: settles the reviews as `left` by the last process, once the installed versions were re-tested.
    /// A start whose agent closed first leaves them to the next one.
    pub(crate) fn resume_reviews(self: &Arc<Self>, agent: &Agent, mut left: Vec<Review>) {
        // One being installed by this process is not left over.
        left.retain(|r| !self.installs.contains(&r.id));
        let app = self.clone();
        let mut retested = agent.retests_done();
        let store = Arc::downgrade(agent.extensions());
        tokio::spawn(async move {
            // An error: the pass was aborted.
            if retested.changed().await.is_err() {
                return;
            }
            let slot = app.agent.read().await;
            let Some(agent) = slot
                .as_ref()
                .filter(|a| std::ptr::eq(Arc::as_ptr(a.extensions()), store.as_ptr()))
            else {
                return;
            };
            let kind = Extensions { agent };
            review::resume(&kind, left).await;
            kind.settle();
            agent.deliver_review_notes().await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jsbuild::card::LeftOut;
    use crate::jsbuild::SmokeStep;
    use crate::review::Origin;

    fn file(path: &str, hash: &str, status: FileStatus) -> CardFile {
        CardFile {
            path: path.into(),
            bytes: 1,
            base_hash12: hash.into(),
            status,
        }
    }

    fn proposed() -> SourceCard {
        SourceCard {
            id: "s1".into(),
            description: "Greets by name".into(),
            files: vec![
                file("src/host.ts", "0123456789ab", FileStatus::Edited),
                file("src/extra.ts", "", FileStatus::New),
                file("src/back.ts", "1111", FileStatus::New),
                file("src/old.ts", "ba98", FileStatus::Deleted),
            ],
            preview: vec![CardRow {
                kind: "added".into(),
                text: "+hi".into(),
                continued: false,
            }],
            diff_rows: 90,
            diff_digest: "abc".into(),
            diff_unreadable: 3,
            build_ok: true,
            smoke: vec![
                SmokeStep {
                    name: "boot".into(),
                    ok: true,
                    detail: "quiet".into(),
                },
                SmokeStep {
                    name: "tools".into(),
                    ok: false,
                    detail: "boom".into(),
                },
            ],
            applies_when_idle: true,
            providers: vec![],
            secrets: vec![],
            from_commit: "fedcba987654".into(),
            commit: "0a1b2c3d4e5f".into(),
            messages: vec!["Greet".into()],
            unlisted_commits: 0,
            outside_src: 3,
            leaves_out: Some(LeftOut {
                description: "Louder beeps".into(),
                waiting: false,
            }),
            created_ms: Some(9),
        }
    }

    fn waiting() -> Review {
        Review {
            id: "s1".into(),
            kind: "source".into(),
            item: "source".into(),
            state: State::Waiting,
            version: "c".into(),
            digest: "d".into(),
            card_json: Some("{}".into()),
            base: "b -".into(),
            stamp: String::new(),
            reason: None,
            retry: false,
            blocked: false,
            replaced: true,
            attempts: 0,
            origin: Origin {
                conversation: Some("2".into()),
                call_id: Some("toolu_1".into()),
            },
            created_ms: 5,
        }
    }

    #[test]
    fn passed_checks_are_one_line_and_unlisted_commits_are_counted() {
        let mut card = proposed();
        card.smoke[1].ok = true;
        card.unlisted_commits = 5;
        let ui = source_card(&waiting(), card.clone(), vec![]);
        let checks = &ui.notes[0];
        assert_eq!(
            (checks.summary.as_deref(), checks.title.as_deref()),
            (Some("Checks: all 3 passed"), None)
        );
        let names: Vec<_> = checks.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(names, ["Build: passed", "boot: passed", "tools: passed"]);
        let commit = ui.sections.iter().find(|s| s.key == "commit").unwrap();
        assert_eq!(
            commit.lines[0].text,
            "5 earlier commits aren't listed here. The diff below compares this with the code running now."
        );
        assert!(!commit.lines[0].framed);
        card.unlisted_commits = 1;
        let ui = source_card(&waiting(), card, vec![]);
        let commit = ui.sections.iter().find(|s| s.key == "commit").unwrap();
        assert_eq!(
            commit.lines[0].text,
            "1 earlier commit isn't listed here. The diff below compares this with the code running now."
        );
    }

    #[test]
    fn a_source_card_says_everything_about_the_change() {
        let review = waiting();
        let secrets = vec![vec!["Adds a secret".into()]];
        let ui = source_card(&review, proposed(), secrets);
        assert_eq!(
            (ui.kind.as_str(), ui.asks.as_str(), ui.title.as_str()),
            ("source", "PiDroid asks", "Change PiDroid itself?")
        );
        assert_eq!(
            (ui.says_label.as_str(), ui.says.as_deref()),
            ("The assistant says", Some("Greets by name"))
        );
        assert_eq!(ui.accept_label, "Install");
        assert_eq!(ui.card_digest, review.card_digest());
        assert_eq!(ui.call_id.as_deref(), Some("toolu_1"));
        assert_eq!((ui.replaced, ui.created_ms), (true, Some(5)));
        assert_eq!(ui.warning, None);
        assert_eq!(ui.preview[0].text, "+hi");
        assert_eq!(
            (ui.diff_rows, ui.diff_digest.as_str(), ui.diff_unreadable),
            (90, "abc", 3)
        );
        let text = |sections: &[UiReviewSection]| {
            sections
                .iter()
                .flat_map(|s| {
                    s.title.iter().cloned().chain(s.lines.iter().map(|l| {
                        let mark = if l.framed {
                            "| "
                        } else if l.strong {
                            "* "
                        } else {
                            ""
                        };
                        format!("{mark}{}", l.text)
                    }))
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            text(&ui.sections),
            [
                "Commit 0a1b2c3d4e5f",
                "| \u{2022} Greet",
                "Files: 4",
                "| src/host.ts: edited from 0123456789ab (APK fedcba987654)",
                "| src/extra.ts: new file",
                "| src/back.ts: new file (the APK has 1111)",
                "| src/old.ts: deleted (was ba98 in the APK fedcba987654)",
                "3 other files in this commit aren't installed on the phone.",
                "Secrets",
                "* Adds a secret",
            ]
        );
        // A failed check shows at once.
        assert!(ui.notes.iter().all(|s| s.summary.is_none()));
        assert_eq!(
            text(&ui.notes),
            [
                "Checks",
                "Build: passed",
                "boot: passed",
                "tools: failed",
                "| tools: boom",
                "Applies when the agent is idle",
                "* This doesn't build on your installed change below. Installing this one replaces it, and whatever of it isn't in this one is lost.",
                "| Louder beeps",
            ]
        );
    }
}

#[cfg(test)]
mod packages_tests {
    use super::*;

    fn strings(of: &[&str]) -> Vec<String> {
        of.iter().map(|s| (*s).to_owned()).collect()
    }

    fn texts(lines: &[UiReviewLine]) -> Vec<&str> {
        lines.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn the_packages_section_says_what_the_user_needs_and_folds_the_rest() {
        let section = &packages_sections(&PackagesSummary {
            asked: strings(&["+ extra 1.0.0", "lib 1.0.0 → 2.0.0", "same 1.0.0"]),
            others: strings(&["+ a 1.0.0", "b 1.0.0", "− c 1.0.0"]),
            stored_bytes: 1_234_567,
            to_download: 2,
            warnings: strings(&["Made for x ^2, PiDroid has 1.0.0."]),
            unsized_count: 2,
            ..Default::default()
        })[0];
        assert_eq!(section.title.as_deref(), Some("Packages"));
        assert_eq!(
            texts(&section.lines),
            [
                "+ extra 1.0.0",
                "lib 1.0.0 → 2.0.0",
                "same 1.0.0",
                "and 2 more they need (2 changed)",
                "From npm.",
                "Download size: not known yet for 2 packages.",
                "Already on the phone: 1.2 MB.",
                "Made for x ^2, PiDroid has 1.0.0.",
                "This code runs as part of the extension, with the extension's permissions and no more.",
            ]
        );
        assert_eq!(
            texts(&section.folded),
            ["+ a 1.0.0", "b 1.0.0", "− c 1.0.0"]
        );
        assert_eq!(section.folded_at, 3);
    }

    #[test]
    fn packages_that_only_go_away_are_stood_for_by_a_line() {
        let section = &packages_sections(&PackagesSummary {
            asked: strings(&["lib 1.0.0"]),
            others: strings(&["− c 1.0.0"]),
            ..Default::default()
        })[0];
        assert_eq!(texts(&section.lines)[1], "and 1 no longer needed");
        assert_eq!(section.folded_at, 1);
    }

    #[test]
    fn a_download_that_is_sized_says_how_large() {
        let section = &packages_sections(&PackagesSummary {
            asked: strings(&["lib 1.0.0"]),
            to_download: 3,
            download_bytes: 1_234_567,
            ..Default::default()
        })[0];
        assert_eq!(texts(&section.lines)[2], "Download size: 1.2 MB.");
    }

    #[test]
    fn packages_already_on_the_phone_are_sized() {
        let section = &packages_sections(&PackagesSummary {
            asked: strings(&["lib 1.0.0"]),
            stored_bytes: 1_500,
            ..Default::default()
        })[0];
        assert_eq!(
            texts(&section.lines),
            [
                "lib 1.0.0",
                "From npm.",
                "Nothing to download: 2 kB is already on the phone.",
                "This code runs as part of the extension, with the extension's permissions and no more.",
            ]
        );
        assert!(section.folded.is_empty());
    }

    #[test]
    fn many_new_or_undated_packages_fold_into_one_line_each() {
        let lines = |n: usize, what: &str| -> Vec<String> {
            (0..n).map(|i| format!("p{i} {what}")).collect()
        };
        let card = |n| {
            packages_sections(&PackagesSummary {
                asked: strings(&["lib 1.0.0"]),
                recent: lines(n, "new"),
                undated: lines(n, "undated"),
                ..Default::default()
            })
        };
        let few = card(3);
        assert_eq!(few.len(), 1);
        let shown = texts(&few[0].lines);
        for line in lines(3, "new").iter().chain(&lines(3, "undated")) {
            assert!(shown.contains(&line.as_str()), "{line}: {shown:?}");
        }

        let many = card(4);
        let keys: Vec<&str> = many.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys, ["packages", "recent", "undated", "packages-end"]);
        assert!(!texts(&many[0].lines).contains(&"p0 new"));
        assert_eq!(
            many[1].summary.as_deref(),
            Some("4 of these packages were published in the last 7 days")
        );
        assert_eq!(texts(&many[1].lines), lines(4, "new"));
        assert_eq!(
            many[2].summary.as_deref(),
            Some("The publish date of 4 of these packages is unknown")
        );
        assert_eq!(texts(&many[2].lines), lines(4, "undated"));
        // What the card says of all of them stays last.
        assert_eq!(
            texts(&many[3].lines),
            ["This code runs as part of the extension, with the extension's permissions and no more."]
        );
    }
}
