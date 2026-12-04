//! Secrets (spec §7.3, OD-25, OD-30): sealed at rest in one file, never handed to JS.
//!
//! JS only ever sees `pidroid-secret:<name>`; egress substitutes the value into the bound
//! header for the bound origins ([`check_and_substitute`](crate::egress::check_and_substitute)).
//!
//! Every secret lives in `<data>/keys/secrets.sealed` (ruling O7), a JSON map from name to the
//! base64 of `JSON {binding, value}` sealed by a [`SecretCipher`] with the name as associated
//! data: the binding is authenticated with the value, and an entry copied under another name
//! does not open. Each change replaces the whole file atomically (write, fsync, rename).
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

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use reqwest::header::{HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use url::Url;
use zeroize::Zeroizing;

use crate::egress::{origin_of, SecretBinding, PLACEHOLDER_MARKER};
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

/// What one entry seals.
#[derive(Deserialize)]
struct Entry {
    binding: SecretBinding,
    value: String,
}

/// [`Entry`] borrowed for sealing, so the value is not copied outside the zeroized buffer.
#[derive(Serialize)]
struct EntryRef<'a> {
    binding: &'a SecretBinding,
    value: &'a str,
}

/// [`Entry`] without its value: what [`SecretStore::list`] reads, so the value is never
/// copied out of the zeroized plaintext.
#[derive(Deserialize)]
struct EntryBinding {
    binding: SecretBinding,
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

    /// Stores (or replaces) secret `binding.name` with `value`, and audits `SecretChanged`.
    /// Errors never contain `value`.
    pub fn set(&self, binding: SecretBinding, value: &str) -> Result<(), SecretError> {
        self.store(binding, value, false)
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
        let name = binding.name.clone();
        let plain = Zeroizing::new(
            serde_json::to_vec(&EntryRef {
                binding: &binding,
                value,
            })
            .expect("entries serialize"),
        );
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

    /// Every binding, by name. Never values: bindings are sealed with their values, so this
    /// opens each entry, but only the binding is read out of the (zeroized) plaintext.
    pub fn list(&self) -> Result<Vec<SecretBinding>, SecretError> {
        file::read_entries(&self.path)?
            .into_iter()
            .map(|(name, entry)| {
                let plain = self.open_plain(&name, &entry)?;
                let EntryBinding { binding } = serde_json::from_slice(&plain)
                    .map_err(|_| bad_entry(&name, "sealed entry is malformed"))?;
                check_name(&name, &binding)?;
                Ok(binding)
            })
            .collect()
    }

    /// Every binding with its opened value, by name, for egress.
    pub(crate) fn bindings_with_values(&self) -> Result<Vec<(SecretBinding, String)>, SecretError> {
        file::read_entries(&self.path)?
            .into_iter()
            .map(|(name, entry)| self.open_entry(&name, &entry))
            .collect()
    }

    /// Test-only: [`Self::bindings_with_values`].
    #[cfg(feature = "test-hooks")]
    pub fn bindings_with_values_for_test(
        &self,
    ) -> Result<Vec<(SecretBinding, String)>, SecretError> {
        self.bindings_with_values()
    }

    /// Opens the entry stored under `name`. One sealed for another name, or whose binding
    /// names another secret, is [`SecretError::Cipher`].
    fn open_entry(&self, name: &str, entry: &str) -> Result<(SecretBinding, String), SecretError> {
        let plain = self.open_plain(name, entry)?;
        let Entry { binding, value } = serde_json::from_slice(&plain)
            .map_err(|_| bad_entry(name, "sealed entry is malformed"))?;
        check_name(name, &binding)?;
        Ok((binding, value))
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
    if HeaderName::from_bytes(b.header.as_bytes()).is_err() {
        return invalid(format!("header {:?} is not a header name", b.header));
    }
    if b.prefix.contains(PLACEHOLDER_MARKER) || HeaderValue::from_str(&b.prefix).is_err() {
        return invalid(format!("prefix {:?} is not allowed", b.prefix));
    }
    if value.is_empty() || HeaderValue::from_str(&format!("{}{value}", b.prefix)).is_err() {
        return invalid(format!(
            "the value of {:?} is empty or not a valid header value",
            b.name
        ));
    }
    Ok(())
}

/// `scheme://host[:port]` of an http(s) origin string, default port dropped.
fn normalized_origin(o: &str) -> Option<String> {
    origin_of(&Url::parse(o).ok()?)
}
