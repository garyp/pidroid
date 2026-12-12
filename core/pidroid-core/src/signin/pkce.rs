//! PKCE (RFC 7636, S256) and the sign-in's random values.
//!
//! Upstream: `OA/pkce.js` L19–30 (32 random bytes, base64url verifier, base64url SHA-256
//! challenge); the challenge method is [`CODE_CHALLENGE_METHOD`].

use std::fmt;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

use crate::providers::oauth::{CODE_CHALLENGE_METHOD, PKCE_BYTES};

/// A PKCE pair. The verifier stays in Rust; only the challenge goes into the authorize URL.
pub struct Pkce {
    pub verifier: Zeroizing<String>,
    pub challenge: String,
}

impl Pkce {
    /// The authorize URL's `code_challenge_method` for [`Self::challenge`]: `S256`.
    pub fn method(&self) -> &'static str {
        CODE_CHALLENGE_METHOD
    }
}

impl fmt::Debug for Pkce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pkce")
            .field("verifier", &"<redacted>")
            .field("challenge", &self.challenge)
            .finish()
    }
}

fn random<const N: usize>() -> Zeroizing<[u8; N]> {
    let mut b = Zeroizing::new([0u8; N]);
    // No sign-in can run without the OS random source; there is nothing safe to fall back to.
    getrandom::fill(&mut b[..]).expect("the OS random source");
    b
}

/// A fresh verifier ([`PKCE_BYTES`] random bytes, base64url without padding: 43 characters) and
/// its S256 challenge.
pub fn pkce() -> Pkce {
    let verifier = Zeroizing::new(URL_SAFE_NO_PAD.encode(&random::<PKCE_BYTES>()[..]));
    let challenge = challenge_of(&verifier);
    Pkce {
        verifier,
        challenge,
    }
}

/// The S256 challenge of `verifier`: base64url(SHA-256(verifier)) without padding.
pub fn challenge_of(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// A `state` or `nonce`: 32 random bytes, base64url without padding.
pub fn random_token() -> Zeroizing<String> {
    Zeroizing::new(URL_SAFE_NO_PAD.encode(&random::<32>()[..]))
}

/// A random UUID v4, lowercase (`OA/openrouter.js` L110 uses `crypto.randomUUID()`).
pub fn uuid_v4() -> String {
    let mut b = *random::<16>();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// Whether `a` equals `b`, in time that depends only on the lengths. Different lengths are
/// unequal (the length of an expected value is not secret: `state` is always 43 characters).
pub(crate) fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let diff = a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y));
    std::hint::black_box(diff) == 0
}

#[cfg(test)]
mod tests {
    use super::ct_eq;

    #[test]
    fn ct_eq_cases() {
        assert!(ct_eq(b"", b""));
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"ab"));
        assert!(!ct_eq(b"", b"a"));
    }
}
