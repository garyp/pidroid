//! "Site and subdomains" (app-test fix-ups Task 5): a site's registrable domain, computed with
//! Mozilla's Public Suffix List (the `psl` crate, its list built in), and the `net:` origin a
//! [`Target::Subdomains`](super::Target::Subdomains) grant on it is stored under.
//!
//! A registrable domain is one label under a public suffix: `duckduckgo.com` for
//! `html.duckduckgo.com`, `bbc.co.uk` for `news.bbc.co.uk`, and `alice.github.io` for itself
//! (`github.io` is a suffix). So a grant never spans a public suffix. Only a suffix the list
//! knows counts: a name under an unknown one (`page.test`, `nas.local`), under `arpa`
//! (`router.home.arpa`), and an IP literal have none.

use super::capability::Capability;

/// The subdomain-grant origin for `url`: `<scheme>://<registrable domain>[:<explicit port>]`,
/// or `None`: not `http(s)`, an IP literal, a host with a trailing dot, an unknown suffix
/// (`psl::suffix(..).is_known()` false), a suffix of `arpa` or under it, or no registrable
/// domain, e.g. `github.io` itself. Looks up the URL's ASCII (punycode) host, as
/// [`url::Url::host`] gives it.
pub fn subdomain_origin(url: &url::Url) -> Option<String> {
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let url::Host::Domain(host) = url.host()? else {
        return None;
    };
    let domain = registrable_domain(host)?;
    Some(match url.port() {
        Some(port) => format!("{}://{domain}:{port}", url.scheme()),
        None => format!("{}://{domain}", url.scheme()),
    })
}

/// The registrable domain of the DNS name `host` (ASCII, as [`url::Host::Domain`] gives it):
/// `None` for a host with a trailing dot, under an unknown suffix (`psl::suffix(..).is_known()`
/// false), a suffix of `arpa` or under it, or with no registrable domain, e.g. `github.io`.
pub fn registrable_domain(host: &str) -> Option<&str> {
    // `example.com.` is another origin than `example.com`; neither covers the other.
    if host.ends_with('.') {
        return None;
    }
    let suffix = psl::suffix(host.as_bytes())?;
    let suffix_bytes = suffix.as_bytes();
    if !suffix.is_known() || suffix_bytes == b"arpa" || suffix_bytes.ends_with(b".arpa") {
        return None;
    }
    std::str::from_utf8(psl::domain(host.as_bytes())?.as_bytes()).ok()
}

/// The registrable domain of a `net:` origin (for the card and the grant text): `Some` only
/// when `origin` is its own [`subdomain_origin`], e.g. `duckduckgo.com` for
/// `https://duckduckgo.com`, `None` for `https://html.duckduckgo.com`.
pub fn domain_of(origin: &str) -> Option<String> {
    let url = url::Url::parse(&format!("{origin}/")).ok()?;
    if subdomain_origin(&url)? != origin {
        return None;
    }
    url.host_str().map(str::to_owned)
}

/// What a [`Target::Subdomains`](super::Target::Subdomains) grant of `capability` covers, as
/// Settings shows it: `duckduckgo.com and its subdomains`. Such a grant is only stored on a
/// registrable domain's `net:` origin; anything else reads as the capability.
pub fn subdomains_text(capability: &Capability) -> String {
    match capability {
        Capability::Net { origin } => match domain_of(origin) {
            Some(domain) => format!("{domain} and its subdomains"),
            None => capability.to_string(),
        },
        _ => capability.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(u: &str) -> Option<String> {
        subdomain_origin(&url::Url::parse(u).unwrap())
    }

    #[test]
    fn punycode_and_edge_hosts() {
        // An IDN host is looked up as the URL gives it: punycode.
        assert_eq!(
            origin("https://www.食狮.公司.cn/").as_deref(),
            Some("https://xn--85x722f.xn--55qx5d.cn")
        );
        assert_eq!(origin("https://example.com./"), None);
        assert_eq!(origin("https://localhost/"), None);
        assert_eq!(origin("http://1.2.3.4.in-addr.arpa/"), None);
        assert_eq!(
            origin("https://EXAMPLE.com:443/").as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            domain_of("https://example.com:8443").as_deref(),
            Some("example.com")
        );
        assert_eq!(domain_of("https://github.io"), None);
        assert_eq!(domain_of("not an origin"), None);
    }
}
