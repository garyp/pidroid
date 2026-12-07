//! Fetch models (plan 2g Task 9; spec "Fetch models", decision 4, C9, C16, C19): Rust lists a
//! saved custom provider's models with `GET <baseUrl>/models`, sent through egress like a
//! runtime request (the provider's route, its binding, the SSRF and local-network rules, the
//! model budget), with no card: the user pressed the button in trusted UI.
//!
//! The answer is untrusted. Only ids that pass the model id rule
//! ([`valid_model_id`](crate::models::valid_model_id)) come out, and every failure is one of
//! the fixed reasons below, never the server's text. Limits: [`FETCH_TIMEOUT`] for the whole
//! fetch, [`MAX_FETCH_BODY`] of body, at most [`MAX_FETCHED_IDS`] ids. A redirect (301, 302, 303,
//! 307, 308) is followed only to the same server (same scheme, host and port as the URL it came
//! from, no userinfo, spec C26), at most [`MAX_FETCH_REDIRECTS`] hops, each hop a new GET through
//! egress (route, key binding, SSRF and local-network rules, budget); any other 3xx is
//! `HTTP <status>`. A hop outside the provider's own route is stopped before it is sent, and a
//! hop egress refuses gets a fixed reason: the `Location` text never reaches the reason.
//!
//! The body is an OpenAI model list (`{"data":[{"id":"…"},…]}`, the shape of OpenAI's
//! `GET /models`, which Ollama, vLLM and LM Studio serve on their OpenAI-compatible base path);
//! other fields are ignored. pi-ai has no model listing of its own for `openai-completions`
//! providers (spec decision 4), so this is Rust's.
//!
//! Every hop carries the provider tag ([`PROVIDER_TAG`], Phase 2i), the same header JS puts on a custom model's
//! requests, so egress can attribute the request to the provider by tag rather than by address.

use std::collections::BTreeSet;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use url::Url;

use super::custom::CustomProvider;
use crate::egress::{EgressError, PrivateFetch, PROVIDER_TAG};
use crate::models::valid_model_id;

/// The whole fetch, head and body (pi-ai's OpenRouter timeout, `providers/openrouter.js` L13).
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(15);
/// The most body read.
pub const MAX_FETCH_BODY: usize = 1 << 20;
/// The most same-server redirect hops followed (C26).
pub const MAX_FETCH_REDIRECTS: usize = 5;
/// The most ids returned, the cap on a provider's stored models (C19).
pub const MAX_FETCHED_IDS: usize = 200;
/// The `ext` of Fetch models' audit rows and refusals (reserved: no extension can take it).
pub const FETCH_EXT: &str = "fetch-models";

const NOT_A_LIST: &str = "not an OpenAI model list";
const TOO_LARGE: &str = "the answer is over 1 MiB";
const TIMED_OUT: &str = "timed out";
const BUDGET: &str = "the daily model budget is used up";
/// A same-server redirect whose target is outside the provider's route: stopped before it is
/// sent, so a keyed fetch never sends its placeholder there (review I1, M5).
const OFF_ROUTE: &str = "blocked: a redirect left the provider's route";
/// Egress refused a redirect hop. Its own text names the server-chosen URL, so it is not shown.
const HOP_REFUSED: &str = "blocked: a redirect was refused";

/// A server's model list, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedModels {
    /// Valid ids the provider does not have yet, without duplicates, sorted, at most
    /// [`MAX_FETCHED_IDS`].
    pub ids: Vec<String>,
    /// Entries dropped because their id fails the model id rule (or is no string).
    pub unsupported: u32,
    /// More than [`MAX_FETCHED_IDS`] ids were left; the first ones are kept.
    pub truncated: bool,
}

#[derive(Deserialize)]
struct ModelList {
    data: Vec<ModelEntry>,
}

#[derive(Deserialize)]
struct ModelEntry {
    id: Value,
}

/// Lists provider `p`'s models: `GET <baseUrl>/models` through `fetch`, with `placeholder` (its
/// key's, while it takes one and the key is stored) in the binding's header slot, which egress
/// replaces with the key on the provider's route only. The error is the reason of the Copy
/// table: `HTTP <status>` (not 2xx, a 3xx that is not followed included),
/// `not an OpenAI model list`, `the answer is over 1 MiB`, `timed out`,
/// `the daily model budget is used up`, `blocked: a redirect left the provider's route`,
/// `blocked: a redirect was refused` or `blocked: <egress reason>` (the first request only: its
/// URL is the user's own base URL).
pub async fn fetch_models(
    fetch: &PrivateFetch,
    p: &CustomProvider,
    placeholder: Option<String>,
) -> Result<FetchedModels, String> {
    let deadline = tokio::time::Instant::now() + FETCH_TIMEOUT;
    let url = format!("{}/models", p.base_url);
    // Every hop names its provider (Phase 2i); the key's placeholder rides in its slot when there is one.
    let mut headers = vec![(PROVIDER_TAG.to_owned(), p.id())];
    if let Some(ph) = placeholder {
        if let Some(slot) = p.binding().auths.first() {
            headers.push((slot.header.clone(), format!("{}{ph}", slot.prefix)));
        }
    }
    let route = p.route();
    let mut current = url;
    let mut hops = 0;
    let head = loop {
        let head = tokio::time::timeout_at(
            deadline,
            fetch.open_with(&current, "GET", headers.clone(), false, FETCH_EXT),
        )
        .await
        .map_err(|_| TIMED_OUT.to_owned())?
        .map_err(|e| match e {
            EgressError::BudgetExceeded(_) => BUDGET.to_owned(),
            _ if hops > 0 => HOP_REFUSED.to_owned(),
            e => refusal(e),
        })?;
        if !matches!(head.status, 301 | 302 | 303 | 307 | 308) {
            break head;
        }
        let next = (hops < MAX_FETCH_REDIRECTS)
            .then(|| same_server(&current, &head.headers))
            .flatten();
        fetch.abort(head.id);
        let Some(next) = next else {
            return Err(format!("HTTP {}", head.status));
        };
        if !Url::parse(&next).is_ok_and(|u| route.matches("GET", &u)) {
            return Err(OFF_ROUTE.into());
        }
        hops += 1;
        current = next;
    };
    let id = head.id;
    if !(200..300).contains(&head.status) {
        fetch.abort(id);
        return Err(format!("HTTP {}", head.status));
    }
    let length = head.headers.iter().find_map(|(name, value)| {
        name.eq_ignore_ascii_case("content-length")
            .then(|| value.trim().parse::<u64>().ok())
            .flatten()
    });
    if length.is_some_and(|n| n > MAX_FETCH_BODY as u64) {
        fetch.abort(id);
        return Err(TOO_LARGE.into());
    }
    let mut body = Vec::new();
    loop {
        let chunk = match tokio::time::timeout_at(deadline, fetch.read(id)).await {
            Ok(c) => c.map_err(refusal)?,
            Err(_) => {
                fetch.abort(id);
                return Err(TIMED_OUT.into());
            }
        };
        let Some(chunk) = chunk else { break };
        body.extend_from_slice(&chunk);
        if body.len() > MAX_FETCH_BODY {
            fetch.abort(id);
            return Err(TOO_LARGE.into());
        }
    }
    let list: ModelList = serde_json::from_slice(&body).map_err(|_| NOT_A_LIST.to_owned())?;
    Ok(checked(list, p))
}

/// The `Location` of a redirect from `from`, resolved against it, when it names the same
/// scheme, host and port and holds no userinfo (C26); `None` for anything else, an unusable
/// value included.
fn same_server(from: &str, headers: &[(String, String)]) -> Option<String> {
    let location = headers
        .iter()
        .find_map(|(n, v)| n.eq_ignore_ascii_case("location").then_some(v))?;
    let from = Url::parse(from).ok()?;
    let to = from.join(location.trim()).ok()?;
    (to.scheme() == from.scheme()
        && to.username().is_empty()
        && to.password().is_none()
        && to.host_str() == from.host_str()
        && to.port_or_known_default() == from.port_or_known_default())
    .then(|| to.into())
}

/// The ids of `list` that pass the rule, without `p`'s own and duplicates, sorted and cut.
fn checked(list: ModelList, p: &CustomProvider) -> FetchedModels {
    let mut unsupported = 0u32;
    let mut ids = BTreeSet::new();
    for entry in list.data {
        match entry.id {
            Value::String(id) if valid_model_id(&id) => {
                if !p.models.iter().any(|m| m.id == id) {
                    ids.insert(id);
                }
            }
            _ => unsupported = unsupported.saturating_add(1),
        }
    }
    let truncated = ids.len() > MAX_FETCHED_IDS;
    FetchedModels {
        ids: ids.into_iter().take(MAX_FETCHED_IDS).collect(),
        unsupported,
        truncated,
    }
}

/// The reason of an egress failure: the budget's own, else `blocked: <egress reason>` (egress's
/// text, which never holds a key or the response).
fn refusal(e: EgressError) -> String {
    match e {
        EgressError::BudgetExceeded(_) => BUDGET.into(),
        e => format!("blocked: {e}"),
    }
}
