//! Custom providers, `<data>/config/providers.json` (spec "Custom providers (Rust)", C8,
//! C16, C18; the 2i save rules; plan 2g Decisions 7, 18).
//!
//! ```json
//! {"version":1,"providers":[
//!   {"name":"ollama","baseUrl":"http://192.168.1.20:11434/v1","localNetwork":true,"key":false,
//!    "models":[{"id":"qwen2.5-coder:7b"},
//!              {"id":"library/llava@q4","name":"LLaVA","contextWindow":32768,"input":["text","image"]}]}]}
//! ```
//!
//! Outside the VFS, written only by trusted UI ([`crate::app::App::save_custom_provider`]),
//! exported and restored like `config/mcp.json`. A provider's key is not here: it is the secret
//! `provider-custom-<name>` in `keys/secrets.sealed`, which export leaves out.
//!
//! A custom provider is one OpenAI-compatible server (pi-ai's `openai-completions` API): its
//! pi-ai id is `custom-<name>`, its route the base URL's origin under the base path, `GET` and
//! `POST` only ([`CustomProvider::route`]), and its key goes in `authorization: Bearer`
//! ([`CustomProvider::binding`]). The models are a strict subset of a pi `models.json` model
//! (pi-coding-agent 1.8.0 `docs/models-configuration.md` L26–58); the runtime fills the rest with
//! `modelFromJson`'s defaults (`dist/core/provider-composer.js` L98–116).
//!
//! Another `version` is refused with a "Clear storage" instruction (AGENTS.md, "Data compatibility").
//! Every change is written atomically (a synced temporary file renamed over the old one, then
//! the directory synced, as `mcp/config.rs` does) before it takes effect in memory: a failed
//! write changes nothing.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use crate::broker::capability::card_unsafe;
use crate::egress::routes::ModelRoute;
use crate::egress::{origin_of, SecretBinding};
use crate::models::valid_model_id;
use crate::secrets::ApiPreset;

/// The file's name inside the config directory.
pub const CONFIG_FILE: &str = "providers.json";
/// The only `providers.json` format this build reads and writes.
pub const CONFIG_VERSION: u32 = 1;
/// Most custom providers the store holds.
pub const MAX_CUSTOM_PROVIDERS: usize = 16;
/// Most models one custom provider has.
pub const MAX_CUSTOM_MODELS: usize = 200;
/// Largest `providers.json` read, exported or restored.
pub const MAX_CONFIG_BYTES: usize = 256 * 1024;
/// Longest base URL, in bytes, before and after normalizing.
pub const MAX_BASE_URL_BYTES: usize = 2048;
/// Longest model display name, in characters.
pub const MAX_MODEL_DISPLAY_CHARS: usize = 64;
/// Longest key, in bytes.
pub const MAX_KEY_BYTES: usize = 8192;
/// A model's context window when none is given (spec "Custom providers").
pub const DEFAULT_CONTEXT_WINDOW: u32 = 128_000;
/// The context windows a model may give.
const CONTEXT_WINDOWS: std::ops::RangeInclusive<u32> = 1024..=10_000_000;
/// Longest custom provider name (MCP's rule).
const MAX_NAME_LEN: usize = 32;
/// The prefix of a custom provider's pi-ai id.
pub const CUSTOM_ID_PREFIX: &str = "custom-";
/// The prefix of a custom provider's env name (Decision 7).
const ENV_PREFIX: &str = "PIDROID_PROVIDER_";

/// The Copy table's save errors (spec "Copy", Save errors).
const NAME_RULE: &str = "Name must be 1–32 letters, digits, - or _";
const NAME_FIXED: &str = "A provider's name cannot be changed; delete it and add it again";
const URL_RULE: &str = "Enter an http or https URL";
const HTTP_RULE: &str = "A plain http URL needs On my local network";
const MODEL_ID_RULE: &str = "Model id: 1–128 letters, digits and . _ : / @ ~ -";
const DISPLAY_RULE: &str = "Display name must be one line of at most 64 characters";
const CONTEXT_RULE: &str = "Context window must be a whole number from 1024 to 10000000";
const KEY_RULE: &str = "The key must be at most 8 KiB of visible ASCII characters";
/// Not in the Copy table: the UI's `Accepts images` switch never sends another `input`, so only
/// a file written by hand meets it.
const INPUT_RULE: &str = "Model input must be [\"text\"] or [\"text\",\"image\"]";

/// Why a provider could not be saved, or the store not read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProvidersError {
    /// Another `providers.json` format (AGENTS.md, "Data compatibility").
    #[error("providers.json version {0} is not supported; clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage)")]
    Unsupported(u32),
    /// The file is not one this build wrote.
    #[error("providers.json is unreadable ({0}); clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage)")]
    Corrupt(String),
    /// A save the rules refuse; the text is the user's (Copy, "Save errors").
    #[error("{0}")]
    Invalid(String),
    /// The file could not be read or written.
    #[error("providers.json: {0}")]
    Io(String),
}

fn invalid<T>(m: impl Into<String>) -> Result<T, ProvidersError> {
    Err(ProvidersError::Invalid(m.into()))
}

/// One model of a custom provider: a strict subset of a pi `models.json` model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CustomModel {
    /// The model id rule ([`valid_model_id`]); unique within the provider.
    pub id: String,
    /// One line of at most [`MAX_MODEL_DISPLAY_CHARS`]; `None`: the id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 1024–10,000,000; `None`: [`DEFAULT_CONTEXT_WINDOW`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    /// `["text"]` or `["text","image"]`; `None`: `["text"]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Vec<String>>,
}

impl CustomModel {
    /// Whether the model accepts images.
    pub fn images(&self) -> bool {
        self.input
            .as_ref()
            .is_some_and(|i| i.iter().any(|x| x == "image"))
    }
}

/// One custom provider, as stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CustomProvider {
    /// `^[A-Za-z0-9_-]{1,32}$`; fixed once added.
    pub name: String,
    /// `http(s)`, as [`normalize_base_url`] stores it.
    pub base_url: String,
    /// "On my local network": the route may reach a private, loopback or link-local address,
    /// and the base URL may be plain `http`.
    pub local_network: bool,
    /// "Takes a key": the key is the secret `provider-custom-<name>`.
    pub key: bool,
    pub models: Vec<CustomModel>,
}

impl CustomProvider {
    /// The pi-ai provider id: `custom-<name>`.
    pub fn id(&self) -> String {
        format!("{CUSTOM_ID_PREFIX}{}", self.name)
    }

    /// The base URL's origin (`scheme://host[:port]`, as egress compares it); empty for a base
    /// URL that is not one (never stored).
    pub fn origin(&self) -> String {
        Url::parse(&self.base_url)
            .ok()
            .as_ref()
            .and_then(origin_of)
            .unwrap_or_default()
    }

    /// The route's path prefix: the base URL's path (as `url::Url` serializes it) plus `/`
    /// (`/v1/` for `…/v1`, `/` for a bare origin).
    pub fn path_prefix(&self) -> String {
        let path = Url::parse(&self.base_url)
            .map(|u| u.path().to_owned())
            .unwrap_or_default();
        if path.ends_with('/') {
            path
        } else {
            format!("{path}/")
        }
    }

    /// The env name pi-ai asks for the key under (Decision 7): `PIDROID_PROVIDER_` and the
    /// uppercase hex of the name's bytes. Unique per name, never a built-in's.
    pub fn env(&self) -> String {
        let hex: String = self.name.bytes().map(|b| format!("{b:02X}")).collect();
        format!("{ENV_PREFIX}{hex}")
    }

    /// Where the provider may be reached (C16): its origin under its base path, `GET` and
    /// `POST`, with its local-network switch.
    pub fn route(&self) -> ModelRoute {
        ModelRoute {
            tool: false,
            provider: self.id(),
            origin: self.origin(),
            path_prefix: Some(self.path_prefix()),
            methods: Some(vec!["GET".into(), "POST".into()]),
            local_network: self.local_network,
        }
    }

    /// Where its key may go: the secret `provider-custom-<name>`, toward the base URL's origin,
    /// in `authorization: Bearer ` (the `openai-completions` preset). Egress sends it only on
    /// the provider's route.
    pub fn binding(&self) -> SecretBinding {
        ApiPreset::OpenAiCompletions.binding(&super::secret_name(&self.id()), vec![self.origin()])
    }
}

/// `raw` as a base URL is stored (Caps "Base URL"): trimmed, parsed and checked by MCP's URL
/// rule (`http(s)`, a host, no userinfo or fragment, at most [`MAX_BASE_URL_BYTES`] before and
/// after), with
/// no query, no empty path segment and no encoded `.`, `/` or `\` in the path (the route would
/// never match one), serialized by `url::Url` (host lowercased, IDN as punycode, a default port
/// and dot segments dropped) with one trailing `/` removed. Plain `http` needs `local_network`.
pub fn normalize_base_url(raw: &str, local_network: bool) -> Result<String, ProvidersError> {
    let url = crate::mcp::config::normalized_url(raw)
        .filter(|u| u.query().is_none() && base_path_ok(u.path()))
        .ok_or_else(|| ProvidersError::Invalid(URL_RULE.into()))?;
    if url.scheme() != "https" && !local_network {
        return invalid(HTTP_RULE);
    }
    let mut s = String::from(url);
    if s.ends_with('/') {
        s.pop();
    }
    Ok(s)
}

/// A base path a route can match: no `//` and no encoded `.`, `/` or `\` (any case).
pub(crate) fn base_path_ok(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    !path.contains("//") && !["%2e", "%2f", "%5c"].iter().any(|e| lower.contains(e))
}

/// Refuses a key that is empty, over [`MAX_KEY_BYTES`] or not visible ASCII. The message never
/// contains it.
pub fn check_key(key: &str) -> Result<(), ProvidersError> {
    if key.is_empty() || key.len() > MAX_KEY_BYTES || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return invalid(KEY_RULE);
    }
    Ok(())
}

/// A save [`CustomStore::prepare`] checked, written by [`CustomStore::commit_prepared`].
#[derive(Debug, Clone)]
pub struct PreparedSave {
    /// The provider as it will be stored (base URL normalized, display names trimmed).
    pub provider: CustomProvider,
    /// A stored key is not this provider's after the save (C8, C18): the base URL changed, the
    /// provider no longer takes a key, or it is new (a key left by an earlier provider of the
    /// name was never entered for it).
    pub drops_key: bool,
    next: Vec<CustomProvider>,
}

/// The custom providers in `<config>/providers.json`.
#[derive(Debug)]
pub struct CustomStore {
    path: PathBuf,
    providers: Vec<CustomProvider>,
}

impl CustomStore {
    /// Reads `<config_dir>/providers.json` (no providers when absent). Another version is
    /// [`ProvidersError::Unsupported`]; anything malformed [`ProvidersError::Corrupt`].
    pub fn open(config_dir: &Path) -> Result<Self, ProvidersError> {
        let path = config_dir.join(CONFIG_FILE);
        let providers = match std::fs::File::open(&path) {
            Ok(f) => {
                let mut bytes = Vec::new();
                f.take(MAX_CONFIG_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| ProvidersError::Io(e.to_string()))?;
                parse(&bytes)?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(ProvidersError::Io(e.to_string())),
        };
        Ok(Self { path, providers })
    }

    /// The providers, in the order they were added.
    pub fn providers(&self) -> &[CustomProvider] {
        &self.providers
    }

    /// Provider `name`, if saved.
    pub fn get(&self, name: &str) -> Option<&CustomProvider> {
        self.providers.iter().find(|p| p.name == name)
    }

    /// Checks a save of `p` (`original`: `None` adds it, else it replaces provider `original`,
    /// whose name it must keep) without writing anything, in the spec's order: name; on edit,
    /// the name exists and is unchanged; base URL; plain http needs local network; the origin
    /// is no MCP server's (`mcp`, the `(origin, owner label)` of the saved servers); on local
    /// network, no built-in's (`builtins`, [`crate::providers::builtin_owners`]); the models;
    /// the caps. Custom providers may share an origin.
    pub fn prepare(
        &self,
        p: CustomProvider,
        original: Option<&str>,
        mcp: &[(String, String)],
        builtins: &[(String, String)],
    ) -> Result<PreparedSave, ProvidersError> {
        let p = check(&self.providers, p, original, mcp, builtins)?;
        let mut next = self.providers.clone();
        let drops_key = match original.and_then(|o| next.iter().position(|x| x.name == o)) {
            Some(i) => {
                let old = std::mem::replace(&mut next[i], p.clone());
                old.base_url != p.base_url || !p.key
            }
            None => {
                next.push(p.clone());
                true
            }
        };
        Ok(PreparedSave {
            provider: p,
            drops_key,
            next,
        })
    }

    /// Writes the save [`Self::prepare`] checked.
    pub fn commit_prepared(&mut self, prepared: PreparedSave) -> Result<(), ProvidersError> {
        self.commit(prepared.next)
    }

    /// Removes provider `name` and returns it.
    pub fn remove(&mut self, name: &str) -> Result<CustomProvider, ProvidersError> {
        let i = self
            .providers
            .iter()
            .position(|p| p.name == name)
            .ok_or_else(|| no_such(name))?;
        let mut next = self.providers.clone();
        let gone = next.remove(i);
        self.commit(next)?;
        Ok(gone)
    }

    fn commit(&mut self, next: Vec<CustomProvider>) -> Result<(), ProvidersError> {
        let bytes = serialize(&next);
        let io = |e: std::io::Error| ProvidersError::Io(e.to_string());
        let dir = self.path.parent().expect("providers.json has a directory");
        std::fs::create_dir_all(dir).map_err(io)?;
        let mut tmp = tempfile::Builder::new()
            .prefix(".providers-")
            .tempfile_in(dir)
            .map_err(io)?;
        tmp.write_all(&bytes).map_err(io)?;
        tmp.as_file().sync_all().map_err(io)?;
        tmp.persist(&self.path).map_err(|e| io(e.error))?;
        crate::datadir::sync_dir(dir).map_err(io)?;
        self.providers = next;
        Ok(())
    }
}

fn no_such(name: &str) -> ProvidersError {
    ProvidersError::Invalid(format!(
        "No custom provider is named {}",
        crate::mcp::config::shown(name)
    ))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    version: u32,
    providers: Vec<CustomProvider>,
}

fn serialize(providers: &[CustomProvider]) -> Vec<u8> {
    serde_json::to_vec(&Stored {
        version: CONFIG_VERSION,
        providers: providers.to_vec(),
    })
    .expect("the store serializes")
}

/// Checks a `providers.json`'s bytes as [`CustomStore::open`] would (a restore checks the
/// archive's).
pub(crate) fn check_config(bytes: &[u8]) -> Result<(), ProvidersError> {
    parse(bytes).map(|_| ())
}

/// Parses a `providers.json`, checking the version first, then every provider against the save
/// rules (each stored normalized).
fn parse(bytes: &[u8]) -> Result<Vec<CustomProvider>, ProvidersError> {
    let corrupt = |why: String| ProvidersError::Corrupt(why);
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(corrupt(format!("over {MAX_CONFIG_BYTES} bytes")));
    }
    let v: Value = serde_json::from_slice(bytes).map_err(|e| corrupt(e.to_string()))?;
    match v.get("version").and_then(Value::as_u64) {
        Some(n) if n == u64::from(CONFIG_VERSION) => {}
        Some(n) => {
            return Err(ProvidersError::Unsupported(
                u32::try_from(n).unwrap_or(u32::MAX),
            ))
        }
        None => return Err(corrupt("no version".into())),
    }
    let stored: Stored = serde_json::from_value(v).map_err(|e| corrupt(e.to_string()))?;
    let mut out: Vec<CustomProvider> = Vec::new();
    for p in stored.providers {
        let checked = check(&out, p.clone(), None, &[], &[]).map_err(|e| corrupt(e.to_string()))?;
        if checked != p {
            return Err(corrupt(format!(
                "provider {} is not stored normalized",
                crate::mcp::config::shown(&p.name)
            )));
        }
        out.push(checked);
    }
    Ok(out)
}

/// `p` checked against the save rules, `mcp` and `builtins`, normalized (see
/// [`CustomStore::prepare`] for the order).
fn check(
    providers: &[CustomProvider],
    mut p: CustomProvider,
    original: Option<&str>,
    mcp: &[(String, String)],
    builtins: &[(String, String)],
) -> Result<CustomProvider, ProvidersError> {
    if !valid_name(&p.name) {
        return invalid(NAME_RULE);
    }
    match original {
        None => {
            if providers.iter().any(|x| x.name == p.name) {
                return invalid(format!("Another custom provider is named {}", p.name));
            }
        }
        Some(o) => {
            if !providers.iter().any(|x| x.name == o) {
                return Err(no_such(o));
            }
            if o != p.name {
                return invalid(NAME_FIXED);
            }
        }
    }
    p.base_url = normalize_base_url(&p.base_url, p.local_network)?;
    let origin = p.origin();
    if let Some((_, owner)) = mcp.iter().find(|(o, _)| *o == origin) {
        return invalid(taken_text(owner));
    }
    if p.local_network {
        if let Some((_, row)) = builtins.iter().find(|(o, _)| *o == origin) {
            return invalid(local_network_text(row));
        }
    }
    for i in 0..p.models.len() {
        check_model(&mut p.models[i])?;
        let id = &p.models[i].id;
        if p.models[..i].iter().any(|x| x.id == *id) {
            return invalid(format!("Another model has the id {id}"));
        }
    }
    if original.is_none() && providers.len() >= MAX_CUSTOM_PROVIDERS {
        return invalid(format!("At most {MAX_CUSTOM_PROVIDERS} custom providers"));
    }
    if p.models.len() > MAX_CUSTOM_MODELS {
        return invalid(format!("At most {MAX_CUSTOM_MODELS} models"));
    }
    Ok(p)
}

/// The refusal of a save on an origin `owner` uses; `owner` is `MCP server <name>` (or, for an
/// MCP save, a provider's name).
pub(crate) fn taken_text(owner: &str) -> String {
    format!("{owner} already uses this server; use it, or change the URL")
}

/// The refusal of local network on a built-in row's server.
pub(crate) fn local_network_text(row: &str) -> String {
    format!("On my local network can't be used with {row}'s server")
}

/// Checks model `m`, trimming its display name (an empty one is none).
fn check_model(m: &mut CustomModel) -> Result<(), ProvidersError> {
    if !valid_model_id(&m.id) {
        return invalid(MODEL_ID_RULE);
    }
    if let Some(name) = m.name.take() {
        let name = name.trim();
        if name.chars().count() > MAX_MODEL_DISPLAY_CHARS || name.chars().any(card_unsafe) {
            return invalid(DISPLAY_RULE);
        }
        m.name = (!name.is_empty()).then(|| name.to_owned());
    }
    if m.context_window
        .is_some_and(|c| !CONTEXT_WINDOWS.contains(&c))
    {
        return invalid(CONTEXT_RULE);
    }
    if let Some(input) = &m.input {
        if !matches!(input.as_slice(), [t] if t == "text")
            && !matches!(input.as_slice(), [t, i] if t == "text" && i == "image")
        {
            return invalid(INPUT_RULE);
        }
    }
    Ok(())
}

/// `^[A-Za-z0-9_-]{1,32}$`.
pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_origin_config_passes_check() {
        let one = |n: &str| {
            format!(
                r#"{{"name":"{n}","baseUrl":"https://a.example/v1","localNetwork":false,"key":false,"models":[]}}"#
            )
        };
        let bytes = format!(r#"{{"version":1,"providers":[{},{}]}}"#, one("a"), one("c"));
        assert!(check_config(bytes.as_bytes()).is_ok());
    }

    #[test]
    fn keys() {
        assert!(check_key("sk-1").is_ok());
        assert!(check_key(&"k".repeat(MAX_KEY_BYTES)).is_ok());
        for bad in ["", "a b", "a\tb", "é", &"k".repeat(MAX_KEY_BYTES + 1)] {
            assert_eq!(
                check_key(bad),
                Err(ProvidersError::Invalid(KEY_RULE.into())),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn display_names_trimmed() {
        let mut m = CustomModel {
            id: "m".into(),
            name: Some("  LLaVA ".into()),
            context_window: None,
            input: None,
        };
        check_model(&mut m).unwrap();
        assert_eq!(m.name.as_deref(), Some("LLaVA"));
        m.name = Some("   ".into());
        check_model(&mut m).unwrap();
        assert_eq!(m.name, None);
        m.input = Some(vec!["image".into()]);
        assert_eq!(check_model(&mut m), invalid(INPUT_RULE));
    }
}
