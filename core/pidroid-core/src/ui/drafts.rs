//! What each conversation's composer holds and has not sent: text, staged files, a skill and a prompt template, kept in
//! `policy.db` (`composer_drafts`), which the runtime cannot reach, so a draft outlives the process. Backups hold none
//! (`crate::export`).

use std::path::Path;
use std::sync::Arc;

use rusqlite::{params, Connection, OptionalExtension as _};

use crate::agent::AgentError;
use crate::app::{App, AppError, McpKeys};
use crate::policy::{PolicyError, PolicyStore};
use crate::ui::api::types::{UiDraft, UiDraftAttachment};
use crate::ui::attachments::check_attachments;
use crate::ui::conversation::visible_conversation_id;

/// UTF-8 bytes of the typed text one send may hold.
const MAX_SEND_TEXT: usize = 1 << 20;
/// Sends of one conversation whose admission is not confirmed, and the bytes of typed text they may hold together.
const MAX_PENDING: usize = 21;
const MAX_PENDING_TEXT: usize = 4 << 20;

const TOO_LONG: &str = "This message is too long to send. Shorten it or attach it as a file.";
const TOO_MANY: &str = "Too many messages are waiting. Wait for the reply or press Stop.";

fn refused(text: &'static str) -> AppError {
    AppError::Agent(AgentError::CannotWait(text))
}

/// The `settings` keys, followed by a conversation id, of its [`Pending`] sends and of the ids of withdrawn sends its
/// draft already holds. A backup keeps neither.
const PENDING_KEY: &str = "composer.pending.";
const HELD_KEY: &str = "composer.held.";

/// A send whose admission is not confirmed: what the composer held, under its request id.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pending {
    id: String,
    text: String,
    attachments: Vec<UiDraftAttachment>,
    skill: Option<String>,
    template: Option<String>,
}

fn read_list<T: serde::de::DeserializeOwned>(
    tx: &rusqlite::Transaction<'_>,
    key: &str,
) -> Result<Vec<T>, PolicyError> {
    let stored: Option<String> = tx
        .query_row(
            "SELECT value_json FROM settings WHERE key = ?1",
            [key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(stored
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default())
}

fn write_list<T: serde::Serialize>(
    tx: &rusqlite::Transaction<'_>,
    key: &str,
    list: &[T],
) -> Result<(), PolicyError> {
    if list.is_empty() {
        tx.execute("DELETE FROM settings WHERE key = ?1", [key])?;
    } else {
        let value = serde_json::to_string(list).map_err(|e| PolicyError::Corrupt(e.to_string()))?;
        tx.execute(
            "INSERT OR REPLACE INTO settings(key, value_json) VALUES (?1, ?2)",
            params![key, value],
        )?;
    }
    Ok(())
}

/// `sends`, oldest first, put before what `draft` holds: their texts, then its own; all attachments; the earliest
/// skill and prompt template.
fn put_back(sends: Vec<Pending>, draft: &mut UiDraft) {
    let mut texts = Vec::new();
    let mut attachments = Vec::new();
    let mut skill = None;
    let mut template = None;
    for send in sends {
        texts.push(send.text);
        attachments.extend(send.attachments);
        skill = skill.or(send.skill);
        template = template.or(send.template);
    }
    texts.push(std::mem::take(&mut draft.text));
    texts.retain(|t| !t.is_empty());
    draft.text = texts.join("\n\n");
    attachments.append(&mut draft.attachments);
    let mut seen = std::collections::HashSet::new();
    attachments.retain(|a| seen.insert(a.vfs_path.clone()));
    draft.attachments = attachments;
    if skill.is_some() {
        draft.skill = skill;
    }
    if template.is_some() && draft.template != template {
        draft.template = template;
        draft.template_hint = None;
    }
}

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
    policy.with_tx(|tx| save_in(tx, conversation, draft))
}

fn save_in(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    draft: &UiDraft,
) -> Result<(), PolicyError> {
    let attachments = serde_json::to_string(&draft.attachments)
        .map_err(|e| PolicyError::Corrupt(e.to_string()))?;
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
        // Sends this process is not waiting on never had their admission confirmed: the app was killed. They go back
        // into the draft. One that was admitted after all is in the conversation too, which beats losing it.
        let in_flight = self
            .sending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let key = format!("{PENDING_KEY}{conversation}");
        keys.policy().with_tx(|tx| {
            let (lost, kept): (Vec<Pending>, Vec<Pending>) = read_list::<Pending>(tx, &key)?
                .into_iter()
                .partition(|p| !in_flight.contains(&p.id));
            if !lost.is_empty() {
                let mut back = draft.take().unwrap_or_default();
                put_back(lost, &mut back);
                save_in(tx, conversation, &back)?;
                write_list(tx, &key, &kept)?;
                draft = Some(back);
            }
            Ok(())
        })?;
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

impl App {
    /// Keeps `draft`, being sent under request id `id`, until [`App::end_send`]: a killed app finds it in the
    /// composer. A send past the limits is refused with nothing stored, so the composer keeps it.
    pub(crate) async fn begin_send(
        &self,
        conversation: &str,
        id: &str,
        draft: UiDraft,
    ) -> Result<Arc<PolicyStore>, AppError> {
        check(conversation)?;
        if draft.text.len() > MAX_SEND_TEXT {
            return Err(refused(TOO_LONG));
        }
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        let key = format!("{PENDING_KEY}{conversation}");
        let policy = keys.policy().clone();
        let full = policy.with_tx(|tx| {
            let mut list: Vec<Pending> = read_list(tx, &key)?;
            let held: usize = list.iter().map(|p| p.text.len()).sum();
            if list.len() >= MAX_PENDING || held + draft.text.len() > MAX_PENDING_TEXT {
                return Ok(true);
            }
            list.push(Pending {
                id: id.to_owned(),
                text: draft.text,
                attachments: draft.attachments,
                skill: draft.skill,
                template: draft.template,
            });
            write_list(tx, &key, &list)?;
            Ok(false)
        })?;
        if full {
            return Err(refused(TOO_MANY));
        }
        // Still under the boot lock, so `composer_draft` cannot see the stored send without this.
        self.sending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_owned());
        Ok(policy)
    }

    /// Test-only: [`App::begin_send`] alone, as a process that ends before the admission leaves it.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_begin_send(
        &self,
        conversation: &str,
        id: &str,
        draft: UiDraft,
    ) -> Result<(), AppError> {
        self.begin_send(conversation, id, draft).await.map(|_| ())
    }

    /// Send `id` was admitted, or refused with an error the composer handles by putting it back itself.
    ///
    /// Takes neither the boot lock nor the agent's: it runs while its send holds the agent ([`App::slot`]'s rule).
    /// `policy` is the store [`App::begin_send`] wrote to.
    pub(crate) fn end_send(&self, policy: &PolicyStore, conversation: &str, id: &str) {
        let key = format!("{PENDING_KEY}{conversation}");
        let ended = policy.with_tx(|tx| {
            let mut list: Vec<Pending> = read_list(tx, &key)?;
            list.retain(|p| p.id != id);
            write_list(tx, &key, &list)
        });
        if let Err(e) = ended {
            log::warn!(target: "pidroid::ui", "forgetting a sent message: {e}");
        }
        self.sending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
    }

    /// The ids of withdrawn sends `conversation`'s stored draft already holds.
    pub(crate) async fn held_sends(&self, conversation: &str) -> Result<Vec<String>, AppError> {
        check(conversation)?;
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        let key = format!("{HELD_KEY}{conversation}");
        Ok(keys.policy().with_tx(|tx| read_list(tx, &key))?)
    }

    /// Stores `draft` with `held`, the ids of the withdrawn sends it now holds, in one step; `held` empty once the
    /// runtime has forgotten them.
    pub(crate) async fn set_draft_holding(
        &self,
        conversation: &str,
        draft: Option<&UiDraft>,
        held: &[String],
    ) -> Result<(), AppError> {
        check(conversation)?;
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        let key = format!("{HELD_KEY}{conversation}");
        Ok(keys.policy().with_tx(|tx| {
            if let Some(draft) = draft {
                save_in(tx, conversation, draft)?;
            }
            write_list(tx, &key, held)
        })?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `attachments_json` is a stored format: a row written by an earlier build must keep loading, so a change to
    /// [`UiDraftAttachment`] that fails here needs a serde default or a migration.
    #[test]
    fn put_back_keeps_order_text_files_and_the_earliest_choices() {
        let file = |n: &str| UiDraftAttachment {
            name: n.into(),
            vfs_path: format!("/inbox/attachments/2/s/{n}"),
            mime: String::new(),
        };
        let send = |id: &str, text: &str, a: &str, skill: Option<&str>| Pending {
            id: id.into(),
            text: text.into(),
            attachments: vec![file(a)],
            skill: skill.map(Into::into),
            template: None,
        };
        let mut draft = UiDraft {
            text: "typed since".into(),
            attachments: vec![file("c"), file("a")],
            skill: Some("later".into()),
            template: None,
            template_hint: None,
        };
        put_back(
            vec![
                send("1", "one", "a", Some("first")),
                send("2", "two", "b", Some("second")),
            ],
            &mut draft,
        );
        assert_eq!(draft.text, "one\n\ntwo\n\ntyped since");
        assert_eq!(draft.attachments, [file("a"), file("b"), file("c")]);
        assert_eq!(draft.skill.as_deref(), Some("first"));
    }

    #[test]
    fn every_usable_attachment_of_a_draft_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("inbox/attachments/2/s")).unwrap();
        let mut draft = UiDraft {
            text: String::new(),
            attachments: (0..200)
                .map(|i| {
                    let vfs_path = format!("/inbox/attachments/2/s/{i}");
                    std::fs::write(dir.path().join(&vfs_path[1..]), "x").unwrap();
                    UiDraftAttachment {
                        name: i.to_string(),
                        vfs_path,
                        mime: String::new(),
                    }
                })
                .collect(),
            skill: None,
            template: None,
            template_hint: None,
        };
        drop_unusable(dir.path(), "2", &mut draft);
        assert_eq!(draft.attachments.len(), 200);
    }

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
