//! SSRF filter on resolved addresses (spec §7.3 "Network egress").
//!
//! Two parts, because reqwest never calls a resolver for an IP-literal URL:
//! - IP literals are checked by egress `send` on the connect URL of every hop;
//! - hostnames go through [`SsrfResolver`], which drops every blocked address except loopback
//!   for the name `localhost` ([`SsrfResolver::strict`]: no exception).

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, RwLock};

use ipnet::{Ipv4Net, Ipv6Net};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};

const fn v4(a: u8, b: u8, c: u8, d: u8, len: u8) -> Ipv4Net {
    Ipv4Net::new_assert(Ipv4Addr::new(a, b, c, d), len)
}

const fn v6(a: u16, b: u16, c: u16, len: u8) -> Ipv6Net {
    Ipv6Net::new_assert(Ipv6Addr::new(a, b, c, 0, 0, 0, 0, 0), len)
}

/// Blocked IPv4 ranges.
const BLOCKED_V4: &[Ipv4Net] = &[
    v4(0, 0, 0, 0, 8),
    v4(10, 0, 0, 0, 8),
    v4(100, 64, 0, 0, 10),
    v4(127, 0, 0, 0, 8),
    v4(169, 254, 0, 0, 16),
    v4(172, 16, 0, 0, 12),
    v4(192, 0, 0, 0, 24),
    v4(192, 0, 2, 0, 24),
    v4(192, 168, 0, 0, 16),
    v4(198, 18, 0, 0, 15),
    v4(198, 51, 100, 0, 24),
    v4(203, 0, 113, 0, 24),
    v4(224, 0, 0, 0, 4),
    v4(240, 0, 0, 0, 4),
];

/// Blocked IPv6 ranges. `::` and `::1` are covered by the IPv4-compatible check
/// (`0.0.0.0/8`).
const BLOCKED_V6: &[Ipv6Net] = &[
    v6(0x0100, 0, 0, 64),      // 100::/64 discard
    v6(0x2001, 0, 0, 23),      // 2001::/23 (Teredo included)
    v6(0x2001, 0x0db8, 0, 32), // documentation
    v6(0x0064, 0xff9b, 1, 48), // local-use NAT64
    v6(0xfc00, 0, 0, 7),       // unique local
    v6(0xfe80, 0, 0, 10),      // link-local
    v6(0xfec0, 0, 0, 10),      // site-local
    v6(0xff00, 0, 0, 8),       // multicast
];

/// `::ffff:0:0/96`: IPv4-mapped.
const MAPPED: Ipv6Net = Ipv6Net::new_assert(Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0, 0), 96);
/// `::/96`: IPv4-compatible.
const COMPATIBLE: Ipv6Net = Ipv6Net::new_assert(Ipv6Addr::UNSPECIFIED, 96);
/// `64:ff9b::/96`: NAT64.
const NAT64: Ipv6Net = Ipv6Net::new_assert(Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, 0, 0), 96);
/// `2002::/16`: 6to4.
const SIX_TO_FOUR: Ipv6Net = v6(0x2002, 0, 0, 16);

fn v4_blocked(v4: Ipv4Addr) -> bool {
    BLOCKED_V4.iter().any(|net| net.contains(&v4))
}

/// The IPv4 address embedded in a mapped, IPv4-compatible, NAT64 or 6to4 address.
fn embedded_v4(v6: Ipv6Addr) -> Option<Ipv4Addr> {
    let a = u128::from(v6);
    if MAPPED.contains(&v6) || COMPATIBLE.contains(&v6) || NAT64.contains(&v6) {
        return Some(Ipv4Addr::from(a as u32));
    }
    if SIX_TO_FOUR.contains(&v6) {
        // 6to4: the IPv4 address is the 32 bits after the prefix.
        return Some(Ipv4Addr::from((a >> 80) as u32));
    }
    None
}

/// Whether `ip` is in the Global Constraints SSRF block list (embedded IPv4 included).
pub fn is_blocked(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4_blocked(v4),
        IpAddr::V6(v6) => {
            embedded_v4(v6).is_some_and(v4_blocked)
                || BLOCKED_V6.iter().any(|net| net.contains(&v6))
        }
    }
}

/// A hostname resolved only to blocked addresses.
#[derive(Debug, thiserror::Error)]
#[error("{host} -> {ip}")]
pub struct SsrfBlockedError {
    pub host: String,
    pub ip: IpAddr,
}

/// Resolves hostnames and drops blocked addresses (loopback kept for `localhost`). Clones
/// share their test-only overrides.
#[derive(Clone)]
pub(crate) struct SsrfResolver {
    /// Test-only: host (lower-case) -> its answers, used instead of a real lookup: each lookup
    /// takes the first, until one is left, which then answers every lookup.
    overrides: Arc<RwLock<HashMap<String, VecDeque<Vec<IpAddr>>>>>,
    /// `false` only for [`Self::unfiltered`]: blocked addresses are kept.
    filter: bool,
    /// Whether the name `localhost` keeps its loopback addresses; `false` for [`Self::strict`].
    localhost: bool,
}

impl SsrfResolver {
    /// `overrides` are ignored (with an error log) unless built with the `test-hooks` feature.
    pub(crate) fn new(overrides: Vec<(String, IpAddr)>) -> Self {
        let mut map: HashMap<String, VecDeque<Vec<IpAddr>>> = HashMap::new();
        if cfg!(feature = "test-hooks") {
            for (host, ip) in overrides {
                let answers = map.entry(host.to_ascii_lowercase()).or_default();
                if answers.is_empty() {
                    answers.push_back(Vec::new());
                }
                answers[0].push(ip);
            }
        } else if !overrides.is_empty() {
            log::error!(target: "pidroid::egress", "dns overrides need the test-hooks feature; ignoring them");
        }
        Self {
            overrides: Arc::new(RwLock::new(map)),
            filter: true,
            localhost: true,
        }
    }

    /// Like [`Self::new`], without the `localhost` exception: every blocked address is dropped,
    /// whatever the name. For the MCP sign-in client (Phase 5 design "Auth requests and SSRF").
    pub(crate) fn strict(overrides: Vec<(String, IpAddr)>) -> Self {
        Self {
            localhost: false,
            ..Self::new(overrides)
        }
    }

    /// This resolver (sharing its overrides) without the filter: every address is kept. Only
    /// for the connect of an MCP endpoint the user marked "On my local network" (plan 2e
    /// decision 11).
    pub(crate) fn unfiltered(&self) -> Self {
        Self {
            overrides: self.overrides.clone(),
            filter: false,
            localhost: self.localhost,
        }
    }

    /// Test-only: `host` now resolves to `ips` (a changed DNS answer).
    #[cfg(feature = "test-hooks")]
    pub(crate) fn set_override(&self, host: &str, ips: Vec<IpAddr>) {
        self.set_answers(host, vec![ips]);
    }

    /// Test-only: `host`'s next lookups get `answers` in turn, the last one from then on (a
    /// name that rebinds between lookups). Empty: the next lookup is a real one.
    #[cfg(feature = "test-hooks")]
    pub(crate) fn set_answers(&self, host: &str, answers: Vec<Vec<IpAddr>>) {
        let mut map = self.overrides.write().unwrap_or_else(|e| e.into_inner());
        let host = host.to_ascii_lowercase();
        if answers.is_empty() {
            map.remove(&host);
        } else {
            map.insert(host, answers.into());
        }
    }

    /// Every address `host` resolves to, blocked or not.
    pub(crate) async fn lookup(&self, host: &str) -> std::io::Result<Vec<IpAddr>> {
        let host = host.to_ascii_lowercase();
        let fixed = {
            let mut map = self.overrides.write().unwrap_or_else(|e| e.into_inner());
            map.get_mut(&host).and_then(|answers| {
                if answers.len() > 1 {
                    answers.pop_front()
                } else {
                    answers.front().cloned()
                }
            })
        };
        Ok(match fixed {
            Some(ips) => ips,
            None => tokio::net::lookup_host((host.as_str(), 0))
                .await?
                .map(|sa| sa.ip())
                .collect(),
        })
    }
}

/// The addresses of `host` that may be connected to, or the first blocked one if none may.
/// `localhost_exception`: the name `localhost` keeps its loopback addresses.
fn filter(
    host: &str,
    addrs: Vec<IpAddr>,
    localhost_exception: bool,
) -> Result<Vec<IpAddr>, SsrfBlockedError> {
    let localhost = localhost_exception && host.eq_ignore_ascii_case("localhost");
    let (ok, blocked): (Vec<IpAddr>, Vec<IpAddr>) = addrs
        .into_iter()
        .partition(|ip| !is_blocked(*ip) || (localhost && ip.is_loopback()));
    match (ok.is_empty(), blocked.first()) {
        (true, Some(ip)) => Err(SsrfBlockedError {
            host: host.to_string(),
            ip: *ip,
        }),
        _ => Ok(ok),
    }
}

impl Resolve for SsrfResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_ascii_lowercase();
        let resolver = self.clone();
        Box::pin(async move {
            let addrs = resolver.lookup(&host).await?;
            let ok = if resolver.filter {
                filter(&host, addrs, resolver.localhost)?
            } else {
                addrs
            };
            // Port 0 is replaced by the URL's port.
            let it: Addrs = Box::new(ok.into_iter().map(|ip| SocketAddr::new(ip, 0)));
            Ok(it)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn blocked_ranges() {
        for s in [
            "0.1.2.3",
            "10.0.0.1",
            "100.64.0.1",
            "100.127.255.255",
            "127.0.0.1",
            "169.254.1.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.0.0.1",
            "192.0.2.1",
            "192.168.1.1",
            "198.18.0.1",
            "198.19.255.255",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "239.255.255.255",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "100::1",
            "2001::1",
            "2001:1ff::1",
            "2001:0:1::1",
            "2001:db8::1",
            "64:ff9b:1::1",
            "fc00::1",
            "fd12::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
            "::ffff:10.0.0.1",
            "::7f00:1",
            "64:ff9b::7f00:1",
            "2002:7f00:1::",
        ] {
            assert!(is_blocked(ip(s)), "{s} should be blocked");
        }
        for s in [
            "1.1.1.1",
            "8.8.8.8",
            "100.63.255.255",
            "100.128.0.0",
            "172.32.0.0",
            "198.20.0.0",
            "2606:4700::1111",
            "2002:0101:0101::",
            "::0101:0101",
            "::ffff:1.1.1.1",
            "64:ff9b::101:101",
            "2001:200::1",
        ] {
            assert!(!is_blocked(ip(s)), "{s} should not be blocked");
        }
    }

    #[test]
    fn filter_keeps_loopback_only_for_localhost() {
        let lo = vec![ip("127.0.0.1"), ip("::1")];
        assert_eq!(filter("localhost", lo.clone(), true).unwrap(), lo);
        assert_eq!(filter("LocalHost", lo.clone(), true).unwrap(), lo);
        let e = filter("localhost", vec![ip("10.0.0.1")], true).unwrap_err();
        assert_eq!(e.to_string(), "localhost -> 10.0.0.1");
        let e = filter("rebind.test", vec![ip("127.0.0.1")], true).unwrap_err();
        assert_eq!(e.to_string(), "rebind.test -> 127.0.0.1");
        assert_eq!(
            filter("mixed.test", vec![ip("10.0.0.1"), ip("1.1.1.1")], true).unwrap(),
            vec![ip("1.1.1.1")]
        );
    }

    #[test]
    fn strict_filter_has_no_localhost_exception() {
        let e = filter("localhost", vec![ip("127.0.0.1"), ip("::1")], false).unwrap_err();
        assert_eq!(e.to_string(), "localhost -> 127.0.0.1");
        assert_eq!(
            filter("LocalHost", vec![ip("127.0.0.1"), ip("1.1.1.1")], false).unwrap(),
            vec![ip("1.1.1.1")]
        );
    }

    proptest! {
        #[test]
        fn prop_mapped_matches_v4(n in 2u32..) {
            let v4 = Ipv4Addr::from(n);
            let b = u128::from(n);
            let want = is_blocked(IpAddr::V4(v4));
            prop_assert_eq!(is_blocked(IpAddr::V6(v4.to_ipv6_mapped())), want);
            prop_assert_eq!(is_blocked(IpAddr::V6(Ipv6Addr::from(b))), want);
            prop_assert_eq!(is_blocked(IpAddr::V6(Ipv6Addr::from((0x0064_ff9b << 96) | b))), want);
            prop_assert_eq!(is_blocked(IpAddr::V6(Ipv6Addr::from((0x2002 << 112) | (b << 80)))), want);
        }
    }
}
