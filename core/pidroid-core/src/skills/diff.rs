//! The paged diffs of a skill: a proposal's card and a fetched skill's review hold the start of the diff against the
//! installed files, and the diff screen reads all of it from a spool (`review::diff`)
//! (`docs/superpowers/specs/2026-12-29-diffs-of-any-length.md` 4.3). Everything here reads files and may compare
//! them: call it on a blocking thread.

use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;

use super::{lock, plain_text, read_with, Skills, Snapshot, StagedReview, LOG, SKILL_RULES};
use crate::ext::proposal::{card_diff, unshown, CardDiff, PREVIEW_ROWS};
use crate::review::diff::{self, Bounds, Files, Spool};
use crate::ui::api::types::{UiDiffLine, UiDiffOf, UiSkillProposal};

/// What a proposal compares with the installed files.
struct Proposal {
    name: String,
    snapshot: Snapshot,
}

/// What is installed under a skill's name.
#[derive(Default)]
pub(super) struct Installed {
    pub there: bool,
    /// Its files; `None` when there are none or they cannot be read.
    snapshot: Option<Snapshot>,
}

impl Installed {
    pub fn digest(&self) -> Option<[u8; 32]> {
        self.snapshot.as_ref().map(Snapshot::digest)
    }
}

/// The files of `new` that the diff of a proposal shows. With no skill installed, `SKILL.md` is not one of them: the
/// card's preview holds it, with all of it behind **Show all**, and a diff would only repeat it with every line added.
fn compared(installed: &Installed, new: &Files) -> Files {
    let mut files = new.clone();
    if !installed.there {
        files.remove("SKILL.md");
    }
    files
}

pub(super) fn preview(card: &CardDiff) -> Vec<UiDiffLine> {
    card.preview
        .iter()
        .map(|r| UiDiffLine {
            kind: r.kind.clone(),
            text: r.text.clone(),
            continued: r.continued,
        })
        .collect()
}

pub(super) fn count(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// Whether the card `view` says what `spool` holds.
fn says(view: &UiSkillProposal, spool: &Spool) -> io::Result<bool> {
    let summary = spool.summary();
    let preview = spool.preview(PREVIEW_ROWS)?;
    Ok(view.diff_rows == count(summary.rows)
        && view.diff_unreadable == count(summary.unreadable)
        && view
            .preview
            .iter()
            .map(|r| (r.kind.as_str(), &r.text, r.continued))
            .eq(preview.iter().map(|r| (r.kind, &r.text, r.continued))))
}

impl Skills {
    /// Where the spools are, and what bounds comparing files.
    fn diff_place(&self) -> (PathBuf, Bounds) {
        match self.extensions.get() {
            Some(store) => (store.diff_dir(), store.diff_bounds()),
            // Skills with no extension store: the VFS is a directory of the data directory.
            None => {
                let root = self.vfs_root.parent().unwrap_or(&self.vfs_root);
                (
                    crate::datadir::diff_cache_dir(root),
                    Bounds::new(diff::memory_budget(), crate::datadir::diff_guard_dir(root)),
                )
            }
        }
    }

    /// Removes the spool named `digest`, if it names one. A diff screen that asks for it again is refused, its
    /// proposal or review being gone.
    pub(super) fn remove_spool(&self, digest: &str) {
        diff::remove(&self.diff_place().0, digest);
    }

    /// The diff of the files `new` of skill `name` against the `installed` ones (`compares`), or of the new ones
    /// whole ([`compared`]).
    pub(super) fn proposal_card_diff(
        &self,
        name: &str,
        installed: &Installed,
        compares: bool,
        new: &Snapshot,
    ) -> CardDiff {
        let none = Files::new();
        // One that cannot be read shows as gone.
        let (old, note) = match &installed.snapshot {
            _ if !(compares && installed.there) => (&none, None),
            Some(files) => (&files.files, None),
            None => (
                &none,
                Some(format!(
                    "(Your skill {name} could not be read, so every file shows as new.)"
                )),
            ),
        };
        let (dir, bounds) = self.diff_place();
        let new = compared(installed, &new.files);
        card_diff(&dir, bounds, note.as_deref(), old, &new)
    }

    /// The diff of a fetched skill that replaces `name`: against the installed files `old`, or a line saying they
    /// cannot be read (`None`).
    pub(super) fn import_card_diff(
        &self,
        name: &str,
        old: Option<&Files>,
        new: &Snapshot,
    ) -> CardDiff {
        let (dir, bounds) = self.diff_place();
        match old {
            Some(old) => card_diff(&dir, bounds, None, old, &new.files),
            None => {
                let note = format!(
                    "(Your skill {name} could not be read, so it cannot be compared: Turn on replaces it.)"
                );
                card_diff(&dir, bounds, Some(&note), &Files::new(), &Files::new())
            }
        }
    }

    /// What is installed under `name`, from one read.
    pub(super) fn installed(&self, name: &str) -> Installed {
        let path = self.user_root().join(name);
        if std::fs::symlink_metadata(&path).is_err() {
            return Installed::default();
        }
        let snapshot = read_with(&path, &SKILL_RULES)
            .map_err(|e| {
                log::warn!(target: LOG, "comparing {name}: {}", self.vfs_text(&e.to_string()));
            })
            .ok();
        Installed {
            there: true,
            snapshot,
        }
    }

    /// [`Skills::compare_proposal`] for each. One whose comparison panics is listed with a card that says its diff
    /// cannot be shown.
    pub(super) fn compare_all(&self, proposals: Vec<(String, bool)>) {
        for (id, compares) in proposals {
            let compared = catch_unwind(AssertUnwindSafe(|| self.compare_proposal(&id, compares)));
            if compared.is_err() {
                log::error!(target: LOG, "comparing a skill proposal panicked");
                self.put_unshown_on_card(&id);
            }
        }
    }

    /// Compares waiting proposal `id` again and puts the outcome on its card.
    pub(crate) fn recompare(&self, id: &str) {
        let Some(proposal) = self.proposal(id) else {
            return;
        };
        // As in `attach_proposals`: a skill already written would compare equal to itself.
        let compares = self.installed(&proposal.name).digest() != Some(proposal.snapshot.digest());
        self.compare_all(vec![(id.to_owned(), compares)]);
    }

    fn put_unshown_on_card(&self, id: &str) {
        let Some(proposal) = self.proposal(id) else {
            return;
        };
        let installed =
            catch_unwind(AssertUnwindSafe(|| self.installed(&proposal.name))).unwrap_or_default();
        let new = compared(&installed, &proposal.snapshot.files);
        let card = unshown(None, &Files::new(), &new);
        self.put_on_card(id, &card, &installed);
    }

    /// Compares proposal `id` with what is installed, if `compares`, and puts the diff on its card, which is listed
    /// from then on.
    fn compare_proposal(&self, id: &str, compares: bool) {
        let Some(proposal) = self.proposal(id) else {
            return;
        };
        #[cfg(test)]
        if lock(&self.compare_panics).as_ref() == Some(&proposal.name) {
            panic!("comparing {} (test)", proposal.name);
        }
        let installed = self.installed(&proposal.name);
        let card =
            self.proposal_card_diff(&proposal.name, &installed, compares, &proposal.snapshot);
        self.put_on_card(id, &card, &installed);
    }

    /// The name and files of proposal `id`.
    fn proposal(&self, id: &str) -> Option<Proposal> {
        let list = lock(&self.proposals);
        let (view, staged) = list.iter().find(|(p, _)| p.id == id)?;
        Some(Proposal {
            name: view.name.clone(),
            snapshot: staged.snapshot.clone()?,
        })
    }

    /// Puts `card`, made when `installed` was there, on proposal `id`.
    pub(super) fn put_on_card(&self, id: &str, card: &CardDiff, installed: &Installed) {
        let mut list = lock(&self.proposals);
        let Some((view, staged)) = list.iter_mut().find(|(p, _)| p.id == id) else {
            // Answered or replaced while it was compared.
            drop(list);
            self.remove_spool(&card.digest);
            return;
        };
        if view.diff_digest != card.digest {
            self.remove_spool(&view.diff_digest);
        }
        staged.replaces = installed.there;
        staged.base = installed.digest();
        view.replaces = installed.there;
        view.preview = preview(card);
        view.diff_rows = count(card.rows);
        view.diff_digest.clone_from(&card.digest);
        view.diff_unreadable = count(card.unreadable.len() as u64);
        drop(list);
        self.proposal_changes.send_modify(|n| *n += 1);
    }

    /// The spool of the diff that proposal `id` shows, which has to be `digest` when given; made again when it is
    /// gone. `None` when it is not that diff any more: the proposal is gone, or the installed files changed, and then
    /// the card gets the diff against them.
    pub(crate) fn proposal_spool(
        &self,
        id: &str,
        digest: Option<&str>,
    ) -> io::Result<Option<Spool>> {
        let view = lock(&self.proposals)
            .iter()
            .find(|(p, _)| p.id == id)
            .map(|(p, _)| p.clone())
            .filter(|p| !p.diff_digest.is_empty());
        let Some(view) = view.filter(|v| digest.is_none_or(|d| d == v.diff_digest)) else {
            return Ok(None);
        };
        let shown = view.diff_digest.clone();
        let dir = self.diff_place().0;
        // The same two sides can spool differently: a file the process died comparing is left out until it is compared
        // again. A spool that is not what the card says goes the way of a missing one.
        if let Ok(spool) = Spool::at(&dir, &shown) {
            if says(&view, &spool)? {
                return Ok(Some(spool));
            }
        }
        let Some(proposal) = self.proposal(id) else {
            return Ok(None);
        };
        let installed = self.installed(&proposal.name);
        // As `attach_proposals` does: a skill already written would compare equal to itself.
        let compares = installed.digest() != Some(proposal.snapshot.digest());
        let card =
            self.proposal_card_diff(&proposal.name, &installed, compares, &proposal.snapshot);
        if card.digest != shown {
            self.put_on_card(id, &card, &installed);
            return Ok(None);
        }
        let spool = Spool::at(&dir, &shown)?;
        if !says(&view, &spool)? {
            self.put_on_card(id, &card, &installed);
        }
        Ok(Some(spool))
    }

    /// The spool of the diff that the staged review `id` shows, as [`Skills::proposal_spool`]. `None` when the review
    /// is gone or the installed files are not the ones it compared with.
    pub(crate) fn import_spool(&self, id: &str, digest: Option<&str>) -> io::Result<Option<Spool>> {
        let staged = lock(&self.staged)
            .iter()
            .find_map(|(i, review)| match review {
                StagedReview::Skill(s) if i == id => {
                    let shown = s.diff.clone()?;
                    Some((shown, s.key.clone(), s.snapshot.clone()?))
                }
                _ => None,
            });
        let Some((shown, key, snapshot)) = staged else {
            return Ok(None);
        };
        if digest.is_some_and(|d| d != shown) {
            return Ok(None);
        }
        let dir = self.diff_place().0;
        if let Ok(spool) = Spool::at(&dir, &shown) {
            return Ok(Some(spool));
        }
        let super::SkillKey::User(name) = &key else {
            return Ok(None);
        };
        let installed = self.installed(name).snapshot;
        let card = self.import_card_diff(name, installed.as_ref().map(|s| &s.files), &snapshot);
        if card.digest != shown {
            self.remove_spool(&card.digest);
            return Ok(None);
        }
        Spool::at(&dir, &shown).map(Some)
    }

    /// The spool of the text `of` names ([`UiDiffOf::path`]) of a waiting proposal or a staged review, which has to
    /// be `digest` when given. `None` when that text is not there any more.
    pub(crate) fn text_spool(
        &self,
        of: &UiDiffOf,
        digest: Option<&str>,
    ) -> io::Result<Option<Spool>> {
        let Some(text) = self.shown_text(of) else {
            return Ok(None);
        };
        if digest.is_some_and(|d| d != diff::text_digest(&text)) {
            return Ok(None);
        }
        Spool::open_text(&self.diff_place().0, &text).map(Some)
    }

    fn shown_text(&self, of: &UiDiffOf) -> Option<String> {
        let path = of.path.as_deref()?;
        if of.kind == "skill_proposal" {
            let list = lock(&self.proposals);
            let (_, staged) = list.iter().find(|(p, _)| p.id == of.id)?;
            return (path == "SKILL.md")
                .then(|| staged.skill_md().map(plain_text))
                .flatten();
        }
        let list = lock(&self.staged);
        let (_, review) = list.iter().find(|(i, _)| *i == of.id)?;
        match review {
            StagedReview::Skill(s) if of.kind == "skill_import" && path == "SKILL.md" => {
                s.skill_md().map(plain_text)
            }
            StagedReview::Package(p) if of.kind == "package_import" => {
                if let Some(name) = path.strip_prefix("skills/") {
                    let (_, snapshot, _) = p.skills.iter().find(|(n, _, _)| n == name)?;
                    snapshot.files.get("SKILL.md").map(|b| plain_text(b))
                } else {
                    let name = path.strip_prefix("prompts/")?;
                    let (_, text) = p.prompts.iter().find(|(n, _)| n == name)?;
                    Some(plain_text(text.as_bytes()))
                }
            }
            _ => None,
        }
    }

    /// Removes the spools of a staged review that ends.
    pub(super) fn drop_review_spool(&self, review: &StagedReview) {
        for digest in spools_of(review) {
            self.remove_spool(&digest);
        }
    }
}

/// Every spool that may have been made for `review`.
pub(super) fn spools_of(review: &StagedReview) -> Vec<String> {
    let text = |bytes: &[u8]| diff::text_digest(&plain_text(bytes));
    match review {
        StagedReview::Skill(s) => (s.diff.clone().into_iter())
            .chain(s.skill_md().map(text))
            .collect(),
        StagedReview::Package(p) => (p.skills.iter())
            .filter_map(|(_, snapshot, _)| snapshot.files.get("SKILL.md"))
            .map(|b| text(b))
            .chain(p.prompts.iter().map(|(_, t)| text(t.as_bytes())))
            .collect(),
    }
}

#[cfg(test)]
mod tests;
