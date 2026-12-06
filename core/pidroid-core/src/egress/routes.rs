//! Model routes (plan 2g, spec "Model routes and egress", C16): where a model provider may be
//! reached without a `net:` card.
//!
//! A route is one provider's origin, optionally narrowed to a path prefix and a set of methods
//! (custom providers: the base URL's path plus `/`, `GET` and `POST`). A hop that
//! [`ModelRoute::matches`] a route is authorized by `model:<provider>`; every hop to a route's
//! origin, matching or not, is metered by the model budget. Routes are replaced whole through
//! [`EgressRoutes`], and each hop reads the routes current when it is checked.

use std::sync::{Arc, RwLock};

use url::Url;

use super::origin_of;

/// Percent-encodings that never appear in a path a prefixed route matches (any case): an
/// encoded `.`, `/` or `\` could mean another path to a server that decodes it.
const ENCODED_SEPARATORS: [&str; 3] = ["%2e", "%2f", "%5c"];

/// One provider's reach.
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
