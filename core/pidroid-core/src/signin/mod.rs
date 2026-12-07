//! Signing in to AI providers (plan 2h, spec "Sign-in session"): PKCE, `state` and the loopback
//! callback listener (C12, C20).
//!
//! Rust is the only security boundary (§7.3): the verifier, `state` and the code never leave it.
//! [`session`] runs one sign-in; `ui/signin.rs` holds the `App` calls. [`refresh`] renews a
//! ChatGPT sign-in's tokens inside egress (C5).

use std::time::Duration;

use rusqlite::OptionalExtension as _;

use crate::policy::{PolicyError, PolicyStore};

pub mod exchange;
pub mod listener;
pub mod pages;
pub mod pkce;
pub mod refresh;
pub mod session;

/// The `settings` key of the install id (C17).
pub const INSTALL_ID_KEY: &str = "install_id";

/// The most requests one sign-in's listener answers; the next one ends the sign-in (C12, F10).
pub const MAX_REQUESTS: u32 = 32;
/// The most connections the listener keeps open at once; a new one past that is closed at once.
pub const MAX_CONNECTIONS: usize = 64;
/// The largest request head the listener reads (C12); a bigger one gets 431.
pub const MAX_HEAD: usize = 8192;
/// How long the listener waits for each request head (C12).
pub const READ_TIMEOUT: Duration = Duration::from_secs(10);

/// This install's id, the ChatGPT sign-in's `ext_agent_host_id` (C17): the `settings` row
/// [`INSTALL_ID_KEY`] (a JSON string holding a lowercase UUID v4), else a new [`pkce::uuid_v4`]
/// stored there. A row that does not hold such a string is replaced. Not secret.
pub fn install_id(policy: &PolicyStore) -> Result<String, PolicyError> {
    policy.with_tx(|tx| {
        let stored: Option<String> = tx
            .query_row(
                "SELECT value_json FROM settings WHERE key = ?1",
                [INSTALL_ID_KEY],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = stored
            .and_then(|s| serde_json::from_str::<String>(&s).ok())
            .filter(|id| is_uuid_v4(id))
        {
            return Ok(id);
        }
        let id = pkce::uuid_v4();
        let value = serde_json::to_string(&id).expect("a string serializes");
        tx.execute(
            "INSERT INTO settings(key, value_json) VALUES (?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
            rusqlite::params![INSTALL_ID_KEY, value],
        )?;
        Ok(id)
    })
}

/// Whether `s` is a lowercase UUID v4 (`8-4-4-4-12` hex digits, version 4, RFC 4122 variant).
fn is_uuid_v4(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(c),
        })
        && b[14] == b'4'
        && matches!(b[19], b'8' | b'9' | b'a' | b'b')
}
