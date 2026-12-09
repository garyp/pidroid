//! The refresh grant's form, and the token endpoint's answer to an MCP sign-in's exchange or
//! refresh (design "The sign-in session" 4), in pi-mcp's order (`PMO/flow.js` L112–L124): an
//! OAuth `error` in a JSON body whatever the status, then a non-2xx status, then pi-mcp's
//! `parseOAuthTokens` (`PMO/types.js` L87–L101) with 2e's token rule on the access token.
//!
//! Neither [`TokenFail`] nor [`McpTokens`]'s `Debug` carries text from the body, apart from an
//! OAuth error code that matches `[a-z_]{1,64}`.

use std::collections::HashMap;
use std::fmt;

use serde::de::IgnoredAny;
use serde::Deserialize;
use serde_json::Value;
use zeroize::Zeroizing;

/// Longest access token, in bytes (2e's token rule, `mcp/config.rs`).
const MAX_ACCESS_BYTES: usize = 8 * 1024;

/// The tokens of a good answer.
pub struct McpTokens {
    pub access: Zeroizing<String>,
    /// `None` when the answer has none (absent, null or `""`).
    pub refresh: Option<Zeroizing<String>>,
    /// Seconds; `None` when absent, null or `""`. Otherwise finite and above 0.
    pub expires_in: Option<f64>,
    /// The granted scope; `None` when absent, null or `""`.
    pub scope: Option<String>,
}

impl fmt::Debug for McpTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpTokens")
            .field("access", &"<redacted>")
            .field("refresh", &self.refresh.as_ref().map(|_| "<redacted>"))
            .field("expires_in", &self.expires_in)
            .field("scope", &self.scope.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// Why an answer gives no tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenFail {
    /// The body's OAuth `error` code when it matches `[a-z_]{1,64}`, else `"error"`.
    OAuth(String),
    /// A non-2xx status without an OAuth error.
    Http(u16),
    /// A 2xx answer that is not a valid token response.
    NotUnderstood,
}

/// Only the `error` member, so that a body with a bad token field still reports its error.
#[derive(Deserialize)]
struct ErrorOnly {
    error: Option<Value>,
}

/// The token response's members. A token member of another JSON type fails the parse
/// (`requiredString` in pi-mcp).
#[derive(Deserialize)]
struct RawTokens {
    access_token: Option<Zeroizing<String>>,
    token_type: Option<Value>,
    expires_in: Option<Value>,
    scope: Option<Value>,
    refresh_token: Option<Zeroizing<String>>,
}

/// The refresh grant's form (design "Refresh inside egress"; `PMO/flow.js` L152–L155,
/// L95–L99): `client_id` in the body (a public client) and the sign-in's `resource`, both from
/// its stored `meta`.
pub fn refresh_form(refresh: &str, client_id: &str, resource: &str) -> Vec<(&'static str, String)> {
    vec![
        ("grant_type", "refresh_token".to_owned()),
        ("refresh_token", refresh.to_owned()),
        ("client_id", client_id.to_owned()),
        ("resource", resource.to_owned()),
    ]
}

/// Parses the token endpoint's answer (`status`, `body`).
pub fn parse_token_answer(status: u16, body: &[u8]) -> Result<McpTokens, TokenFail> {
    // Only a JSON object is read (`isObject` in `PMO/flow.js` L118): serde would also fill a
    // struct from an array, so `["invalid_grant"]` is neither an error nor tokens. The check
    // reads the keys only, so no token is copied out of the zeroized body.
    let object = serde_json::from_slice::<HashMap<String, IgnoredAny>>(body).is_ok();
    // Servers may report OAuth errors with any status (`PMO/flow.js` L118–L121).
    if let (
        true,
        Ok(ErrorOnly {
            error: Some(Value::String(code)),
        }),
    ) = (object, serde_json::from_slice(body))
    {
        return Err(TokenFail::OAuth(shown_code(code)));
    }
    if !(200..300).contains(&status) {
        return Err(TokenFail::Http(status));
    }
    if !object {
        return Err(TokenFail::NotUnderstood);
    }
    let raw: RawTokens = serde_json::from_slice(body).map_err(|_| TokenFail::NotUnderstood)?;
    raw.into_tokens().ok_or(TokenFail::NotUnderstood)
}

/// An OAuth error code is repeated only when it matches `[a-z_]{1,64}` (2h's rule).
fn shown_code(code: String) -> String {
    let ok =
        (1..=64).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    if ok {
        code
    } else {
        "error".into()
    }
}

/// `null` and `""` are absent (`absent` in `PMO/types.js`).
fn absent(v: &Option<Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.is_empty(),
        Some(_) => false,
    }
}

impl RawTokens {
    fn into_tokens(self) -> Option<McpTokens> {
        let access = self.access_token?;
        if access.is_empty()
            || access.len() > MAX_ACCESS_BYTES
            || !access.bytes().all(|b| b.is_ascii_graphic())
        {
            return None;
        }
        match &self.token_type {
            Some(Value::String(t)) if t.eq_ignore_ascii_case("bearer") => {}
            _ => return None,
        }
        let expires_in = if absent(&self.expires_in) {
            None
        } else {
            let n = match self.expires_in? {
                Value::Number(n) => n.as_f64()?,
                Value::String(s) => js_number(&s)?,
                _ => return None,
            };
            if !n.is_finite() || n <= 0.0 {
                return None;
            }
            Some(n)
        };
        let scope = if absent(&self.scope) {
            None
        } else {
            match self.scope? {
                Value::String(s) => Some(s),
                _ => return None,
            }
        };
        let refresh = self.refresh_token.filter(|r| !r.is_empty());
        Some(McpTokens {
            access,
            refresh,
            expires_in,
            scope,
        })
    }
}

/// A string read as JavaScript's `Number(string)` reads it, for the finite values; `None` for
/// `NaN`. `Infinity` is `None` too: the caller refuses it either way.
fn js_number(s: &str) -> Option<f64> {
    let t = s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if t.is_empty() {
        return Some(0.0);
    }
    for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        let head = t.get(..2).filter(|h| h.eq_ignore_ascii_case(prefix));
        if let (Some(_), Some(digits)) = (head, t.get(2..).filter(|d| !d.is_empty())) {
            if !digits.chars().all(|c| c.is_digit(radix)) {
                return None;
            }
            let value = |c: char| f64::from(c.to_digit(radix).unwrap_or(0));
            return Some(
                digits
                    .chars()
                    .fold(0.0, |n, c| n * f64::from(radix) + value(c)),
            );
        }
    }
    // StrDecimalLiteral: [+-]? (digits [. digits?] | . digits) ([eE] [+-]? digits)?. Rust's
    // parser also takes `inf` and `nan`, which JavaScript does not.
    let b = t.as_bytes();
    let mut i = usize::from(matches!(b[0], b'+' | b'-'));
    let int = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    i += int;
    let mut frac = 0;
    if b.get(i) == Some(&b'.') {
        i += 1;
        frac = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        i += frac;
    }
    if int + frac == 0 {
        return None;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        i += usize::from(matches!(b.get(i), Some(b'+' | b'-')));
        let exp = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        if exp == 0 {
            return None;
        }
        i += exp;
    }
    if i != b.len() {
        return None;
    }
    t.parse().ok()
}
