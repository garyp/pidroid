//! Secrets (spec §7.3, OD-25, OD-30): sealed at rest in one file, never handed to JS.
//!
//! JS only ever sees `pidroid-secret:<name>`; egress substitutes the value into the bound
//! header for the bound origins ([`check_and_substitute`](crate::egress::check_and_substitute)).
//!
//! Every secret lives in `<data>/keys/secrets.sealed` (ruling O7), a JSON map from name to the
//! base64 of `JSON {binding, credential}` sealed by a [`SecretCipher`] with the name as
//! associated data: the binding is authenticated with the credential, and an entry copied under
//! another name does not open. Each change replaces the whole file atomically (write, fsync,
//! rename).
//!
//! A credential has a kind (C20): `{"kind":"api_key","key"}`, the only kind this build writes,
//! or `{"kind":"oauth",...}` ([`OAuthCredential`]), defined so a later sign-in needs no format
//! change; this build parses it but treats it as no credential (egress gets no value for it).
//!
//! A secrets file that cannot be read or opened (corrupt, another format, a lost key) blocks
//! `set` and agent start; it is never overwritten. To recover, delete the file and set the
//! secrets again.
//!
//! Nothing in the file detects a rollback to an older copy (an old value or binding). Backup
//! is what could bring one back, and Android's makes none: `android:allowBackup="false"`, and
//! its `dataExtractionRules` exclude every domain for both cloud backup and device transfer.
//! The key is wrapped by a Keystore key that cannot be opened on another device, so a copy of
//! this file does not open elsewhere. PiDroid's own export carries credentials only when the
//! user asks, and a restore never replaces one the device has ([`crate::export`]).

mod cipher;
mod file;
mod presets;

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use reqwest::header::{HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use url::Url;
use zeroize::Zeroizing;

use crate::egress::{origin_of, AuthSlot, SecretBinding, MAX_AUTH_SLOTS, PLACEHOLDER_MARKER};
use crate::policy::{AuditEvent, AuditKind, AuditSink};

#[cfg(target_os = "android")]
pub(crate) use cipher::key_file_head;
pub use cipher::{FileKeyCipher, KeyWrapper, PlainKey, KEY_FILE, KEY_FILE_FORMAT};
pub use file::FORMAT as SECRETS_FORMAT;
pub use presets::ApiPreset;

/// The sealed secrets file's name inside the keys directory.
pub const SECRETS_FILE: &str = "secrets.sealed";

/// Longest secret name; egress names at most this many characters of a placeholder in errors.
const MAX_NAME_LEN: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("cipher: {0}")]
    Cipher(String),
    #[error("invalid binding: {0}")]
    InvalidBinding(String),
    #[error("io: {0}")]
    Io(String),
}

/// Seals and opens secret values. `aad` is authenticated, not encrypted: opening with a
/// different `aad` than sealing fails. Opened plaintext is zeroized when dropped.
pub trait SecretCipher: Send + Sync {
    fn seal(&self, plain: &[u8], aad: &[u8]) -> Result<Vec<u8>, SecretError>;
    fn open(&self, sealed: &[u8], aad: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecretError>;
}

/// A stored credential (C20), tagged by `kind`. `Debug` is by hand: no secret prints (C22).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Credential {
    /// A key the user entered, or one a sign-in created (OpenRouter).
    ApiKey { key: Zeroizing<String> },
    /// An OAuth sign-in's tokens.
    Oauth(OAuthCredential),
}

impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ApiKey { .. } => f.debug_struct("ApiKey").field("key", &REDACTED).finish(),
            Self::Oauth(c) => f.debug_tuple("Oauth").field(c).finish(),
        }
    }
}

/// A check of the stored credential, run under the write lock (`None`: no entry).
type Keep<'a> = Box<dyn FnOnce(Option<&Credential>) -> bool + 'a>;

/// What `Debug` prints in place of a secret.
struct Redacted;
const REDACTED: Redacted = Redacted;

impl std::fmt::Debug for Redacted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

/// An OAuth sign-in's tokens (C20; upstream pi-ai `OAuthCredential`, `dist/auth/types.d.ts`
/// L15–30): the access and refresh tokens, the access token's expiry, and non-secret details.
/// `Debug` is by hand: the tokens print as `<redacted>` (C22).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OAuthCredential {
    /// The auth method's id in the provider's row.
    pub method: String,
    pub access: Zeroizing<String>,
    pub refresh: Zeroizing<String>,
    /// When `access` expires, in ms since the Unix epoch.
    pub expires_ms: i64,
    pub account: Option<OAuthAccount>,
    pub scopes: Option<Vec<String>>,
    /// Non-secret per-credential values a flow needs (an enterprise domain, an account id).
    pub meta: Option<BTreeMap<String, String>>,
}

impl std::fmt::Debug for OAuthCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthCredential")
            .field("method", &self.method)
            .field("access", &REDACTED)
            .field("refresh", &REDACTED)
            .field("expires_ms", &self.expires_ms)
            .field("account", &self.account)
            .field("scopes", &self.scopes)
            .field("meta", &self.meta)
            .finish()
    }
}

impl OAuthCredential {
    /// The shape a sign-in leaves when its refresh was refused for good (C20): no tokens, so
    /// nothing is sent, and the registry reports `Sign in again`. Keeps `meta`.
    pub fn expired_shape(method: &str, meta: Option<BTreeMap<String, String>>) -> Self {
        Self {
            method: method.to_string(),
            access: Zeroizing::new(String::new()),
            refresh: Zeroizing::new(String::new()),
            expires_ms: 0,
            account: None,
            scopes: None,
            meta,
        }
    }

    /// Whether this sign-in gives no access: no access token, as in the expired shape (Phase 5
    /// D16). An access token without a refresh token is usable until the server refuses it (an
    /// MCP server need not issue a refresh token); renewing one is the refresher's concern.
    fn is_expired(&self) -> bool {
        self.access.is_empty()
    }
}

/// Who signed in, as the provider names them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OAuthAccount {
    pub id: Option<String>,
    pub label: Option<String>,
}

/// The kind of a stored [`Credential`], without its secrets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialKind {
    ApiKey,
    Oauth,
}

impl Credential {
    pub fn kind(&self) -> CredentialKind {
        match self {
            Self::ApiKey { .. } => CredentialKind::ApiKey,
            Self::Oauth(_) => CredentialKind::Oauth,
        }
    }
}

/// A stored credential's kind and whether it needs a new sign-in. Never a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CredentialState {
    pub kind: CredentialKind,
    /// An `Oauth` entry with an empty access token (the expired shape).
    pub expired: bool,
}

impl Credential {
    /// The kind and expiry, without the secrets.
    pub fn state(&self) -> CredentialState {
        CredentialState {
            kind: self.kind(),
            expired: matches!(self, Self::Oauth(c) if c.is_expired()),
        }
    }
}

/// What a backup writes as the access token it leaves out: an empty one reads as "sign in
/// again" ([`OAuthCredential::expired_shape`]), and this one is renewed before it is used.
const ACCESS_NOT_BACKED_UP: &str = "pidroid-access-token-not-backed-up";

/// The most a backup's credentials may take.
pub(crate) const MAX_BACKUP_BYTES: usize = 1 << 20;

/// What one entry seals.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    binding: SecretBinding,
    credential: Credential,
}

/// The secrets in the sealed file.
pub struct SecretStore {
    path: PathBuf,
    cipher: Arc<dyn SecretCipher>,
    audit: Arc<dyn AuditSink>,
    /// Serializes read-modify-write of the file. Only one process holds the data directory.
    write: Mutex<()>,
}

impl SecretStore {
    /// The store kept in the file at `path`. A missing file holds no secrets; nothing is read
    /// until the first call. A temp file left by a crashed write is removed.
    pub fn open(path: PathBuf, cipher: Arc<dyn SecretCipher>, audit: Arc<dyn AuditSink>) -> Self {
        file::remove_stale_temp(&path);
        Self {
            path,
            cipher,
            audit,
            write: Mutex::new(()),
        }
    }

    /// Stores (or replaces) secret `binding.name` as the API key `value`, and audits
    /// `SecretChanged`. Errors never contain `value`.
    pub fn set(&self, binding: SecretBinding, value: &str) -> Result<(), SecretError> {
        self.store(binding, value, false)
    }

    /// Stores `credential` of any kind under `binding.name`, in place of any entry of that name,
    /// validated and with origins normalized as [`Self::set`] does, and audits `SecretChanged`.
    pub fn put_credential(
        &self,
        binding: SecretBinding,
        credential: Credential,
    ) -> Result<(), SecretError> {
        let binding = prepare(binding, &credential)?;
        self.write_entry(binding, credential)
    }

    /// Test-only: [`Self::put_credential`].
    #[cfg(feature = "test-hooks")]
    pub fn debug_put_credential(
        &self,
        binding: SecretBinding,
        credential: Credential,
    ) -> Result<(), SecretError> {
        self.put_credential(binding, credential)
    }

    /// Opens the one entry `name`: its binding and credential, `None` when absent.
    pub(crate) fn credential(
        &self,
        name: &str,
    ) -> Result<Option<(SecretBinding, Credential)>, SecretError> {
        let entries = file::read_entries(&self.path)?;
        let Some(entry) = entries.get(name) else {
            return Ok(None);
        };
        let e = self.open_entry(name, entry)?;
        Ok(Some((e.binding, e.credential)))
    }

    /// Test-only: [`Self::credential`].
    #[cfg(feature = "test-hooks")]
    pub fn credential_for_test(
        &self,
        name: &str,
    ) -> Result<Option<(SecretBinding, Credential)>, SecretError> {
        self.credential(name)
    }

    /// Test-only: [`Self::replace_if`].
    #[cfg(feature = "test-hooks")]
    pub fn replace_if_for_test(
        &self,
        binding: SecretBinding,
        new: Credential,
        keep: impl FnOnce(Option<&Credential>) -> bool,
    ) -> Result<bool, SecretError> {
        self.replace_if(binding, new, keep)
    }

    /// Under the write lock, reads the entry `binding.name`, asks `keep` about its credential
    /// (`None` when absent) and writes `new` only when `keep` says so. Returns whether it wrote.
    /// Validates and normalizes as [`Self::put_credential`]; audits only when it wrote.
    pub(crate) fn replace_if(
        &self,
        binding: SecretBinding,
        new: Credential,
        keep: impl FnOnce(Option<&Credential>) -> bool,
    ) -> Result<bool, SecretError> {
        let binding = prepare(binding, &new)?;
        self.write_entry_if(binding, new, Some(Box::new(keep)))
    }

    /// [`Self::set`] for a server the user marked as on their local network (an MCP server's
    /// "On my local network", plan 2e decision 10): its origins may be plain `http` on any
    /// host, as upstream's credential rule allows for a local server.
    pub fn set_on_local_network(
        &self,
        binding: SecretBinding,
        value: &str,
    ) -> Result<(), SecretError> {
        self.store(binding, value, true)
    }

    fn store(
        &self,
        mut binding: SecretBinding,
        value: &str,
        local_network: bool,
    ) -> Result<(), SecretError> {
        validate(&binding, value, local_network)?;
        // Stored as bare origins: no userinfo, path or default port.
        binding.origins = binding
            .origins
            .iter()
            .filter_map(|o| normalized_origin(o))
            .collect();
        let key = Zeroizing::new(value.to_string());
        self.write_entry(binding, Credential::ApiKey { key })
    }

    /// Seals `{binding, credential}` under `binding.name`, replacing the file, and audits
    /// `SecretChanged`.
    fn write_entry(
        &self,
        binding: SecretBinding,
        credential: Credential,
    ) -> Result<(), SecretError> {
        self.write_entry_if(binding, credential, None).map(|_| ())
    }

    /// The one write path: seals the entry under `binding.name` (the name is its AAD), then,
    /// under the write lock, writes it unless `keep` is given and refuses the entry now stored
    /// (`None` when absent). Audits `SecretChanged` once the rename has happened, durable or not,
    /// and only then. Returns whether it wrote.
    fn write_entry_if(
        &self,
        binding: SecretBinding,
        credential: Credential,
        keep: Option<Keep<'_>>,
    ) -> Result<bool, SecretError> {
        let name = binding.name.clone();
        let entry = Entry {
            binding,
            credential,
        };
        let plain = Zeroizing::new(serde_json::to_vec(&entry).expect("entries serialize"));
        drop(entry);
        let sealed = self.cipher.seal(&plain, name.as_bytes())?;
        let synced = {
            let _guard = self.write.lock().unwrap_or_else(|e| e.into_inner());
            let mut entries = file::read_entries(&self.path)?;
            if let Some(keep) = keep {
                let current = match entries.get(&name) {
                    Some(e) => Some(self.open_entry(&name, e)?.credential),
                    None => None,
                };
                if !keep(current.as_ref()) {
                    return Ok(false);
                }
            }
            entries.insert(name.clone(), STANDARD.encode(sealed));
            file::replace(&self.path, &file::encode(entries))?;
            file::sync_dir(&self.path)
        };
        self.audit(name, false);
        synced.map(|()| true)
    }

    /// Deletes secret `name` and audits `SecretChanged`. Removing a name that is not stored
    /// does nothing.
    pub fn remove(&self, name: &str) -> Result<(), SecretError> {
        let synced = {
            let _guard = self.write.lock().unwrap_or_else(|e| e.into_inner());
            let mut entries = file::read_entries(&self.path)?;
            if entries.remove(name).is_none() {
                return Ok(());
            }
            file::replace(&self.path, &file::encode(entries))?;
            file::sync_dir(&self.path)
        };
        self.audit(name.to_string(), true);
        synced
    }

    /// Every binding with its credential's state, by name. Never values: bindings are sealed
    /// with their credentials, so this opens each entry, and the credential is dropped
    /// (zeroized) once its state is read.
    pub fn list(&self) -> Result<Vec<(SecretBinding, CredentialState)>, SecretError> {
        file::read_entries(&self.path)?
            .into_iter()
            .map(|(name, entry)| {
                let e = self.open_entry(&name, &entry)?;
                Ok((e.binding, e.credential.state()))
            })
            .collect()
    }

    /// Every binding with its opened value, by name, for egress: an API key's key, an `oauth`
    /// entry's access token (Decision 4). An expired `oauth` entry (no access token: the
    /// expired shape) is listed with an empty value: egress never sends an empty value, and its
    /// token source refuses the placeholder `sign_in_expired` (C5). So is a built-in provider's
    /// sign-in without a refresh token, whatever access token it still holds, as its refresher
    /// refuses it (2h Task 2 deferred finding); an MCP sign-in without one is usable (D16).
    pub(crate) fn bindings_with_values(&self) -> Result<Vec<(SecretBinding, String)>, SecretError> {
        let mut out = Vec::new();
        for (name, entry) in file::read_entries(&self.path)? {
            let e = self.open_entry(&name, &entry)?;
            let value = match &e.credential {
                Credential::ApiKey { key } => key.to_string(),
                Credential::Oauth(c)
                    if c.is_expired()
                        || (c.refresh.is_empty()
                            && c.method != crate::mcp::oauth::MCP_OAUTH_METHOD) =>
                {
                    String::new()
                }
                Credential::Oauth(c) => c.access.to_string(),
            };
            out.push((e.binding, value));
        }
        Ok(out)
    }

    /// Every credential as a backup carries it (a JSON array of `{binding, credential}`): a
    /// sign-in with a refresh token is written without its access token, which is fetched again.
    pub fn exportable(&self) -> Result<Zeroizing<Vec<u8>>, SecretError> {
        let mut out = Vec::new();
        for (name, entry) in file::read_entries(&self.path)? {
            let mut e = self.open_entry(&name, &entry)?;
            if let Credential::Oauth(c) = &mut e.credential {
                if !c.refresh.is_empty() {
                    c.access = Zeroizing::new(ACCESS_NOT_BACKED_UP.into());
                    c.expires_ms = 0;
                }
            }
            out.push(e);
        }
        Ok(Zeroizing::new(
            serde_json::to_vec(&out).expect("entries serialize"),
        ))
    }

    /// Writes to `staged` the secrets file with each of `add` whose name it does not hold, and
    /// returns those names. The live file is not changed; an entry of it that does not open
    /// is an error.
    pub(crate) fn write_merged(
        &self,
        add: Vec<Entry>,
        staged: &Path,
    ) -> Result<Vec<String>, SecretError> {
        let _guard = self.write.lock().unwrap_or_else(|e| e.into_inner());
        let mut entries = file::read_entries(&self.path)?;
        for (name, entry) in &entries {
            self.open_entry(name, entry)?;
        }
        let mut added = Vec::new();
        for e in add {
            let name = e.binding.name.clone();
            if entries.contains_key(&name) {
                continue;
            }
            let plain = Zeroizing::new(serde_json::to_vec(&e).expect("entries serialize"));
            let sealed = self.cipher.seal(&plain, name.as_bytes())?;
            entries.insert(name.clone(), STANDARD.encode(sealed));
            added.push(name);
        }
        file::replace(staged, &file::encode(entries))?;
        Ok(added)
    }

    /// Every secret value the store holds, as `(label, value)`: an API key, an OAuth sign-in's
    /// access token and its refresh token (never the empty ones). The label names the secret
    /// (`<name>`, `<name> (refresh token)`), never its value. For the bug report's redaction
    /// ([`crate::ui::export_bug`]), which replaces these values wherever stored text holds them.
    pub(crate) fn secret_values(&self) -> Result<Vec<(String, String)>, SecretError> {
        let mut out = Vec::new();
        for (name, entry) in file::read_entries(&self.path)? {
            let e = self.open_entry(&name, &entry)?;
            match &e.credential {
                Credential::ApiKey { key } => out.push((name.clone(), key.to_string())),
                Credential::Oauth(c) => {
                    out.push((name.clone(), c.access.to_string()));
                    out.push((format!("{name} (refresh token)"), c.refresh.to_string()));
                }
            }
        }
        out.retain(|(_, v)| !v.is_empty());
        Ok(out)
    }

    /// Test-only: [`Self::bindings_with_values`].
    #[cfg(feature = "test-hooks")]
    pub fn bindings_with_values_for_test(
        &self,
    ) -> Result<Vec<(SecretBinding, String)>, SecretError> {
        self.bindings_with_values()
    }

    /// Opens the entry stored under `name`. One sealed for another name, whose binding names
    /// another secret, or that is not a format-3 entry (an unknown credential kind, a field
    /// this build does not know) is [`SecretError::Cipher`]; the last says to clear PiDroid's
    /// storage, as an older file does.
    fn open_entry(&self, name: &str, entry: &str) -> Result<Entry, SecretError> {
        let plain = self.open_plain(name, entry)?;
        let e: Entry = serde_json::from_slice(&plain).map_err(|_| {
            bad_entry(
                name,
                "sealed entry is not one this build reads (an unknown credential kind or \
                 layout); clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage) \
                 and start again",
            )
        })?;
        check_name(name, &e.binding)?;
        Ok(e)
    }

    /// The opened plaintext of the base64 entry stored under `name`.
    fn open_plain(&self, name: &str, entry: &str) -> Result<Zeroizing<Vec<u8>>, SecretError> {
        let sealed = STANDARD
            .decode(entry)
            .map_err(|_| bad_entry(name, "entry is not base64"))?;
        self.cipher.open(&sealed, name.as_bytes())
    }

    fn audit(&self, name: String, removed: bool) {
        self.audit.record(AuditEvent {
            ext: None,
            kind: AuditKind::SecretChanged { name, removed },
        });
    }
}

fn bad_entry(name: &str, what: &str) -> SecretError {
    SecretError::Cipher(format!("secret {name:?}: {what}"))
}

/// Refuses an entry whose binding names another secret than the one it is stored under.
fn check_name(name: &str, binding: &SecretBinding) -> Result<(), SecretError> {
    if binding.name != name {
        return Err(bad_entry(name, "binding names another secret"));
    }
    Ok(())
}

/// Validates `credential` under `binding` and returns the binding with bare origins. The expired
/// shape (an `oauth` with no tokens) is valid; an empty API key is not.
fn prepare(binding: SecretBinding, credential: &Credential) -> Result<SecretBinding, SecretError> {
    prepare_for(binding, credential, false)
}

/// The entries of a backup's credentials ([`SecretStore::exportable`]), each validated as a
/// saved one is. An API key may have a plain `http` origin, as the user may have saved one for
/// a server on their local network; a sign-in may not.
pub(crate) fn parse_backup(bytes: &[u8]) -> Result<Vec<Entry>, SecretError> {
    let invalid = |m: &str| SecretError::InvalidBinding(format!("the backup's keys: {m}"));
    let entries: Vec<Entry> =
        serde_json::from_slice(bytes).map_err(|_| invalid("not a list of credentials"))?;
    let mut names = std::collections::BTreeSet::new();
    entries
        .into_iter()
        .map(|e| {
            if !names.insert(e.binding.name.clone()) {
                return Err(invalid("a name is there twice"));
            }
            let local_network = matches!(e.credential, Credential::ApiKey { .. });
            let binding = prepare_for(e.binding, &e.credential, local_network)?;
            Ok(Entry {
                binding,
                credential: e.credential,
            })
        })
        .collect()
}

impl Entry {
    pub(crate) fn name(&self) -> &str {
        &self.binding.name
    }
}

fn prepare_for(
    mut binding: SecretBinding,
    credential: &Credential,
    local_network: bool,
) -> Result<SecretBinding, SecretError> {
    if let Credential::Oauth(c) = credential {
        // The credential's method is the binding's: the registry counts it by the binding.
        if c.method != binding.method {
            return Err(SecretError::InvalidBinding(format!(
                "secret {:?}: the sign-in method {:?} is not the binding's {:?}",
                binding.name, c.method, binding.method
            )));
        }
        // An MCP sign-in lives only under an MCP server's secret, and an MCP server's secret
        // holds no other sign-in (Phase 5).
        let mcp_secret = binding.name.starts_with("mcp-");
        let mcp_method = c.method == crate::mcp::oauth::MCP_OAUTH_METHOD;
        if mcp_secret != mcp_method {
            return Err(SecretError::InvalidBinding(format!(
                "secret {:?}: the sign-in method {:?} is not one for this secret",
                binding.name, c.method
            )));
        }
    }
    match credential {
        Credential::ApiKey { key } => validate(&binding, key, local_network)?,
        Credential::Oauth(c)
            if c.access.is_empty() && c.refresh.is_empty() && c.expires_ms == 0 =>
        {
            // Validate the shape of the binding with a stand-in value; no token is stored.
            validate(&binding, "-", local_network)?
        }
        Credential::Oauth(c) => validate(&binding, &c.access, local_network)?,
    }
    binding.origins = binding
        .origins
        .iter()
        .filter_map(|o| normalized_origin(o))
        .collect();
    Ok(binding)
}

/// Refuses a binding egress could not apply as written, or a value that cannot be sent in a
/// header. Messages name the binding, never the value. `local_network`: plain `http` origins
/// are allowed ([`SecretStore::set_on_local_network`]).
fn validate(b: &SecretBinding, value: &str, local_network: bool) -> Result<(), SecretError> {
    let invalid = |m: String| Err(SecretError::InvalidBinding(m));
    let name_ok = !b.name.is_empty()
        && b.name.len() <= MAX_NAME_LEN
        && b.name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'));
    if !name_ok {
        return invalid(format!(
            "name {:?} must be 1-{MAX_NAME_LEN} of A-Z a-z 0-9 _ - .",
            b.name
        ));
    }
    if b.origins.is_empty() {
        return invalid(format!("secret {:?} has no origins", b.name));
    }
    for o in &b.origins {
        if normalized_origin(o).is_none() {
            return invalid(format!("origin {o:?} is not an http(s) origin"));
        }
        // Over plain http the key would cross the network in the clear.
        let https = Url::parse(o).is_ok_and(|u| u.scheme() == "https");
        if !https && !local_network && !crate::egress::is_loopback_origin(o) {
            return invalid(format!("origin {o:?} must be https (or loopback)"));
        }
    }
    if b.auths.is_empty() || b.auths.len() > MAX_AUTH_SLOTS {
        return invalid(format!(
            "secret {:?} needs 1-{MAX_AUTH_SLOTS} header slots, not {}",
            b.name,
            b.auths.len()
        ));
    }
    check_slots(&b.auths).map_err(SecretError::InvalidBinding)?;
    for slot in &b.auths {
        if value.trim().is_empty()
            || HeaderValue::from_str(&format!("{}{value}", slot.prefix)).is_err()
        {
            return invalid(format!(
                "the value of {:?} is blank or not a valid header value",
                b.name
            ));
        }
    }
    Ok(())
}

/// Refuses header slots egress could not apply as written.
pub(crate) fn check_slots(auths: &[AuthSlot]) -> Result<(), String> {
    for (i, slot) in auths.iter().enumerate() {
        if HeaderName::from_bytes(slot.header.as_bytes()).is_err() {
            return Err(format!("header {:?} is not a header name", slot.header));
        }
        // Two slots may share a header only when neither prefix starts the other, so a header value
        // matches at most one slot (`Bearer ` beside `Basic `).
        if auths[..i].iter().any(|s| {
            s.header.eq_ignore_ascii_case(&slot.header)
                && (s.prefix.starts_with(&slot.prefix) || slot.prefix.starts_with(&s.prefix))
        }) {
            return Err(format!(
                "header {:?} is in two slots with overlapping prefixes",
                slot.header
            ));
        }
        if slot.prefix.contains(PLACEHOLDER_MARKER) || HeaderValue::from_str(&slot.prefix).is_err()
        {
            return Err(format!("prefix {:?} is not allowed", slot.prefix));
        }
    }
    Ok(())
}

/// `scheme://host[:port]` of an http(s) origin string, default port dropped.
fn normalized_origin(o: &str) -> Option<String> {
    origin_of(&Url::parse(o).ok()?)
}
