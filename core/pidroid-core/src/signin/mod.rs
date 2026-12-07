//! Signing in to AI providers (plan 2h, spec "Sign-in session"): PKCE, `state` and the loopback
//! callback listener (C12, C20).
//!
//! Rust is the only security boundary (§7.3): the verifier, `state` and the code never leave it.

use std::time::Duration;

pub mod exchange;
pub mod listener;
pub mod pages;
pub mod pkce;

/// The most requests one sign-in's listener answers; the next one ends the sign-in (C12, F10).
pub const MAX_REQUESTS: u32 = 32;
/// The most connections the listener keeps open at once; a new one past that is closed at once.
pub const MAX_CONNECTIONS: usize = 64;
/// The largest request head the listener reads (C12); a bigger one gets 431.
pub const MAX_HEAD: usize = 8192;
/// How long the listener waits for each request head (C12).
pub const READ_TIMEOUT: Duration = Duration::from_secs(10);
