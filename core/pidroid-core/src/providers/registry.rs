//! Every provider PiDroid knows, from one source (plan 2g Task 4): the built-in table, the saved
//! custom providers and the stored credentials. Routes, the broker's `model:` list, usability
//! and the Settings statuses are all derived here, so a key change and a provider save give the
//! same result ([`crate::agent::Agent::apply_providers`]).
//!
//! **Usable** (spec "Model routes and egress", C16): a built-in with a usable credential, or a
//! custom provider with at least one model whose key is stored or that takes none. **Routed**
//! (Decision 3): a built-in with a usable credential, and every saved custom provider, usable or
//! not. A usable credential is a stored one whose binding is exactly the row's binding for its
//! method (`method_binding`) and whose kind fits that method: an API key for `api_key` and for
//! an OAuth method that yields a key, an `oauth` entry of that method for one that yields
//! tokens; and not expired. One bound elsewhere (a restore, a key whose base URL changed, a
//! secret set by hand, a method the row does not list) is not that provider's.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::custom::{CustomProvider, CUSTOM_ID_PREFIX};
use super::builtin::{AuthMethod, OAuthResult};
use super::{
    builtin, builtin_binding, builtin_route, method_binding, row_origins, BUILTINS,
    PROVIDER_SECRET_PREFIX,
};
use crate::egress::routes::ModelRoute;
use crate::egress::SecretBinding;
use crate::secrets::{CredentialKind, CredentialState};

/// A provider's state for Settings (Copy, "Provider statuses"; Decision 9 for custom ones).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderStatus {
    /// A built-in without a usable credential.
    NoKey,
    /// Its key is stored.
    KeyStored,
    /// A custom provider that takes no key (and has models).
    NoKeyNeeded,
    /// A custom provider that takes a key, with models and none stored.
    KeyNeeded,
    /// A custom provider without models.
    NoModels,
    /// Signed in through an OAuth method (C20).
    SignedIn,
    /// The sign-in expired and needs doing again (C20).
    Expired,
}

impl ProviderStatus {
    /// The status as Settings shows it (trusted Rust text).
    pub fn text(&self) -> &'static str {
        match self {
            Self::NoKey => "No key",
            Self::KeyStored => "Key stored",
            Self::NoKeyNeeded => "No key needed",
            Self::KeyNeeded => "Key needed",
            Self::NoModels => "No models",
            Self::SignedIn => "Signed in",
            Self::Expired => "Sign in again",
        }
    }
}

/// A provider's counted credential: the method it was stored for and its state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCredential {
    pub method: String,
    pub state: CredentialState,
}

/// The providers and their credentials.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Registry {
    /// The saved custom providers, by name.
    pub customs: Vec<CustomProvider>,
    /// Provider id → its stored credential, for credentials bound as the provider binds them.
    pub credentials: BTreeMap<String, ProviderCredential>,
}

impl Registry {
    /// The registry of `customs` and the stored secrets `stored` ([`crate::secrets::SecretStore::list`]):
    /// a `provider-<id>` entry counts for a shipped built-in or a saved custom provider `<id>`
    /// when its binding is the one the provider gives that method and its kind fits the method.
    /// Other entries are ignored.
    pub fn new(
        mut customs: Vec<CustomProvider>,
        stored: Vec<(SecretBinding, CredentialState)>,
    ) -> Self {
        customs.sort_by(|a, b| a.name.cmp(&b.name));
        let mut credentials = BTreeMap::new();
        for (binding, state) in stored {
            let Some(id) = binding
                .name
                .strip_prefix(PROVIDER_SECRET_PREFIX)
                .filter(|id| !id.is_empty())
            else {
                continue;
            };
            let counts = match builtin(id) {
                Some(b) => {
                    method_binding(b, &binding.method).as_ref() == Some(&binding)
                        && match b.method(&binding.method) {
                            Some(AuthMethod::ApiKey(_)) => state.kind == CredentialKind::ApiKey,
                            Some(AuthMethod::OAuth(m)) => match m.result {
                                OAuthResult::Key => state.kind == CredentialKind::ApiKey,
                                OAuthResult::Tokens => state.kind == CredentialKind::Oauth,
                            },
                            None => false,
                        }
                }
                None => {
                    state.kind == CredentialKind::ApiKey
                        && customs
                            .iter()
                            .find(|c| c.id() == id)
                            .is_some_and(|c| c.binding() == binding)
                }
            };
            if counts {
                credentials.insert(
                    id.to_owned(),
                    ProviderCredential {
                        method: binding.method.clone(),
                        state,
                    },
                );
            }
        }
        Self {
            customs,
            credentials,
        }
    }

    /// Saved custom provider `id` (`custom-<name>`).
    pub fn custom(&self, id: &str) -> Option<&CustomProvider> {
        id.strip_prefix(CUSTOM_ID_PREFIX)?;
        self.customs.iter().find(|c| c.id() == id)
    }

    /// Whether provider `id` has a counted credential that is not expired.
    pub fn has_usable_credential(&self, id: &str) -> bool {
        self.credentials.get(id).is_some_and(|c| !c.state.expired)
    }

    /// Whether provider `id`'s sign-in expired: counted, and needing a new sign-in.
    pub fn is_expired(&self, id: &str) -> bool {
        self.credentials.get(id).is_some_and(|c| c.state.expired)
    }

    /// The method of provider `id`'s counted credential.
    pub fn active_method(&self, id: &str) -> Option<&str> {
        self.credentials.get(id).map(|c| c.method.as_str())
    }

    /// The usable providers: built-ins in table order, then custom providers by name.
    pub fn usable(&self) -> Vec<String> {
        self.keyed_builtins()
            .map(|b| b.id.to_owned())
            .chain(
                self.customs
                    .iter()
                    .filter(|c| {
                        !c.models.is_empty() && (!c.key || self.has_usable_credential(&c.id()))
                    })
                    .map(CustomProvider::id),
            )
            .collect()
    }

    /// The model routes (C16): every built-in with a usable credential, every saved custom
    /// provider.
    pub fn routes(&self) -> Vec<ModelRoute> {
        self.keyed_builtins()
            .filter_map(builtin_route)
            .chain(self.customs.iter().map(CustomProvider::route))
            .collect()
    }

    /// The providers `model:` is allowed for (Decision 3): those with a route, in
    /// [`Self::routes`]'s order.
    pub fn routed(&self) -> Vec<String> {
        self.routes().into_iter().map(|r| r.provider).collect()
    }

    /// Provider `id`'s status; `None` for an id that is no shipped built-in or saved custom
    /// provider. Custom precedence (Decision 9): `No models`, then `Key needed`, then `Key
    /// stored` / `No key needed`.
    pub fn status(&self, id: &str) -> Option<ProviderStatus> {
        let keyed = self.has_usable_credential(id);
        if let Some(b) = builtin(id) {
            let cred = self.credentials.get(id);
            let oauth = cred.is_some_and(|c| {
                matches!(b.method(&c.method), Some(AuthMethod::OAuth(_)))
            });
            return Some(match cred {
                Some(c) if oauth && c.state.expired => ProviderStatus::Expired,
                Some(_) if oauth => ProviderStatus::SignedIn,
                Some(_) if keyed => ProviderStatus::KeyStored,
                _ => ProviderStatus::NoKey,
            });
        }
        let c = self.custom(id)?;
        Some(if c.models.is_empty() {
            ProviderStatus::NoModels
        } else if !c.key {
            ProviderStatus::NoKeyNeeded
        } else if keyed {
            ProviderStatus::KeyStored
        } else {
            ProviderStatus::KeyNeeded
        })
    }

    /// Provider `id`'s display name (trusted Rust text: the table's, or the name the user saved).
    pub fn name(&self, id: &str) -> Option<String> {
        match builtin(id) {
            Some(b) => Some(b.name.to_owned()),
            None => self.custom(id).map(|c| c.name.clone()),
        }
    }

    /// The `(origin, owner name)` of every provider (C3): each built-in row's origin and each
    /// saved custom provider's but `except` (a custom provider's name).
    pub fn taken_origins(&self, except: Option<&str>) -> Vec<(String, String)> {
        BUILTINS
            .iter()
            .flat_map(|b| {
                row_origins(b)
                    .into_iter()
                    .map(|o| (o.to_owned(), b.name.to_owned()))
            })
            .chain(
                self.customs
                    .iter()
                    .filter(|c| Some(c.name.as_str()) != except)
                    .map(|c| (c.origin(), c.name.clone())),
            )
            .collect()
    }

    /// The providers the runtime registers (boot config and `setProviders`, spec "Boot, runtime
    /// and the conversation's provider"): every shipped built-in in table order, with its `env`
    /// and `placeholder` only while it has a usable credential; then every saved custom provider
    /// by name, with its `name`, `baseUrl` and `models`, its `env` when it takes a key, and its
    /// `placeholder` while that key is stored. Placeholders and names only: never a key.
    pub fn boot_providers(&self) -> Vec<Value> {
        let builtins = BUILTINS.iter().filter_map(|b| {
            let m = b.api_key()?;
            let mut p = json!({"id": b.id, "kind": "builtin"});
            if self.has_usable_credential(b.id) {
                p["env"] = json!(m.env);
                p["placeholder"] = json!(builtin_binding(b)?.placeholder());
                // How pi-ai gets it (C19): tokens arrive as an `oauth` credential, a key (an OpenRouter
                // sign-in's too) as an `api_key`.
                p["credential"] = json!(match self.credentials.get(b.id).map(|c| c.state.kind) {
                    Some(CredentialKind::Oauth) => "oauth",
                    _ => "api_key",
                });
            }
            Some(p)
        });
        let customs = self.customs.iter().map(|c| {
            let id = c.id();
            let mut p = json!({
                "id": id,
                "kind": "custom",
                "name": c.name,
                "baseUrl": c.base_url,
                "models": c.models,
            });
            if c.key {
                p["env"] = json!(c.env());
                if self.has_usable_credential(&id) {
                    p["placeholder"] = json!(c.binding().placeholder());
                }
            }
            p
        });
        builtins.chain(customs).collect()
    }

    fn keyed_builtins(&self) -> impl Iterator<Item = &'static super::BuiltinProvider> + '_ {
        BUILTINS.iter().filter(|b| self.has_usable_credential(b.id))
    }
}
