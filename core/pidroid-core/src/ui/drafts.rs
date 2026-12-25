//! What each conversation's composer holds and has not sent: text, staged files, a skill and a prompt template, kept in
//! `policy.db` (`composer_drafts`), which the runtime cannot reach, so a draft outlives the process. Backups hold none
//! (`crate::export`).

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension as _};

use crate::app::{App, AppError, McpKeys};
use crate::policy::{PolicyError, PolicyStore};
use crate::ui::api::types::{UiDraft, UiDraftAttachment};
use crate::ui::attachments::{check_attachments, MAX_ATTACHMENTS};
use crate::ui::conversation::visible_conversation_id;

/// Removes every draft; a restore takes none from an archive.
pub(crate) const DELETE_ALL: &str = "DELETE FROM composer_drafts";

/// Removes the drafts from a `policy.db` snapshot, leaving none of their bytes in free pages: a backup holds none.
pub(crate) fn leave_out(db: &Path) -> rusqlite::Result<()> {
    let c = Connection::open(db)?;
    c.execute_batch(&format!("PRAGMA secure_delete = ON; {DELETE_ALL}; VACUUM;"))?;
    c.close().map_err(|(_, e)| e)
}

fn check(conversation: &str) -> Result<(), AppError> {
    if visible_conversation_id(conversation) {
        Ok(())
    } else {
        Err(AppError::Invalid("not a conversation".into()))
    }
}

/// Stores `draft` as `conversation`'s; an empty one removes the row.
fn save(policy: &PolicyStore, conversation: &str, draft: &UiDraft) -> Result<(), PolicyError> {
    let attachments = serde_json::to_string(&draft.attachments)
        .map_err(|e| PolicyError::Corrupt(e.to_string()))?;
    policy.with_tx(|tx| {
        if *draft == UiDraft::default() {
            tx.execute(
                "DELETE FROM composer_drafts WHERE conversation = ?1",
                [conversation],
            )?;
        } else {
            tx.execute(
                "INSERT OR REPLACE INTO composer_drafts(conversation, text, attachments_json, skill, template, \
                 template_hint) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    conversation,
                    draft.text,
                    attachments,
                    draft.skill,
                    draft.template,
                    draft.template_hint
                ],
            )?;
        }
        Ok(())
    })
}

/// `conversation`'s stored draft. An attachment list that cannot be read is empty.
fn load(policy: &PolicyStore, conversation: &str) -> Result<Option<UiDraft>, PolicyError> {
    policy.with_tx(|tx| {
        Ok(tx
            .query_row(
                "SELECT text, attachments_json, skill, template, template_hint FROM composer_drafts \
                 WHERE conversation = ?1",
                [conversation],
                |r| {
                    let attachments: String = r.get(1)?;
                    Ok(UiDraft {
                        text: r.get(0)?,
                        attachments: serde_json::from_str::<Vec<UiDraftAttachment>>(&attachments)
                            .unwrap_or_default(),
                        skill: r.get(2)?,
                        template: r.get(3)?,
                        template_hint: r.get(4)?,
                    })
                },
            )
            .optional()?)
    })
}

/// Drops the attachments a send from `conversation` would refuse (a file that is gone, or not this conversation's).
fn drop_unusable(vfs_root: &Path, conversation: &str, draft: &mut UiDraft) {
    draft.attachments.retain(|a| {
        check_attachments(vfs_root, conversation, std::slice::from_ref(&a.vfs_path)).is_ok()
    });
    draft.attachments.truncate(MAX_ATTACHMENTS);
}

impl App {
    /// Conversation `conversation`'s draft as last stored, without the attachments that are gone; `None` when it has
    /// none. Needs no running agent.
    pub async fn composer_draft(&self, conversation: &str) -> Result<Option<UiDraft>, AppError> {
        check(conversation)?;
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        let mut draft = load(keys.policy(), conversation)?;
        if let Some(draft) = draft.as_mut() {
            drop_unusable(&self.vfs_root(), conversation, draft);
        }
        Ok(draft.filter(|d| *d != UiDraft::default()))
    }

    /// Replaces conversation `conversation`'s stored draft with `draft`. Needs no running agent.
    pub async fn set_composer_draft(
        &self,
        conversation: &str,
        draft: UiDraft,
    ) -> Result<(), AppError> {
        check(conversation)?;
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        Ok(save(keys.policy(), conversation, &draft)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `attachments_json` is a stored format: a row written by an earlier build must keep loading, so a change to
    /// [`UiDraftAttachment`] that fails here needs a serde default or a migration.
    #[test]
    fn a_row_as_stored_still_loads() {
        let dir = tempfile::tempdir().unwrap();
        let policy = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
        let attachments =
            r#"[{"name":"a.txt","vfsPath":"/inbox/attachments/2/s/a.txt","mime":"text/plain"}]"#;
        policy
            .with_tx(|tx| {
                tx.execute(
                    "INSERT INTO composer_drafts(conversation, text, attachments_json, skill, template, \
                     template_hint) VALUES ('2', 'hi', ?1, 'review', 'fix', '<file>')",
                    [attachments],
                )?;
                Ok(())
            })
            .unwrap();
        let loaded = load(&policy, "2").unwrap().expect("the stored row loads");
        assert_eq!(loaded.text, "hi");
        assert_eq!(
            loaded.attachments,
            [UiDraftAttachment {
                name: "a.txt".into(),
                vfs_path: "/inbox/attachments/2/s/a.txt".into(),
                mime: "text/plain".into(),
            }]
        );
        assert_eq!(loaded.skill.as_deref(), Some("review"));
        assert_eq!(loaded.template.as_deref(), Some("fix"));
        assert_eq!(loaded.template_hint.as_deref(), Some("<file>"));
    }
}
