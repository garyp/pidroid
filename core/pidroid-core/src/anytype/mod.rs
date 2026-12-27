//! Anytype's local MCP server, reached through its Android bridge (Anytype phase).
//!
//! Rust owns the pin, the key, the reach and the state; the Android host only binds and
//! reports ([`AnytypeHost`]). The key from a connect lives in memory only, in the
//! [`EgressSecrets`](crate::egress::EgressSecrets) ephemeral layer, bound to exactly the
//! address the bridge answered ([`secret_binding`]). [`link::AnytypeLink`] runs the state
//! machine (`DESIGN` "Connection state machine").

#[cfg(feature = "test-hooks")]
pub mod fake;
pub mod link;

use std::fmt;
use std::net::{Ipv4Addr, SocketAddr};

use serde::Deserialize;
use zeroize::Zeroizing;

use crate::egress::{AuthSlot, SecretBinding};
use crate::mcp::config::valid_package;
use crate::mcp::secret_name;

pub use link::{not_connected, AnytypeHook, AnytypeLink, AnytypeServer, AnytypeState, HopFailure};

/// The SHA-256 of the signing certificates of the Anytype builds PiDroid trusts (lowercase
/// hex, no colons). A build constant: a release build has no way to add one.
pub const ANYTYPE_TRUSTED_CERTS: &[&str] =
    &["d915a1e7030a0e485def273eb92e28437c7c3038c0febadfe217ebcf96340289"];

/// How long a bind and connect may take (the bridge's own 50 s reply timeout fires first).
pub const CONNECT_TIMEOUT_MS: u64 = 55_000;
/// How long the connect before an `initialize` hop may take.
pub const PORT_CHECK_TIMEOUT_MS: u64 = 5_000;
/// The waits before each reconnect try; the last one repeats.
pub const BACKOFF_MS: [u64; 3] = [1_000, 5_000, 30_000];
/// Most connect tries in one reconnect run.
pub const MAX_TRIES: u32 = 10;
/// Most packages in each list of a find answer.
pub const MAX_FOUND: usize = 16;

/// The codes of a connect reply (`IApiBridge.aidl` 0–5, plus the host's own 100 and 101).
pub mod code {
    pub const OK: i32 = 0;
    pub const NOT_LOGGED_IN: i32 = 1;
    pub const START_FAILED: i32 = 2;
    pub const API_FAILED: i32 = 3;
    /// Also the host's own timeout.
    pub const INTERNAL: i32 = 4;
    pub const APPROVAL_REQUIRED: i32 = 5;
    pub const NOT_INSTALLED: i32 = 100;
    pub const UNTRUSTED: i32 = 101;
}

/// The Android side of the bridge. Each method blocks, and is called on a blocking thread.
pub trait AnytypeHost: Send + Sync {
    /// The installed bridge apps, for the pins in `pins_json` (a JSON array of strings):
    /// `{"trusted":[{"package","pin"}],"untrusted":["<package>"]}` ([`decode_found`]).
    fn find(&self, pins_json: &str) -> Result<String, String>;
    /// Binds `package`, checking its certificate against `pin`, and asks it for its endpoint.
    fn connect(&self, package: &str, pin: &str, timeout_ms: u64) -> Result<AnytypeReply, String>;
    /// Unbinds `package` (a no-op when not bound).
    fn close(&self, package: &str);
}

/// A connect's answer: `code`, and on [`code::OK`] the base URL and the key.
pub struct AnytypeReply {
    pub code: i32,
    pub base_url: Option<String>,
    pub api_key: Option<Zeroizing<String>>,
}

impl fmt::Debug for AnytypeReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnytypeReply")
            .field("code", &self.code)
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| Redacted))
            .finish()
    }
}

struct Redacted;

impl fmt::Debug for Redacted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// A find answer, checked: the trusted packages with the pin that matched each, and the
/// packages that offer the bridge but match no pin.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnytypeFound {
    pub trusted: Vec<(String, String)>,
    pub untrusted: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FoundWire {
    trusted: Vec<TrustedWire>,
    untrusted: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TrustedWire {
    package: String,
    pin: String,
}

/// Decodes the host's find answer (class E): refuses anything but the exact shape, more than
/// [`MAX_FOUND`] entries in either list, an invalid package name, and a pin not in `pins`.
pub fn decode_found(json: &str, pins: &[String]) -> Result<AnytypeFound, String> {
    let wire: FoundWire =
        serde_json::from_str(json).map_err(|e| format!("malformed find answer: {e}"))?;
    if wire.trusted.len() > MAX_FOUND || wire.untrusted.len() > MAX_FOUND {
        return Err("find answer lists too many packages".into());
    }
    let mut found = AnytypeFound::default();
    for t in wire.trusted {
        if !valid_package(&t.package) {
            return Err("find answer has an invalid package name".into());
        }
        if !pins.contains(&t.pin) {
            return Err("find answer has a pin PiDroid did not pass".into());
        }
        found.trusted.push((t.package, t.pin));
    }
    for p in wire.untrusted {
        if !valid_package(&p) {
            return Err("find answer has an invalid package name".into());
        }
        found.untrusted.push(p);
    }
    Ok(found)
}

/// The pins passed to the host: [`ANYTYPE_TRUSTED_CERTS`], plus `test_pin` in a test-hooks
/// build when it is 64 hex digits (PiDroid's debug certificate, for the in-APK fake bridge).
pub fn trusted_certs(test_pin: Option<&str>) -> Vec<String> {
    let pins: Vec<String> = ANYTYPE_TRUSTED_CERTS
        .iter()
        .map(|p| p.to_string())
        .collect();
    match test_pin {
        Some(pin) => with_test_pin(pins, pin),
        None => pins,
    }
}

#[cfg(feature = "test-hooks")]
fn with_test_pin(mut pins: Vec<String>, pin: &str) -> Vec<String> {
    if pin.len() == 64 && pin.bytes().all(|b| b.is_ascii_hexdigit()) {
        let pin = pin.to_ascii_lowercase();
        if !pins.contains(&pin) {
            pins.push(pin);
        }
    } else {
        log::error!("anytype test pin ignored: not 64 hex digits");
    }
    pins
}

#[cfg(not(feature = "test-hooks"))]
fn with_test_pin(pins: Vec<String>, _pin: &str) -> Vec<String> {
    log::error!("anytype test pin ignored: this build has no test hooks");
    pins
}

/// The loopback address of a bridge base URL: exactly `http://127.0.0.1:<port>` or
/// `http://127.0.0.1:<port>/`, the port 1024–65535 in plain decimal. Anything else is `None`.
pub fn endpoint_addr(base_url: &str) -> Option<SocketAddr> {
    let rest = base_url.strip_prefix("http://127.0.0.1:")?;
    let port = rest.strip_suffix('/').unwrap_or(rest);
    if port.is_empty() || port.len() > 5 || port.starts_with('0') {
        return None;
    }
    if !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port: u16 = port.parse().ok()?;
    (port >= 1024).then(|| SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
}

/// Where server `server`'s key may go: the origin of `addr`, in `authorization` after
/// `Bearer `, obtained from the bridge.
pub fn secret_binding(server: &str, addr: SocketAddr) -> SecretBinding {
    SecretBinding {
        name: secret_name(server),
        origins: vec![format!("http://{addr}")],
        auths: vec![AuthSlot {
            user: None,
            header: "authorization".into(),
            prefix: "Bearer ".into(),
        }],
        method: "anytype_bridge".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn endpoint_addr_rules() {
        let ok = SocketAddr::from(([127, 0, 0, 1], 41234));
        assert_eq!(endpoint_addr("http://127.0.0.1:41234"), Some(ok));
        assert_eq!(endpoint_addr("http://127.0.0.1:41234/"), Some(ok));
        assert_eq!(
            endpoint_addr("http://127.0.0.1:1024"),
            Some(SocketAddr::from(([127, 0, 0, 1], 1024)))
        );
        assert_eq!(
            endpoint_addr("http://127.0.0.1:65535/"),
            Some(SocketAddr::from(([127, 0, 0, 1], 65535)))
        );
        for bad in [
            "http://10.0.0.1:80",
            "http://127.0.0.1:80/x",
            "https://127.0.0.1:41234",
            "http://u@127.0.0.1:41234",
            "http://127.0.0.1:41234?q",
            "http://localhost:41234",
            "http://[::1]:41234",
            "http://127.0.0.1:80",
            "http://127.0.0.1:1023",
            "http://127.0.0.1:65536",
            "http://127.0.0.1:041234",
            "http://127.0.0.1:41234/mcp",
            "http://127.0.0.1:41234#f",
            "http://127.0.0.1:41234//",
            "http://127.0.0.1:",
            "http://127.0.0.1",
            "http://2130706433:41234",
            "HTTP://127.0.0.1:41234",
            " http://127.0.0.1:41234",
        ] {
            assert_eq!(endpoint_addr(bad), None, "{bad}");
        }
    }

    fn pins() -> Vec<String> {
        vec![ANYTYPE_TRUSTED_CERTS[0].to_string()]
    }

    #[test]
    fn decode_found_class_e() {
        let pin = ANYTYPE_TRUSTED_CERTS[0];
        let good = format!(
            r#"{{"trusted":[{{"package":"io.anytype.app","pin":"{pin}"}}],"untrusted":["com.x.y"]}}"#
        );
        assert_eq!(
            decode_found(&good, &pins()).unwrap(),
            AnytypeFound {
                trusted: vec![("io.anytype.app".into(), pin.into())],
                untrusted: vec!["com.x.y".into()],
            }
        );
        assert_eq!(
            decode_found(r#"{"trusted":[],"untrusted":[]}"#, &pins()).unwrap(),
            AnytypeFound::default()
        );
        let many: Vec<String> = (0..17).map(|i| format!("\"com.x.p{i}\"")).collect();
        let many_trusted: Vec<String> = (0..17)
            .map(|i| format!(r#"{{"package":"com.x.p{i}","pin":"{pin}"}}"#))
            .collect();
        for bad in [
            "not json".to_string(),
            "".to_string(),
            "[]".to_string(),
            r#"{"trusted":[]}"#.to_string(),
            r#"{"trusted":[],"untrusted":[],"extra":1}"#.to_string(),
            format!(
                r#"{{"trusted":[{{"package":"io.anytype.app","pin":"{pin}","x":1}}],"untrusted":[]}}"#
            ),
            format!(r#"{{"trusted":[],"untrusted":[{}]}}"#, many.join(",")),
            format!(
                r#"{{"trusted":[{}],"untrusted":[]}}"#,
                many_trusted.join(",")
            ),
            format!(r#"{{"trusted":[{{"package":"anytype","pin":"{pin}"}}],"untrusted":[]}}"#),
            r#"{"trusted":[],"untrusted":["1bad.pkg"]}"#.to_string(),
            r#"{"trusted":[{"package":"io.anytype.app","pin":"00"}],"untrusted":[]}"#.to_string(),
            format!(
                r#"{{"trusted":[{{"package":"io.anytype.app","pin":"{}"}}],"untrusted":[]}}"#,
                pin.to_ascii_uppercase()
            ),
        ] {
            assert!(decode_found(&bad, &pins()).is_err(), "{bad}");
        }
        // 16 entries in each list is the most accepted.
        let sixteen: Vec<String> = (0..16).map(|i| format!("\"com.x.p{i}\"")).collect();
        let found = decode_found(
            &format!(r#"{{"trusted":[],"untrusted":[{}]}}"#, sixteen.join(",")),
            &pins(),
        )
        .unwrap();
        assert_eq!(found.untrusted.len(), 16);
    }

    proptest! {
        #[test]
        fn decode_found_never_panics(s in ".*") {
            let _ = decode_found(&s, &pins());
        }

        #[test]
        fn endpoint_addr_never_panics(s in ".*") {
            if let Some(a) = endpoint_addr(&s) {
                prop_assert!(a.ip().is_loopback() && a.port() >= 1024);
            }
        }
    }

    #[test]
    fn reply_debug_redacts_key() {
        let r = AnytypeReply {
            code: code::OK,
            base_url: Some("http://127.0.0.1:41234".into()),
            api_key: Some(Zeroizing::new("test-key".into())),
        };
        let d = format!("{r:?} {r:#?}");
        assert!(!d.contains("test-key"), "{d}");
        assert!(d.contains("<redacted>"), "{d}");
        assert!(d.contains("41234"), "{d}");
    }

    #[test]
    fn pin_is_the_owners() {
        assert_eq!(
            ANYTYPE_TRUSTED_CERTS,
            ["d915a1e7030a0e485def273eb92e28437c7c3038c0febadfe217ebcf96340289"]
        );
        assert_eq!(trusted_certs(None), ANYTYPE_TRUSTED_CERTS);
        let x = "ab".repeat(32);
        let with = trusted_certs(Some(&x));
        if cfg!(feature = "test-hooks") {
            assert_eq!(with, [ANYTYPE_TRUSTED_CERTS[0].to_string(), x.clone()]);
        } else {
            assert_eq!(with, ANYTYPE_TRUSTED_CERTS);
        }
        // Upper case is taken as the same pin, lowercased.
        let upper = trusted_certs(Some(&x.to_ascii_uppercase()));
        assert_eq!(upper, with);
        for bad in [
            "",
            "ab",
            &"ab".repeat(33),
            &"zz".repeat(32),
            &format!("{}:", "a".repeat(63)),
        ] {
            assert_eq!(trusted_certs(Some(bad)), ANYTYPE_TRUSTED_CERTS, "{bad}");
        }
    }
}
