//! Model routes (plan 2g, spec "Model routes and egress", C16): where a model provider may be
//! reached without a `net:` card.
//!
//! A route is one provider's origin, optionally narrowed to a path prefix and a set of methods
//! (custom providers: the base URL's path plus `/`, `GET` and `POST`). Several providers' routes
//! may share an origin (Phase 2i), so a hop is never attributed by its address: it names its
//! provider (by its key or its tag), and [`choose_route`] picks that provider's route, if the
//! hop is on one; the hop is then authorized by `model:<provider>`. Every hop to a route's
//! origin, matching or not, is metered by the model budget. Routes are replaced whole through
//! [`EgressRoutes`], and each hop reads the routes current when it is checked.

use std::sync::{Arc, RwLock};

use url::Url;

use super::origin_of;

/// Percent-encodings that never appear in a path a prefixed route matches (any case): an
/// encoded `.`, `/` or `\` could mean another path to a server that decodes it.
const ENCODED_SEPARATORS: [&str; 3] = ["%2e", "%2f", "%5c"];

/// One provider's reach. Other providers' routes may share its origin, and even overlap it: a
/// hop takes the route of the provider it names ([`choose_route`]), never one chosen by
/// address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRoute {
    /// The pi-ai provider id: a matching hop is authorized by `model:<provider>`.
    pub provider: String,
    /// `scheme://host[:port]`, as [`Url::origin`] serializes it; compared exactly.
    pub origin: String,
    /// `None`: any path. Else the path must start with it (it ends with `/`).
    pub path_prefix: Option<String>,
    /// `None`: any method. Else the method must be one of these, exactly.
    pub methods: Option<Vec<String>>,
    /// A matching hop may connect to a private, loopback or link-local address.
    pub local_network: bool,
    /// Not a model route: the origin is a tool's server that the provider's key may go to (an
    /// extension provider's `toolOrigins`). A hop to it names the provider and carries its key
    /// but is authorized by `net:` and is not metered by the model budget.
    pub tool: bool,
}

impl ModelRoute {
    /// Whether a `method` request to `url` is on this route: the same origin, a listed method
    /// (or any), and a path under the prefix (or any) holding no encoded `.`, `/` or `\`.
    pub fn matches(&self, method: &str, url: &Url) -> bool {
        if origin_of(url).as_deref() != Some(self.origin.as_str()) {
            return false;
        }
        if let Some(methods) = &self.methods {
            if !methods.iter().any(|m| m == method) {
                return false;
            }
        }
        match &self.path_prefix {
            None => true,
            Some(prefix) => {
                let path = url.path();
                let lower = path.to_ascii_lowercase();
                path.starts_with(prefix.as_str())
                    && !ENCODED_SEPARATORS.iter().any(|e| lower.contains(e))
            }
        }
    }
}

/// The route of `provider` that a `method` request to `url` is on: the first of `provider`'s
/// routes, in `routes` order, that [`ModelRoute::matches`] it. Never another provider's route,
/// whichever else matches.
pub fn choose_route<'a>(
    routes: &'a [ModelRoute],
    method: &str,
    url: &Url,
    provider: &str,
) -> Option<&'a ModelRoute> {
    routes
        .iter()
        .find(|r| r.provider == provider && r.matches(method, url))
}

/// The routes egress applies. Cloning shares them; [`Self::replace`] applies from the next hop
/// of every egress holding a clone, and a hop sees either the old list or the new one, whole.
#[derive(Clone, Default)]
pub struct EgressRoutes(Arc<RwLock<Arc<Vec<ModelRoute>>>>);

impl EgressRoutes {
    pub fn new(routes: Vec<ModelRoute>) -> Self {
        Self(Arc::new(RwLock::new(Arc::new(routes))))
    }

    /// Replaces the routes; new hops use them.
    pub fn replace(&self, routes: Vec<ModelRoute>) {
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(routes);
    }

    /// The routes now.
    pub fn current(&self) -> Arc<Vec<ModelRoute>> {
        self.0.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(provider: &str, origin: &str, prefix: &str, methods: Option<&[&str]>) -> ModelRoute {
        ModelRoute {
            tool: false,
            provider: provider.into(),
            origin: origin.into(),
            path_prefix: Some(prefix.into()),
            methods: methods.map(|m| m.iter().map(|s| s.to_string()).collect()),
            local_network: false,
        }
    }

    #[test]
    fn choose_route_by_provider() {
        let (one, two) = ("https://one.test", "https://two.test");
        let routes = [
            route("a", one, "/v1/", None),
            route("b", one, "/v1/team/", None),
            route("c", one, "/v1/team/", Some(&["POST"])),
            route("a", two, "/v1/", None),
        ];
        let u = |s: &str| Url::parse(s).unwrap();
        let team = u("https://one.test/v1/team/x");
        // `b`'s and `c`'s routes match too: `a` names its own.
        assert_eq!(choose_route(&routes, "POST", &team, "a"), Some(&routes[0]));
        assert_eq!(choose_route(&routes, "POST", &team, "b"), Some(&routes[1]));
        assert_eq!(choose_route(&routes, "GET", &team, "c"), None);
        assert_eq!(
            choose_route(&routes, "GET", &u("https://two.test/v1/team/x"), "a"),
            Some(&routes[3])
        );
        assert_eq!(choose_route(&routes, "POST", &team, "zz"), None);
    }
}
