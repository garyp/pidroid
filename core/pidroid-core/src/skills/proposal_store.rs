//! The skill proposals waiting for an answer as `policy.db` keeps them (`skill_proposals` and `skill_proposal_files`),
//! so they outlive the process: each one's card as shown and the files Add would write.

use std::collections::BTreeMap;
use std::sync::Arc;

use rusqlite::params;

use crate::ext::snapshot::Snapshot;
use crate::policy::{PolicyError, PolicyStore};
use crate::ui::api::types::UiSkillProposal;

/// A stored proposal.
pub(super) struct Stored {
    pub view: UiSkillProposal,
    pub snapshot: Snapshot,
    /// The digest of `snapshot`, as the card was made.
    pub hash: [u8; 32],
    pub replaces: bool,
}

#[derive(Clone)]
pub(super) struct ProposalStore(Arc<PolicyStore>);

impl ProposalStore {
    pub fn new(policy: Arc<PolicyStore>) -> Self {
        Self(policy)
    }

    /// Stores a proposal, in place of an earlier one of the same skill.
    pub fn save(&self, stored: &Stored) -> Result<(), PolicyError> {
        let view = serde_json::to_string(&stored.view)
            .map_err(|e| PolicyError::Corrupt(e.to_string()))?;
        let digest = crate::ext::store::hex(&stored.hash);
        self.0.with_tx(|tx| {
            tx.execute(
                "DELETE FROM skill_proposal_files WHERE proposal IN \
                 (SELECT id FROM skill_proposals WHERE name = ?1)",
                [&stored.view.name],
            )?;
            tx.execute("DELETE FROM skill_proposals WHERE name = ?1", [&stored.view.name])?;
            tx.execute(
                "INSERT INTO skill_proposals(id, name, view_json, digest, replaces, created_ms) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    stored.view.id,
                    stored.view.name,
                    view,
                    digest,
                    stored.replaces,
                    crate::policy::now_ms()
                ],
            )?;
            for (path, bytes) in &stored.snapshot.files {
                tx.execute(
                    "INSERT INTO skill_proposal_files(proposal, path, bytes) VALUES (?1, ?2, ?3)",
                    params![stored.view.id, path, bytes],
                )?;
            }
            Ok(())
        })
    }

    pub fn remove(&self, id: &str) -> Result<(), PolicyError> {
        self.0.with_tx(|tx| {
            tx.execute("DELETE FROM skill_proposal_files WHERE proposal = ?1", [id])?;
            tx.execute("DELETE FROM skill_proposals WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    /// The stored proposals, oldest first. One that cannot be read, or whose files are not the ones its card showed,
    /// is removed.
    pub fn load(&self) -> Result<Vec<Stored>, PolicyError> {
        let rows: Vec<(String, String, String, bool, BTreeMap<String, Vec<u8>>)> =
            self.0.with_tx(|tx| {
                let mut proposals = tx.prepare(
                    "SELECT id, view_json, digest, replaces FROM skill_proposals \
                     ORDER BY created_ms, rowid",
                )?;
                let mut files = tx.prepare(
                    "SELECT path, bytes FROM skill_proposal_files WHERE proposal = ?1",
                )?;
                let rows = proposals
                    .query_map([], |r| {
                        Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                rows.into_iter()
                    .map(|(id, view, digest, replaces)| {
                        let files = files
                            .query_map([&id], |r| Ok((r.get(0)?, r.get(1)?)))?
                            .collect::<rusqlite::Result<_>>()?;
                        Ok((id, view, digest, replaces, files))
                    })
                    .collect()
            })?;
        let mut out = Vec::new();
        for (id, view, digest, replaces, files) in rows {
            let snapshot = Snapshot { files };
            let hash = snapshot.digest();
            match serde_json::from_str::<UiSkillProposal>(&view) {
                Ok(view) if view.id == id && crate::ext::store::hex(&hash) == digest => {
                    out.push(Stored {
                        view,
                        snapshot,
                        hash,
                        replaces,
                    });
                }
                _ => {
                    log::error!(target: "pidroid::skills", "dropping a stored skill proposal that cannot be read");
                    self.remove(&id)?;
                }
            }
        }
        Ok(out)
    }
}
