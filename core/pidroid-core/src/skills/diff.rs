//! The paged diffs of a skill: a proposal's card and a fetched skill's review hold the start of the diff against the
//! installed files, and the diff screen reads all of it from a spool (`review::diff`)
//! (`docs/superpowers/specs/2026-12-29-diffs-of-any-length.md` 4.3). Everything here reads files and may compare
//! them: call it on a blocking thread.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

use super::{lock, read_with, Skills, Snapshot, StagedReview, LOG, SKILL_RULES};
use crate::ext::proposal::{card_diff, CardDiff};
use crate::review::diff::{self, Files, Spool};
use crate::ui::api::types::UiDiffLine;

/// What a proposal compares: the installed files (and what to say of them), and the proposed ones.
struct Proposal {
    name: String,
    snapshot: Snapshot,
    /// The installed files are compared with; `false`: every proposed file shows as new.
    compares: bool,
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

impl Skills {
    /// Where the spools are, and the memory that comparing files may take.
    fn diff_place(&self) -> (PathBuf, u64) {
        match self.extensions.get() {
            Some(store) => (store.diff_dir(), store.diff_memory()),
            // Skills with no extension store: the VFS is a directory of the data directory.
            None => (
                crate::datadir::diff_cache_dir(
                    self.vfs_root.parent().unwrap_or(&self.vfs_root),
                ),
                diff::memory_budget(),
            ),
        }
    }

    /// Removes the spool named `digest`, if it names one. A diff screen that asks for it again is refused, its
    /// proposal or review being gone.
    pub(super) fn remove_spool(&self, digest: &str) {
        diff::remove(&self.diff_place().0, digest);
    }

    /// The diff of the files `new` of skill `name` against the installed ones (`compares`), or of the new ones whole.
    pub(super) fn proposal_card_diff(
        &self,
        name: &str,
        compares: bool,
        new: &Snapshot,
    ) -> CardDiff {
        // One that cannot be read shows as gone.
        let (old, note) = match compares.then(|| self.installed(name)) {
            Some(Some(files)) => (files, None),
            Some(None) => (
                BTreeMap::new(),
                Some(format!(
                    "(Your skill {name} could not be read, so every file shows as new.)"
                )),
            ),
            None => (BTreeMap::new(), None),
        };
        let (dir, memory) = self.diff_place();
        card_diff(&dir, memory, note.as_deref(), &old, &new.files)
    }

    /// The diff of a fetched skill that replaces `name`: against the installed files, or a line saying they cannot be
    /// read.
    pub(super) fn import_card_diff(&self, name: &str, new: &Snapshot) -> CardDiff {
        let (dir, memory) = self.diff_place();
        match self.installed(name) {
            Some(old) => card_diff(&dir, memory, None, &old, &new.files),
            None => {
                let note = format!(
                    "(Your skill {name} could not be read, so it cannot be compared: Turn on replaces it.)"
                );
                card_diff(&dir, memory, Some(&note), &Files::new(), &Files::new())
            }
        }
    }

    /// The files of the installed skill `name`; `None` if they cannot be read.
    fn installed(&self, name: &str) -> Option<Files> {
        match read_with(&self.user_root().join(name), &SKILL_RULES) {
            Ok(s) => Some(s.files),
            Err(e) => {
                log::warn!(target: LOG, "comparing {name}: {}", self.vfs_text(&e.to_string()));
                None
            }
        }
    }

    /// Compares proposal `id` with what is installed and puts the diff on its card, which is listed from then on.
    pub(super) fn compare_proposal(&self, id: &str, compares: bool) {
        let Some(proposal) = self.proposal(id, compares) else {
            return;
        };
        let card =
            self.proposal_card_diff(&proposal.name, proposal.compares, &proposal.snapshot);
        self.put_on_card(id, &card);
    }

    /// Proposal `id`, compared with the installed files if `compares` and it replaces them.
    fn proposal(&self, id: &str, compares: bool) -> Option<Proposal> {
        let list = lock(&self.proposals);
        let (view, staged) = list.iter().find(|(p, _)| p.id == id)?;
        Some(Proposal {
            name: view.name.clone(),
            snapshot: staged.snapshot.clone()?,
            compares: compares && staged.replaces,
        })
    }

    fn put_on_card(&self, id: &str, card: &CardDiff) {
        let mut list = lock(&self.proposals);
        let Some((view, _)) = list.iter_mut().find(|(p, _)| p.id == id) else {
            // Answered or replaced while it was compared.
            drop(list);
            self.remove_spool(&card.digest);
            return;
        };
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
        let shown = lock(&self.proposals)
            .iter()
            .find(|(p, _)| p.id == id)
            .map(|(p, _)| p.diff_digest.clone())
            .filter(|d| !d.is_empty());
        let Some(shown) = shown.filter(|s| digest.is_none_or(|d| d == s)) else {
            return Ok(None);
        };
        let dir = self.diff_place().0;
        if let Ok(spool) = Spool::at(&dir, &shown) {
            return Ok(Some(spool));
        }
        // As `attach_proposals` does: a skill already written would compare equal to itself.
        let Some(mut proposal) = self.proposal(id, true) else {
            return Ok(None);
        };
        let written = read_with(&self.user_root().join(&proposal.name), &SKILL_RULES)
            .is_ok_and(|s| s.digest() == proposal.snapshot.digest());
        proposal.compares &= !written;
        let card =
            self.proposal_card_diff(&proposal.name, proposal.compares, &proposal.snapshot);
        if card.digest != shown {
            self.put_on_card(id, &card);
            return Ok(None);
        }
        Spool::at(&dir, &shown).map(Some)
    }

    /// The spool of the diff that the staged review `id` shows, as [`Skills::proposal_spool`]. `None` when the review
    /// is gone or the installed files are not the ones it compared with.
    pub(crate) fn import_spool(
        &self,
        id: &str,
        digest: Option<&str>,
    ) -> io::Result<Option<Spool>> {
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
        let card = self.import_card_diff(name, &snapshot);
        if card.digest != shown {
            self.remove_spool(&card.digest);
            return Ok(None);
        }
        Spool::at(&dir, &shown).map(Some)
    }

    /// Removes the spool of a staged review that ends.
    pub(super) fn drop_review_spool(&self, review: &StagedReview) {
        if let StagedReview::Skill(s) = review {
            if let Some(digest) = &s.diff {
                self.remove_spool(digest);
            }
        }
    }
}
