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

use super::builtin::{AuthMethod, OAuthResult};
use super::custom::{CustomProvider, CUSTOM_ID_PREFIX};
use super::extension::ExtProvider;
use super::{
    builtin, builtin_binding, builtin_owners, builtin_route, method_binding, BUILTINS,
    PROVIDER_SECRET_PREFIX,
};
use crate::egress::routes::ModelRoute;
use crate::egress::SecretBinding;
use crate::ext::providers::EXT_ID_PREFIX;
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
    /// An extension provider whose extension is disabled.
    ExtensionOff,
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
            Self::ExtensionOff => "Extension off",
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
    /// The extension providers, built-ins' first ([`super::extension::ext_providers`]).
    pub exts: Vec<ExtProvider>,
    /// Provider id → its stored credential, for credentials bound as the provider binds them.
    pub credentials: BTreeMap<String, ProviderCredential>,
}

impl Registry {
    /// The registry of `customs`, the extension providers `exts` and the stored secrets `stored`
    /// ([`crate::secrets::SecretStore::list`]): a `provider-<id>` entry counts for a shipped
    /// built-in, a saved custom provider or a declared extension provider `<id>` when its binding
    /// is the one the provider gives that method and its kind fits the method. Other entries are
    /// ignored.
    pub fn new(
        mut customs: Vec<CustomProvider>,
        exts: Vec<ExtProvider>,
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
                None if id.starts_with(EXT_ID_PREFIX) => {
                    state.kind == CredentialKind::ApiKey
                        && exts
                            .iter()
                            .find(|e| e.decl.id == id)
                            .is_some_and(|e| e.decl.binding().as_ref() == Some(&binding))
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
            exts,
            credentials,
        }
    }

    /// Saved custom provider `id` (`custom-<name>`).
    pub fn custom(&self, id: &str) -> Option<&CustomProvider> {
        id.strip_prefix(CUSTOM_ID_PREFIX)?;
        self.customs.iter().find(|c| c.id() == id)
    }

    /// `read`, the stored secrets with their values, without the keys egress must not apply: an
    /// extension provider's key this registry does not count (its binding differs from the
    /// declared one, or the provider is no longer declared) or whose extension is off. The secret stays stored, so the user
    /// can still remove it; egress neither injects it nor treats the provider as keyed.
    pub fn live_bindings(
        &self,
        read: Vec<(SecretBinding, String)>,
    ) -> Vec<(SecretBinding, String)> {
        read.into_iter()
            .filter(|(b, _)| {
                match b
                    .name
                    .strip_prefix(PROVIDER_SECRET_PREFIX)
                    .filter(|id| id.starts_with(EXT_ID_PREFIX))
                {
                    Some(id) => {
                        self.ext(id).is_some_and(|e| e.enabled) && self.has_usable_credential(id)
                    }
                    None => true,
                }
            })
            .collect()
    }

    /// Extension provider `id` (`ext-<name>`).
    pub fn ext(&self, id: &str) -> Option<&ExtProvider> {
        id.strip_prefix(EXT_ID_PREFIX)?;
        self.exts.iter().find(|e| e.decl.id == id)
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

    /// The usable providers: built-ins in table order, then custom providers by name, then the
    /// extension providers whose extension is on and whose key is stored or not needed.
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
            .chain(
                self.exts
                    .iter()
                    .filter(|e| {
                        e.enabled
                            && (e.decl.key.is_none() || self.has_usable_credential(&e.decl.id))
                    })
                    .map(|e| e.decl.id.clone()),
            )
            .collect()
    }

    /// The model routes (C16): every built-in with a usable credential, every saved custom
    /// provider, then every route of every extension provider whose extension is on, usable or not.
    pub fn routes(&self) -> Vec<ModelRoute> {
        self.keyed_builtins()
            .filter_map(builtin_route)
            .chain(self.customs.iter().map(CustomProvider::route))
            .chain(
                self.exts
                    .iter()
                    .filter(|e| e.enabled)
                    .flat_map(|e| e.decl.routes()),
            )
            .collect()
    }

    /// The providers `model:` is allowed for (Decision 3): those with a route, in
    /// [`Self::routes`]'s order, each once (an extension provider has a route per origin).
    pub fn routed(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for r in self.routes().into_iter().filter(|r| !r.tool) {
            if !out.contains(&r.provider) {
                out.push(r.provider);
            }
        }
        out
    }

    /// Provider `id`'s status; `None` for an id that is no shipped built-in or saved custom
    /// provider. Custom precedence (Decision 9): `No models`, then `Key needed`, then `Key
    /// stored` / `No key needed`.
    pub fn status(&self, id: &str) -> Option<ProviderStatus> {
        let keyed = self.has_usable_credential(id);
        if let Some(b) = builtin(id) {
            let cred = self.credentials.get(id);
            let oauth =
                cred.is_some_and(|c| matches!(b.method(&c.method), Some(AuthMethod::OAuth(_))));
            return Some(match cred {
                Some(c) if oauth && c.state.expired => ProviderStatus::Expired,
                Some(_) if oauth => ProviderStatus::SignedIn,
                Some(_) if keyed => ProviderStatus::KeyStored,
                _ => ProviderStatus::NoKey,
            });
        }
        if let Some(e) = self.ext(id) {
            return Some(if !e.enabled {
                ProviderStatus::ExtensionOff
            } else if e.decl.key.is_none() {
                ProviderStatus::NoKeyNeeded
            } else if keyed {
                ProviderStatus::KeyStored
            } else {
                ProviderStatus::KeyNeeded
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

    /// Provider `id`'s display name: the table's (Rust text), the name the user saved for a custom
    /// provider, or the name an extension declares (the extension's text, not trusted: a picker
    /// shows it with an `Extension` badge).
    pub fn name(&self, id: &str) -> Option<String> {
        match builtin(id) {
            Some(b) => Some(b.name.to_owned()),
            None => match self.ext(id) {
                Some(e) => Some(e.decl.name.clone()),
                None => self.custom(id).map(|c| c.name.clone()),
            },
        }
    }

    /// The `(origin, owner name)` of every provider: [`builtin_owners`], then each saved custom
    /// provider's, then each origin of each extension provider (its extension on or off). Only the MCP save reads it.
    pub fn provider_origins(&self) -> Vec<(String, String)> {
        builtin_owners()
            .into_iter()
            .chain(self.customs.iter().map(|c| (c.origin(), c.name.clone())))
            .chain(self.exts.iter().flat_map(|e| {
                e.decl
                    .origins
                    .iter()
                    .map(|o| (o.origin.clone(), e.decl.name.clone()))
            }))
            .collect()
    }

    /// The providers the runtime registers (boot config and `setProviders`, spec "Boot, runtime
    /// and the conversation's provider"): every shipped built-in in table order, with its `env`
    /// and `placeholder` only while it has a usable credential; then every saved custom provider
    /// by name, with its `name`, `baseUrl` and `models`, its `env` when it takes a key, and its
    /// `placeholder` while that key is stored; then each extension provider whose extension is
    /// on, as `{id, kind: "extension", ext, name}` with its `placeholder` while its key counts
    /// (the JS provider owns its base URL and models). Placeholders and names only: never a key.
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
        let exts = self.exts.iter().filter(|e| e.enabled).map(|e| {
            let mut p = json!({
                "id": e.decl.id,
                "kind": "extension",
                "ext": e.ext,
                "name": e.decl.name,
            });
            if let Some(b) = e.decl.binding() {
                if self.has_usable_credential(&e.decl.id) {
                    p["placeholder"] = json!(b.placeholder());
                }
            }
            p
        });
        builtins.chain(customs).chain(exts).collect()
    }

    fn keyed_builtins(&self) -> impl Iterator<Item = &'static super::BuiltinProvider> + '_ {
        BUILTINS.iter().filter(|b| self.has_usable_credential(b.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ext::{ExtKey, ExtOrigin, ExtProviderDecl};

    const ORIGIN: &str = "https://inference.example";

    fn decl(id: &str, keyed: bool, origins: &[&str]) -> ExtProviderDecl {
        ExtProviderDecl {
            tool_origins: vec![],
            id: id.into(),
            name: "Example".into(),
            key_hint: None,
            key: keyed.then(|| ExtKey {
                origins: vec![ORIGIN.into()],
                header: "authorization".into(),
                prefix: "Bearer ".into(),
            }),
            origins: origins
                .iter()
                .map(|o| ExtOrigin {
                    origin: (*o).into(),
                    path_prefix: None,
                    methods: None,
                    local_network: false,
                })
                .collect(),
        }
    }

    fn ext(decl: ExtProviderDecl, enabled: bool) -> ExtProvider {
        ExtProvider {
            decl,
            ext: "example".into(),
            enabled,
        }
    }

    fn stored(decl: &ExtProviderDecl) -> (SecretBinding, CredentialState) {
        (
            decl.binding().expect("a keyed provider"),
            CredentialState {
                kind: CredentialKind::ApiKey,
                expired: false,
            },
        )
    }

    #[test]
    fn ext_provider_usable_needs_key() {
        let d = decl("ext-a", true, &[ORIGIN]);
        let bare = Registry::new(vec![], vec![ext(d.clone(), true)], vec![]);
        assert!(!bare.usable().contains(&"ext-a".to_owned()));
        assert_eq!(bare.status("ext-a"), Some(ProviderStatus::KeyNeeded));
        // Routed without a key: keyless fetches of the provider run before one is entered.
        assert_eq!(bare.routed(), ["ext-a"]);
        let keyed = Registry::new(vec![], vec![ext(d.clone(), true)], vec![stored(&d)]);
        assert!(keyed.usable().contains(&"ext-a".to_owned()));
        assert_eq!(keyed.status("ext-a"), Some(ProviderStatus::KeyStored));
        assert_eq!(keyed.name("ext-a").as_deref(), Some("Example"));
        assert_eq!(keyed.ext("ext-a").map(|e| e.ext.as_str()), Some("example"));
        assert!(keyed.ext("custom-a").is_none());
    }

    #[test]
    fn keyless_ext_provider_usable() {
        let d = decl("ext-a", false, &[ORIGIN]);
        let reg = Registry::new(vec![], vec![ext(d, true)], vec![]);
        assert!(reg.usable().contains(&"ext-a".to_owned()));
        assert_eq!(reg.status("ext-a"), Some(ProviderStatus::NoKeyNeeded));
    }

    #[test]
    fn disabled_ext_provider_not_routed() {
        let d = decl("ext-a", true, &[ORIGIN]);
        let reg = Registry::new(vec![], vec![ext(d.clone(), false)], vec![stored(&d)]);
        assert!(reg.usable().is_empty());
        assert!(reg.routes().is_empty());
        assert!(reg.routed().is_empty());
        assert_eq!(reg.status("ext-a"), Some(ProviderStatus::ExtensionOff));
        assert_eq!(ProviderStatus::ExtensionOff.text(), "Extension off");
        assert!(reg.boot_providers().iter().all(|p| p["id"] != "ext-a"));
        // The row stays, with its key counted, so the key can be removed.
        assert!(reg.has_usable_credential("ext-a"));
        assert_eq!(reg.name("ext-a").as_deref(), Some("Example"));
    }

    #[test]
    fn disabled_ext_key_not_loaded() {
        let d = decl("ext-a", true, &[ORIGIN]);
        let read = || vec![(d.binding().unwrap(), "test-key".to_owned())];
        let names = |reg: &Registry| -> Vec<String> {
            reg.live_bindings(read())
                .into_iter()
                .map(|(b, _)| b.name)
                .collect()
        };
        let on = Registry::new(vec![], vec![ext(d.clone(), true)], vec![stored(&d)]);
        assert_eq!(names(&on), ["provider-ext-a"]);
        // The key stays stored and counted (the row can remove it), but egress does not load it.
        let off = Registry::new(vec![], vec![ext(d.clone(), false)], vec![stored(&d)]);
        assert!(off.has_usable_credential("ext-a"));
        assert!(names(&off).is_empty());
    }

    #[test]
    fn key_binding_change_uncounts_key() {
        let old = decl("ext-a", true, &[ORIGIN]);
        let mut new = old.clone();
        let moved = "https://other.example";
        new.origins.push(ExtOrigin {
            origin: moved.into(),
            path_prefix: None,
            methods: None,
            local_network: false,
        });
        new.key.as_mut().unwrap().origins = vec![moved.into()];
        let reg = Registry::new(vec![], vec![ext(new.clone(), true)], vec![stored(&old)]);
        assert!(!reg.has_usable_credential("ext-a"));
        assert_eq!(reg.status("ext-a"), Some(ProviderStatus::KeyNeeded));
        assert!(!reg.usable().contains(&"ext-a".to_owned()));
        let p = &reg.boot_providers()[BUILTINS.iter().filter(|b| b.api_key().is_some()).count()];
        assert_eq!(p["id"], "ext-a");
        assert!(p.get("placeholder").is_none());
        // A changed header or prefix uncounts it as well.
        let mut slot = old.clone();
        slot.key.as_mut().unwrap().header = "x-api-key".into();
        slot.key.as_mut().unwrap().prefix = String::new();
        let reg = Registry::new(vec![], vec![ext(slot, true)], vec![stored(&old)]);
        assert!(!reg.has_usable_credential("ext-a"));
        // Re-declared as it was, the key counts again.
        let reg = Registry::new(vec![], vec![ext(old.clone(), true)], vec![stored(&old)]);
        assert!(reg.has_usable_credential("ext-a"));
        // A key of another kind never counts.
        let (b, mut state) = stored(&old);
        state.kind = CredentialKind::Oauth;
        let reg = Registry::new(vec![], vec![ext(old, true)], vec![(b, state)]);
        assert!(!reg.has_usable_credential("ext-a"));
    }

    #[test]
    fn boot_providers_lists_extension_kind() {
        let keyed = decl("ext-a", true, &[ORIGIN, "https://verify.example"]);
        let free = decl("ext-b", false, &[ORIGIN]);
        let reg = Registry::new(
            vec![],
            vec![ext(keyed.clone(), true), ext(free, true)],
            vec![stored(&keyed)],
        );
        let all = reg.boot_providers();
        let n = all.len();
        assert_eq!(
            all[n - 2..],
            [
                json!({"id": "ext-a", "kind": "extension", "ext": "example",
                       "name": "Example", "placeholder": "pidroid-secret:provider-ext-a"}),
                json!({"id": "ext-b", "kind": "extension", "ext": "example", "name": "Example"}),
            ]
        );
        // Without the key: no placeholder.
        let reg = Registry::new(vec![], vec![ext(keyed, true)], vec![]);
        let all = reg.boot_providers();
        assert_eq!(
            all[all.len() - 1],
            json!({"id": "ext-a", "kind": "extension", "ext": "example", "name": "Example"})
        );
    }

    #[test]
    fn builtin_provider_always_enabled() {
        let mut derived = crate::jsbuild::derived::Derived::default();
        derived
            .providers
            .insert("tinfoil".into(), vec![decl("ext-tinfoil", true, &[ORIGIN])]);
        let exts = super::super::extension::ext_providers(&derived, &[]);
        assert_eq!(exts.len(), 1);
        assert!(exts[0].enabled);
        assert_eq!(exts[0].ext, "tinfoil");
        let reg = Registry::new(vec![], exts, vec![]);
        assert_eq!(reg.status("ext-tinfoil"), Some(ProviderStatus::KeyNeeded));
        assert_eq!(reg.routed(), ["ext-tinfoil"]);
    }

    #[test]
    fn shared_origin_between_providers_allowed() {
        let a = decl("ext-a", false, &[ORIGIN]);
        let b = decl("ext-b", false, &[ORIGIN]);
        let reg = Registry::new(vec![], vec![ext(a, true), ext(b, true)], vec![]);
        assert_eq!(reg.routed(), ["ext-a", "ext-b"]);
        let owners = reg.provider_origins();
        assert_eq!(owners.iter().filter(|(o, _)| o == ORIGIN).count(), 2);
    }
}
