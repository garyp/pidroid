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
//! is what could bring one back, and the app allows none: `android:allowBackup="false"`, and
//! its `dataExtractionRules` exclude every domain for both cloud backup and device transfer.
//! The key is wrapped by a Keystore key that cannot be opened on another device, so a copy
//! restored elsewhere does not open either.

mod cipher;
mod file;
mod presets;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use reqwest::header::{HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use url::Url;
use zeroize::Zeroizing;

use crate::egress::{origin_of, SecretBinding, MAX_AUTH_SLOTS, PLACEHOLDER_MARKER};
use crate::policy::{AuditEvent, AuditKind, AuditSink};

#[cfg(target_os = "android")]
pub(crate) use cipher::key_file_head;
pub use cipher::{FileKeyCipher, KeyWrapper, PlainKey, KEY_FILE, KEY_FILE_FORMAT};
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

/// A stored credential (C20), tagged by `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Credential {
    /// A key the user entered: the only kind this build writes.
    ApiKey { key: Zeroizing<String> },
    /// An OAuth sign-in's tokens (a later phase); parsed, never written, never sent.
    Oauth(OAuthCredential),
}

/// An OAuth sign-in's tokens (C20; upstream pi-ai `OAuthCredential`, `dist/auth/types.d.ts`
/// L15–30): the access and refresh tokens, the access token's expiry, and non-secret details.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

/// What one entry seals.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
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

    /// Test-only (plan Decision 16): stores `credential` of any kind, as [`Self::set`] does an API
    /// key. No other API writes an `oauth` credential in 2g.
    #[cfg(feature = "test-hooks")]
    pub fn debug_put_credential(
        &self,
        binding: SecretBinding,
        credential: Credential,
    ) -> Result<(), SecretError> {
        let value = match &credential {
            Credential::ApiKey { key } => key.as_str(),
            Credential::Oauth(c) => c.access.as_str(),
        };
        validate(&binding, value, false)?;
        self.write_entry(binding, credential)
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
            entries.insert(name.clone(), STANDARD.encode(sealed));
            file::replace(&self.path, &file::encode(entries))?;
            file::sync_dir(&self.path)
        };
        // The file changed once the rename succeeded, durable or not: audit it either way.
        self.audit(name, false);
        synced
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

    /// Every binding with its credential's kind, by name. Never values: bindings are sealed with
    /// their credentials, so this opens each entry, and the credential is dropped (zeroized)
    /// once its kind is read.
    pub fn list(&self) -> Result<Vec<(SecretBinding, CredentialKind)>, SecretError> {
        file::read_entries(&self.path)?
            .into_iter()
            .map(|(name, entry)| {
                let e = self.open_entry(&name, &entry)?;
                Ok((e.binding, e.credential.kind()))
            })
            .collect()
    }

    /// Every API key binding with its opened key, by name, for egress. An `oauth` entry is no
    /// credential in this build (plan Decision 16): left out, so its placeholder is refused.
    pub(crate) fn bindings_with_values(&self) -> Result<Vec<(SecretBinding, String)>, SecretError> {
        let mut out = Vec::new();
        for (name, entry) in file::read_entries(&self.path)? {
            let e = self.open_entry(&name, &entry)?;
            if let Credential::ApiKey { key } = e.credential {
                out.push((e.binding, key.to_string()));
            }
        }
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
    /// this build does not know) is [`SecretError::Cipher`]; the last says to delete the data
    /// directory, as an older file does (no migration before release).
    fn open_entry(&self, name: &str, entry: &str) -> Result<Entry, SecretError> {
        let plain = self.open_plain(name, entry)?;
        let e: Entry = serde_json::from_slice(&plain).map_err(|_| {
            bad_entry(
                name,
                "sealed entry is not one this build reads (an unknown credential kind or \
                 layout); there is no migration before release, so delete the data directory \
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
    for (i, slot) in b.auths.iter().enumerate() {
        if HeaderName::from_bytes(slot.header.as_bytes()).is_err() {
            return invalid(format!("header {:?} is not a header name", slot.header));
        }
        if b.auths[..i]
            .iter()
            .any(|s| s.header.eq_ignore_ascii_case(&slot.header))
        {
            return invalid(format!("header {:?} is in two slots", slot.header));
        }
        if slot.prefix.contains(PLACEHOLDER_MARKER) || HeaderValue::from_str(&slot.prefix).is_err()
        {
            return invalid(format!("prefix {:?} is not allowed", slot.prefix));
        }
        if value.is_empty() || HeaderValue::from_str(&format!("{}{value}", slot.prefix)).is_err() {
            return invalid(format!(
                "the value of {:?} is empty or not a valid header value",
                b.name
            ));
        }
    }
    Ok(())
}

/// `scheme://host[:port]` of an http(s) origin string, default port dropped.
fn normalized_origin(o: &str) -> Option<String> {
    origin_of(&Url::parse(o).ok()?)
}
