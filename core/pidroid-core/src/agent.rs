//! The headless agent: one runtime running the Pi harness bundle (`runtime-js/dist/agent.mjs`),
//! with egress to Anthropic and SQLite storage under a data directory.
//!
//! The API key stays in Rust: JS sees only the `pidroid-secret:anthropic` placeholder, which
//! [`Egress`] swaps for the key in the `x-api-key` header of requests to Anthropic.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::egress::{Egress, EgressConfig, SecretBinding};
use crate::runtime::{RuntimeError, RuntimeHandle, RuntimeLimits};
use crate::storage::SqliteHost;

/// The agent bundle, embedded at build time (`build.rs` checks it exists).
pub const BUNDLE: &str = include_str!(env!("PIDROID_AGENT_BUNDLE"));

/// Origin of the Anthropic API, the only origin the agent may reach.
pub const ANTHROPIC_ORIGIN: &str = "https://api.anthropic.com";
/// Model of the root conversation.
pub const MODEL_ID: &str = "claude-haiku-5-5";
/// Database file inside `AgentConfig::data_dir`.
pub const DB_NAME: &str = "agent.db";

const MODULE: &str = "agent";

pub struct AgentConfig {
    /// Directory holding the agent's SQLite database.
    pub data_dir: PathBuf,
    /// Anthropic API key; never enters JS.
    pub api_key: String,
    /// Test-only: where requests to [`ANTHROPIC_ORIGIN`] really go. Needs the `test-hooks`
    /// feature; without it `start` fails with [`AgentError::OriginRewriteUnsupported`].
    pub anthropic_origin_rewrite: Option<String>,
    pub limits: RuntimeLimits,
}

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error("no Anthropic API key")]
    MissingApiKey,
    /// An origin rewrite was asked for, but this build lacks the `test-hooks` feature, so the
    /// request would silently go to the real origin instead.
    #[error("origin rewrites need a build with the test-hooks feature")]
    OriginRewriteUnsupported,
    /// The origin rewrite target is not loopback (`127.0.0.1`, `::1` or `localhost`); the
    /// real key would be sent there.
    #[error("origin rewrite target must be loopback (127.0.0.1, ::1 or localhost): {0}")]
    OriginRewriteNotLoopback(String),
    #[error(transparent)]
    Runtime(#[from] RuntimeError),
    #[error("unexpected result from the runtime: {0}")]
    BadResult(String),
}

/// A booted harness with a root conversation on [`MODEL_ID`].
pub struct Agent {
    rt: RuntimeHandle,
}

impl Agent {
    /// Starts the runtime, loads the bundle and boots the harness (which recovers any work
    /// interrupted in an earlier process).
    pub async fn start(cfg: AgentConfig) -> Result<Self, AgentError> {
        if cfg.api_key.trim().is_empty() {
            return Err(AgentError::MissingApiKey);
        }
        if cfg.anthropic_origin_rewrite.is_some() && !cfg!(feature = "test-hooks") {
            return Err(AgentError::OriginRewriteUnsupported);
        }
        if let Some(to) = &cfg.anthropic_origin_rewrite {
            if !is_loopback_origin(to) {
                return Err(AgentError::OriginRewriteNotLoopback(to.clone()));
            }
        }
        let binding = SecretBinding {
            name: "anthropic".into(),
            origins: vec![ANTHROPIC_ORIGIN.into()],
            header: "x-api-key".into(),
            prefix: String::new(),
        };
        let egress = Arc::new(Egress::new(EgressConfig {
            allowed_origins: vec![ANTHROPIC_ORIGIN.into()],
            bindings: vec![(binding, cfg.api_key)],
            origin_rewrites: cfg
                .anthropic_origin_rewrite
                .map(|to| vec![(ANTHROPIC_ORIGIN.to_string(), to)])
                .unwrap_or_default(),
        }));
        let mut host = egress.host_fns();
        host.extend(Arc::new(SqliteHost::new(cfg.data_dir)).host_fns());

        // `spawn` blocks until the runtime thread is up.
        let limits = cfg.limits;
        let rt = tokio::task::spawn_blocking(move || RuntimeHandle::spawn(limits, host))
            .await
            .map_err(|e| RuntimeError::Js(format!("runtime start panicked: {e}")))??;
        rt.load_module(MODULE, BUNDLE.to_string()).await?;
        let agent = Self { rt };
        agent
            .call("boot", json!([{ "dbName": DB_NAME, "modelId": MODEL_ID }]))
            .await?;
        Ok(agent)
    }

    /// Submits user input (idempotent per `request_id`) and waits until it is answered.
    pub async fn submit(&self, text: &str, request_id: &str) -> Result<(), AgentError> {
        self.call("submit", json!([text, request_id])).await?;
        Ok(())
    }

    /// Resumes scheduling and waits until the harness is idle.
    pub async fn resume(&self) -> Result<(), AgentError> {
        self.call("resume", json!([])).await?;
        Ok(())
    }

    /// `(role, text)` of each user entry and each non-aborted, non-error assistant entry.
    pub async fn transcript(&self) -> Result<Vec<(String, String)>, AgentError> {
        let v = self.call("transcript", json!([])).await?;
        let bad = || AgentError::BadResult(format!("transcript: {v}"));
        v.as_array()
            .ok_or_else(bad)?
            .iter()
            .map(|e| match (e["role"].as_str(), e["text"].as_str()) {
                (Some(r), Some(t)) => Ok((r.to_string(), t.to_string())),
                _ => Err(bad()),
            })
            .collect()
    }

    /// How often the work interrupted in an earlier process was cut off: the highest `restarts`
    /// among the task records recovered by `boot` (read from storage right after
    /// `Harness.open`, before anything is scheduled), the live task records now, and the
    /// `task_interrupted` reports since boot (tasks ended for crashes). Read it before
    /// [`Agent::resume`]: Durable clears a task's count once it progresses.
    pub async fn restart_count(&self) -> Result<u32, AgentError> {
        let v = self.call("restartCount", json!([])).await?;
        v.as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| AgentError::BadResult(format!("restartCount: {v}")))
    }

    async fn call(&self, export: &str, args: Value) -> Result<Value, AgentError> {
        let out = self.rt.call(MODULE, export, args.to_string()).await?;
        serde_json::from_str(&out).map_err(|e| AgentError::BadResult(format!("{export}: {e}")))
    }
}

/// Whether `origin` is an `http`/`https` URL on `127.0.0.1`, `::1` or `localhost`.
fn is_loopback_origin(origin: &str) -> bool {
    use std::net::{Ipv4Addr, Ipv6Addr};
    let Ok(url) = url::Url::parse(origin) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && match url.host() {
            Some(url::Host::Ipv4(ip)) => ip == Ipv4Addr::LOCALHOST,
            Some(url::Host::Ipv6(ip)) => ip == Ipv6Addr::LOCALHOST,
            Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
            None => false,
        }
}

#[cfg(all(test, not(feature = "test-hooks")))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn origin_rewrite_refused_without_test_hooks() {
        let dir = std::env::temp_dir().join("pidroid-agent-no-test-hooks");
        let res = Agent::start(AgentConfig {
            data_dir: dir,
            api_key: "test-key".into(),
            anthropic_origin_rewrite: Some("http://127.0.0.1:9".into()),
            limits: RuntimeLimits::default(),
        })
        .await;
        assert!(
            matches!(res, Err(AgentError::OriginRewriteUnsupported)),
            "{:?}",
            res.err()
        );
    }
}
