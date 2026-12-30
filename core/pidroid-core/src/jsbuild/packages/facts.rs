//! What the registry says of the file of a package that is not stored: its size and its date. A
//! tarball's address answers both to a request for its first byte.

use std::collections::BTreeMap;
use std::time::UNIX_EPOCH;

use futures::stream::{self, StreamExt as _, TryStreamExt as _};
use serde::{Deserialize, Serialize};

use super::resolve::get_job;
use super::{CheckedEntry, FetchEnv, Reason, ResolveError, FETCHES, STALL};
use crate::broker::UserJob;

/// A package published at most this many days ago is said to be new on the card.
pub const RECENT_DAYS: u64 = 7;

/// What the registry said of one file.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct RegistryFact {
    pub bytes: u64,
    /// When the file was last changed, in ms since the epoch.
    pub modified_ms: Option<u64>,
}

/// By `name@version`.
pub type Facts = BTreeMap<String, RegistryFact>;

async fn fact(
    env: &FetchEnv,
    job: &UserJob,
    entry: &CheckedEntry,
) -> Result<(String, RegistryFact), ResolveError> {
    let package = format!("{}@{}", entry.name, entry.version);
    let unknown = || {
        ResolveError::Failed(format!(
            "the npm registry did not say how large {package} is"
        ))
    };
    let first_byte = ("range".into(), "bytes=0-0".into());
    let head = tokio::time::timeout(
        STALL,
        env.fetch
            .open_package(job.lease(), entry.url.as_str(), vec![first_byte]),
    )
    .await
    .map_err(|_| ResolveError::from(Reason::Stalled))?
    .map_err(|e| ResolveError::from(Reason::from(e)))?;
    // Only the head is wanted.
    env.fetch.abort(head.id);
    let header = |wanted: &str| {
        head.headers
            .iter()
            .find(|(name, _)| name == wanted)
            .map(|(_, value)| value.as_str())
    };
    let bytes = match head.status {
        206 => header("content-range").and_then(|range| range.rsplit_once('/')?.1.parse().ok()),
        200 => header("content-length").and_then(|length| length.parse().ok()),
        _ => None,
    };
    let modified_ms = header("last-modified")
        .and_then(|date| httpdate::parse_http_date(date).ok())
        .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
        .and_then(|since| u64::try_from(since.as_millis()).ok());
    let fact = RegistryFact {
        bytes: bytes.ok_or_else(unknown)?,
        modified_ms,
    };
    Ok((package, fact))
}

/// The facts of every one of `entries`, asked under one user job over exactly their addresses. A card never guesses
/// a size, so one that cannot be had fails them all.
pub async fn registry_facts(
    env: &FetchEnv,
    entries: &[CheckedEntry],
) -> Result<Facts, ResolveError> {
    if entries.is_empty() {
        return Ok(Facts::new());
    }
    let urls: Vec<String> = entries.iter().map(|e| e.url.to_string()).collect();
    let job = get_job(env, &urls)?;
    let requests: Vec<_> = entries.iter().map(|entry| fact(env, &job, entry)).collect();
    stream::iter(requests)
        .buffer_unordered(FETCHES)
        .try_collect()
        .await
}
