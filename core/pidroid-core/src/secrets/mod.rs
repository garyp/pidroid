//! Secrets (spec §7.3, OD-25, OD-30): sealed at rest in `policy.db`, never handed to JS.
//!
//! JS only ever sees `pidroid-secret:<name>`; egress substitutes the value into the bound
//! header for the bound origins ([`check_and_substitute`](crate::egress::check_and_substitute)).
//!
//! Each row of table `secrets` holds the [`SecretBinding`] as JSON and the value sealed by a
//! [`SecretCipher`] with the secret's name as associated data, so a sealed value copied onto
//! another row does not open. `policy.db` runs with `PRAGMA secure_delete=ON`, so freed cells
//! are zeroed, and a removed or replaced secret is followed by a `wal_checkpoint(TRUNCATE)`, so
//! neither the old database page nor an old WAL frame keeps its sealed bytes.

mod cipher;
mod presets;

use std::sync::Arc;

use reqwest::header::{HeaderName, HeaderValue};
use rusqlite::params;
use url::Url;

use crate::egress::{origin_of, SecretBinding, PLACEHOLDER_MARKER};
use crate::policy::{AuditEvent, AuditKind, AuditSink, PolicyError, PolicyStore};

pub use cipher::{FileKeyCipher, KEY_FILE};
pub use presets::ApiPreset;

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
    #[error(transparent)]
    Policy(#[from] PolicyError),
}

/// Seals and opens secret values. `aad` is authenticated, not encrypted: opening with a
/// different `aad` than sealing fails.
pub trait SecretCipher: Send + Sync {
    fn seal(&self, plain: &[u8], aad: &[u8]) -> Result<Vec<u8>, SecretError>;
    fn open(&self, sealed: &[u8], aad: &[u8]) -> Result<Vec<u8>, SecretError>;
}

/// The secrets in `policy.db`.
pub struct SecretStore {
    policy: Arc<PolicyStore>,
    cipher: Arc<dyn SecretCipher>,
}

impl SecretStore {
    pub fn new(policy: Arc<PolicyStore>, cipher: Arc<dyn SecretCipher>) -> Self {
        Self { policy, cipher }
    }

    /// Stores (or replaces) secret `binding.name` with `value`, and audits `SecretChanged`.
    /// Errors never contain `value`.
    pub fn set(&self, mut binding: SecretBinding, value: &str) -> Result<(), SecretError> {
        validate(&binding, value)?;
        // Stored as bare origins: no userinfo, path or default port reaches policy.db.
        binding.origins = binding
            .origins
            .iter()
            .filter_map(|o| normalized_origin(o))
            .collect();
        let json = serde_json::to_string(&binding).expect("bindings serialize");
        let sealed = self
            .cipher
            .seal(value.as_bytes(), binding.name.as_bytes())?;
        let replaced = self.policy.with_tx(|tx| {
            let replaced = tx
                .prepare_cached("SELECT 1 FROM secrets WHERE name = ?1")?
                .exists([&binding.name])?;
            tx.execute(
                "INSERT INTO secrets(name, binding_json, sealed) VALUES (?1, ?2, ?3) \
                 ON CONFLICT(name) DO UPDATE SET binding_json = ?2, sealed = ?3",
                params![binding.name, json, sealed],
            )?;
            Ok(replaced)
        })?;
        self.audit(binding.name.clone(), false);
        if replaced {
            self.scrub(&binding.name)?;
        }
        Ok(())
    }

    /// Deletes secret `name` (its bytes scrubbed from disk) and audits `SecretChanged`.
    /// Removing a name that is not stored does nothing.
    pub fn remove(&self, name: &str) -> Result<(), SecretError> {
        let removed = self
            .policy
            .with_tx(|tx| Ok(tx.execute("DELETE FROM secrets WHERE name = ?1", [name])?))?;
        if removed > 0 {
            self.audit(name.to_string(), true);
            self.scrub(name)?;
        }
        Ok(())
    }

    /// Checkpoints and truncates the WAL after an old sealed value of `name` was freed.
    fn scrub(&self, name: &str) -> Result<(), SecretError> {
        if !self.policy.checkpoint_truncate()? {
            log::warn!(
                target: "pidroid::secrets",
                "WAL checkpoint after changing secret {name:?} was blocked by a reader; \
                 old sealed bytes stay in the WAL until the next checkpoint"
            );
        }
        Ok(())
    }

    /// Every binding, by name. Never values; needs no key.
    pub fn list(&self) -> Result<Vec<SecretBinding>, SecretError> {
        Ok(self.rows()?.into_iter().map(|(b, _)| b).collect())
    }

    /// Every binding with its opened value, for egress.
    // Egress reads it from Task 12b on; until then only the test hook does.
    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    pub(crate) fn bindings_with_values(&self) -> Result<Vec<(SecretBinding, String)>, SecretError> {
        self.rows()?
            .into_iter()
            .map(|(b, sealed)| {
                let plain = self.cipher.open(&sealed, b.name.as_bytes())?;
                let value = String::from_utf8(plain).map_err(|_| {
                    SecretError::Cipher(format!("secret {:?} is not UTF-8", b.name))
                })?;
                Ok((b, value))
            })
            .collect()
    }

    /// Test-only: [`Self::bindings_with_values`].
    #[cfg(feature = "test-hooks")]
    pub fn bindings_with_values_for_test(
        &self,
    ) -> Result<Vec<(SecretBinding, String)>, SecretError> {
        self.bindings_with_values()
    }

    /// `(binding, sealed)` rows by name.
    fn rows(&self) -> Result<Vec<(SecretBinding, Vec<u8>)>, SecretError> {
        let rows = self.policy.with_tx(|tx| {
            let mut stmt =
                tx.prepare_cached("SELECT name, binding_json, sealed FROM secrets ORDER BY name")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })?;
        rows.into_iter()
            .map(|(name, json, sealed)| {
                let b: SecretBinding = serde_json::from_str(&json).map_err(|e| {
                    PolicyError::Corrupt(format!("secret {name:?}: bad binding JSON: {e}"))
                })?;
                if b.name != name {
                    return Err(PolicyError::Corrupt(format!(
                        "secret {name:?}: binding names another"
                    ))
                    .into());
                }
                Ok((b, sealed))
            })
            .collect()
    }

    fn audit(&self, name: String, removed: bool) {
        self.policy.record(AuditEvent {
            ext: None,
            kind: AuditKind::SecretChanged { name, removed },
        });
    }
}

/// Refuses a binding egress could not apply as written, or a value that cannot be sent in a
/// header. Messages name the binding, never the value.
fn validate(b: &SecretBinding, value: &str) -> Result<(), SecretError> {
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
