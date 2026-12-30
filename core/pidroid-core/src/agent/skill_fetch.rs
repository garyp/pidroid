//! [`Agent::fetch_skill`]: one "Add from git" or update of a skill, from the checked input to a
//! staged review ([`crate::skills::source`]).

use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;

use super::{Agent, AgentError};
use crate::broker::JobScope;
use crate::skills::source::{RefKind, SkillSource, SourceInput};
use crate::skills::{SkillKey, SkillsError};
use crate::ui::api::types::UiSkillFetch;

/// The fetch's folder in the VFS: one subfolder per fetch, removed when it ends.
pub(super) const FETCH_DIR: &str = "/workspace/.skill-fetch";
/// The runtime gives up after two minutes; this is for a runtime that does not answer.
const CALL_TIMEOUT: Duration = Duration::from_secs(150);

#[derive(Deserialize)]
#[serde(untagged)]
enum Fetched {
    Refused {
        error: String,
        /// The repository could not be read, so another spelling of its address may work.
        #[serde(default)]
        unreadable: bool,
    },
    Folders {
        folders: Vec<String>,
        /// Skill folders left out for their names.
        #[serde(default)]
        skipped: u32,
    },
    Commit {
        commit: String,
        kind: RefKind,
    },
}

/// A fetch's folder on disk, removed however the fetch ends.
struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            log::warn!(target: "pidroid::skills", "removing a fetch folder: {e}");
        }
    }
}

impl Agent {
    /// Fetches the skill `input` names and stages its review; `updating` is the skill whose
    /// source this is. The user started it from Settings: the runtime gets a lease for the
    /// repository's two fetch pages and one folder, nothing else.
    pub async fn fetch_skill(
        &self,
        input: SourceInput,
        updating: Option<SkillKey>,
    ) -> Result<UiSkillFetch, AgentError> {
        let fetch_error = |m: String| AgentError::from(SkillsError::Fetch(m));
        // Some hosts (GitLab) serve a repository only at its `.git` address and redirect the
        // other, which the job's scope does not follow.
        let mut addresses = vec![input.url.clone()];
        if !input.url.ends_with(".git") {
            addresses.push(format!("{}.git", input.url));
        }
        let mut first_error = None;
        for address in addresses {
            let at = SourceInput {
                url: address,
                ..input.clone()
            };
            let (folder, staging) = self.run_fetch(&at).await?;
            match folder {
                Fetched::Refused { error, unreadable } => {
                    first_error.get_or_insert(error);
                    if !unreadable {
                        break;
                    }
                }
                Fetched::Folders { folders, skipped } => {
                    return Ok(UiSkillFetch {
                        skipped_folders: skipped.into(),
                        folders: folders
                            .iter()
                            .map(|f| crate::skills::clean(f, 512))
                            .collect(),
                        ..UiSkillFetch::default()
                    })
                }
                Fetched::Commit { commit, kind } => {
                    if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return Err(AgentError::BadResult("fetchSkillSource: commit".into()));
                    }
                    let source = SkillSource {
                        url: input.url.clone(),
                        reference: input.reference.clone(),
                        folder: input.folder.clone(),
                        commit,
                        kind,
                    };
                    let skills = self.skills().clone();
                    let skill = staging.0.join("skill");
                    let updating = updating.clone();
                    let review = tokio::task::spawn_blocking(move || {
                        skills.review_fetched(&skill, source, updating.as_ref())
                    })
                    .await
                    .map_err(|e| fetch_error(e.to_string()))??;
                    return Ok(UiSkillFetch {
                        up_to_date: review.is_none(),
                        review,
                        ..UiSkillFetch::default()
                    });
                }
            }
        }
        Err(fetch_error(first_error.unwrap_or_default()))
    }

    /// One fetch of `input` into a folder of its own, which lives as long as the returned
    /// [`Staging`].
    async fn run_fetch(&self, input: &SourceInput) -> Result<(Fetched, Staging), AgentError> {
        let fetch_error = |m: String| AgentError::from(SkillsError::Fetch(m));
        let pages = input.pages().map_err(fetch_error)?;
        let mut id = [0u8; 12];
        getrandom::fill(&mut id).map_err(|e| fetch_error(format!("random: {e}")))?;
        let staging = format!("{FETCH_DIR}/{}", crate::skills::hex(&id));
        let scope = JobScope::new(&pages, &staging, true)
            .map_err(|_| fetch_error("That address cannot be fetched.".into()))?;
        let job = self
            .broker()
            .user_job(scope)
            .map_err(|e| fetch_error(format!("random: {e}")))?;
        for (method, url) in &pages {
            let page =
                crate::broker::Request::net(method, url.as_str()).map_err(|e| fetch_error(e.0))?;
            if self.broker().check(&page, Some(job.lease()))
                == crate::broker::capability::Mode::Deny
            {
                return Err(fetch_error(format!(
                    "You have blocked {}. Change it in Settings → Permissions.",
                    url.host_str().unwrap_or_default()
                )));
            }
        }
        let authorization = self.basic_secret_for(&pages[0].1);
        let disk = self
            .settings
            .data_dir
            .vfs_root()
            .join(staging.trim_start_matches('/'));
        std::fs::create_dir_all(&disk).map_err(|e| fetch_error(e.to_string()))?;
        let disk = Staging(disk);
        let request = json!([{
            "url": input.url,
            "ref": input.reference,
            "folder": input.folder,
            "staging": staging,
            "authorization": authorization,
            "lease": job.lease(),
        }]);
        let out = tokio::time::timeout(CALL_TIMEOUT, self.call("fetchSkillSource", request))
            .await
            .map_err(|_| fetch_error("The fetch took too long.".into()))??;
        drop(job);
        let fetched = serde_json::from_value(out)
            .map_err(|e| AgentError::BadResult(format!("fetchSkillSource: {e}")))?;
        Ok((fetched, disk))
    }

    /// The `Authorization` value that signs the fetch in: a saved secret bound to the
    /// repository's origin that has a `Basic ` slot (a GitHub token for github.com), as its
    /// placeholder, which egress replaces only toward that origin.
    fn basic_secret_for(&self, url: &url::Url) -> Option<String> {
        let origin = url.origin().ascii_serialization();
        let secrets = self
            .settings
            .secrets
            .list()
            .inspect_err(|e| log::warn!(target: "pidroid::skills", "reading secrets: {e}"))
            .ok()?;
        secrets
            .into_iter()
            .map(|(binding, _)| binding)
            .find(|b| {
                b.origins.contains(&origin)
                    && b.auths.iter().any(|a| {
                        a.header.eq_ignore_ascii_case("authorization") && a.prefix == "Basic "
                    })
            })
            .map(|b| format!("Basic {}", b.placeholder()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folders_answer_carries_the_count_left_out_if_any() {
        let skipped = |v| match serde_json::from_value(v) {
            Ok(Fetched::Folders { skipped, .. }) => skipped,
            _ => panic!("not a folders answer"),
        };
        assert_eq!(skipped(json!({"folders": ["a"], "skipped": 2})), 2);
        assert_eq!(skipped(json!({"folders": ["a"]})), 0);
    }
}
