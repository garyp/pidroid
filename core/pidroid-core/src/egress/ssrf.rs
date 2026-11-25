//! SSRF filter on resolved addresses (spec §7.3 "Network egress").
//!
//! Two parts, because reqwest never calls a resolver for an IP-literal URL:
//! - IP literals are checked by egress `send` on the connect URL of every hop;
//! - hostnames go through [`SsrfResolver`], which drops every blocked address except loopback
//!   for the name `localhost`.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};

/// Blocked IPv4 ranges as (network, prefix length).
const BLOCKED_V4: &[([u8; 4], u32)] = &[
    ([0, 0, 0, 0], 8),
    ([10, 0, 0, 0], 8),
    ([100, 64, 0, 0], 10),
    ([127, 0, 0, 0], 8),
    ([169, 254, 0, 0], 16),
    ([172, 16, 0, 0], 12),
    ([192, 0, 0, 0], 24),
    ([192, 0, 2, 0], 24),
    ([192, 168, 0, 0], 16),
    ([198, 18, 0, 0], 15),
    ([198, 51, 100, 0], 24),
    ([203, 0, 113, 0], 24),
    ([224, 0, 0, 0], 4),
    ([240, 0, 0, 0], 4),
];

/// Blocked IPv6 ranges as (network, prefix length). `::` and `::1` are covered by the
/// IPv4-compatible check (`0.0.0.0/8`).
const BLOCKED_V6: &[(u128, u32)] = &[
    (0x0100_0000_0000_0000_0000_0000_0000_0000, 64), // 100::/64 discard
    (0x2001_0000_0000_0000_0000_0000_0000_0000, 23), // 2001::/23 (Teredo included)
    (0x2001_0db8_0000_0000_0000_0000_0000_0000, 32), // documentation
    (0x0064_ff9b_0001_0000_0000_0000_0000_0000, 48), // local-use NAT64
    (0xfc00_0000_0000_0000_0000_0000_0000_0000, 7),  // unique local
    (0xfe80_0000_0000_0000_0000_0000_0000_0000, 10), // link-local
    (0xfec0_0000_0000_0000_0000_0000_0000_0000, 10), // site-local
    (0xff00_0000_0000_0000_0000_0000_0000_0000, 8),  // multicast
];

fn in_prefix(addr: u128, net: u128, len: u32, bits: u32) -> bool {
    let shift = bits - len;
    (addr >> shift) == (net >> shift)
}

fn v4_blocked(v4: Ipv4Addr) -> bool {
    let a = u128::from(u32::from(v4));
    BLOCKED_V4
        .iter()
        .any(|(net, len)| in_prefix(a, u128::from(u32::from_be_bytes(*net)), *len, 32))
}

/// The IPv4 address embedded in a mapped, IPv4-compatible, NAT64 or 6to4 address.
fn embedded_v4(v6: Ipv6Addr) -> Option<Ipv4Addr> {
    let a = u128::from(v6);
    let low = |a: u128| Ipv4Addr::from(a as u32);
    if in_prefix(a, 0xffff_0000_0000, 96, 128) // ::ffff:0:0/96 mapped
        || in_prefix(a, 0, 96, 128) // ::/96 IPv4-compatible
        || in_prefix(a, 0x0064_ff9b << 96, 96, 128)
    // 64:ff9b::/96 NAT64
    {
        return Some(low(a));
    }
    if in_prefix(a, 0x2002 << 112, 16, 128) {
        // 2002::/16 6to4: the IPv4 address is the next 32 bits.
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
                || BLOCKED_V6
                    .iter()
                    .any(|(net, len)| in_prefix(u128::from(v6), *net, *len, 128))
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

/// Resolves hostnames and drops blocked addresses (loopback kept for `localhost`).
pub(crate) struct SsrfResolver {
    /// Test-only: host (lower-case) -> addresses, used instead of a real lookup.
    overrides: HashMap<String, Vec<IpAddr>>,
}

impl SsrfResolver {
    /// `overrides` are ignored (with an error log) unless built with the `test-hooks` feature.
    pub(crate) fn new(overrides: Vec<(String, IpAddr)>) -> Self {
        let mut map: HashMap<String, Vec<IpAddr>> = HashMap::new();
        if cfg!(feature = "test-hooks") {
            for (host, ip) in overrides {
                map.entry(host.to_ascii_lowercase()).or_default().push(ip);
            }
        } else if !overrides.is_empty() {
            log::error!(target: "pidroid::egress", "dns overrides need the test-hooks feature; ignoring them");
        }
        Self { overrides: map }
    }
}

/// The addresses of `host` that may be connected to, or the first blocked one if none may.
fn filter(host: &str, addrs: Vec<IpAddr>) -> Result<Vec<IpAddr>, SsrfBlockedError> {
    let localhost = host.eq_ignore_ascii_case("localhost");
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
        let fixed = self.overrides.get(&host).cloned();
        Box::pin(async move {
            let addrs = match fixed {
                Some(ips) => ips,
                None => tokio::net::lookup_host((host.as_str(), 0))
                    .await?
                    .map(|sa| sa.ip())
                    .collect(),
            };
            let ok = filter(&host, addrs)?;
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
        assert_eq!(filter("localhost", lo.clone()).unwrap(), lo);
        assert_eq!(filter("LocalHost", lo.clone()).unwrap(), lo);
        let e = filter("localhost", vec![ip("10.0.0.1")]).unwrap_err();
        assert_eq!(e.to_string(), "localhost -> 10.0.0.1");
        let e = filter("rebind.test", vec![ip("127.0.0.1")]).unwrap_err();
        assert_eq!(e.to_string(), "rebind.test -> 127.0.0.1");
        assert_eq!(
            filter("mixed.test", vec![ip("10.0.0.1"), ip("1.1.1.1")]).unwrap(),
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
