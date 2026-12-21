//! Settings → Providers (plan 2g Task 4, Decision 13; spec "Custom providers (Rust)", C4,
//! C18, C20; the 2i save rules). The built-ins are the table's rows; the custom providers are `config/providers.json`
//! ([`CustomStore`]); each key is the secret `provider-<id>`. Every view and change goes through
//! one [`Registry`] built from both and the stored credentials.
//!
//! As for MCP servers (`app.rs`, "Settings → MCP servers"), every call holds `boot_lock`: with
//! the agent running, its own secret store is changed and [`Agent::apply_providers`] applies the
//! change live (C4: egress, the broker's list and the runtime's `setProviders`); otherwise the
//! data directory's, opened meanwhile so no boot takes it. The first usable provider (a key
//! saved, or a custom provider saved usable) boots a stopped agent (Decision 8).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use url::Url;
use zeroize::Zeroizing;

use crate::agent::{Agent, AgentError};
use crate::app::{App, AppError, AppStatus, McpKeys};
use crate::ext::providers::EXT_ID_PREFIX;
use crate::mcp::McpStore;
use crate::providers::custom::{check_key, CustomModel, CustomProvider, CustomStore};
use crate::providers::fetch::{fetch_models, FetchedModels};
use crate::providers::registry::Registry;
use crate::providers::{builtin, builtin_binding, builtin_owners, secret_name, BUILTINS};
use crate::ui::api::types::{
    UiAuthKind, UiAuthMethod, UiCustomModel, UiCustomProviderInput, UiProvider,
};

/// The one auth method 2g ships (C20).
const API_KEY_METHOD: &str = "api_key";

/// The provider the interim one-argument JNI `setProviderKey` stores a key for: the
/// alphabetically first shipped row. No row is named (C21).
#[cfg(target_os = "android")]
pub(crate) fn interim_provider() -> Option<&'static crate::providers::BuiltinProvider> {
    BUILTINS.iter().min_by_key(|b| b.name)
}

/// The custom provider and the name it replaces (`None`: a new one) that Settings' `input` saves.
/// `Accepts images` is `["text","image"]`; otherwise the default `["text"]`.
pub(crate) fn custom_of(input: UiCustomProviderInput) -> (CustomProvider, Option<String>) {
    let provider = CustomProvider {
        name: input.name,
        base_url: input.base_url,
        local_network: input.local_network,
        key: input.takes_key,
        models: input
            .models
            .into_iter()
            .map(|m| CustomModel {
                id: m.id,
                name: m.name,
                context_window: m.context_window,
                input: m.images.then(|| vec!["text".into(), "image".into()]),
            })
            .collect(),
    };
    (provider, input.original)
}

/// The refusal of a Secrets-page removal of provider `id`'s credential (`provider_key`).
pub(crate) fn provider_key_refusal(id: &str) -> AppError {
    let name = builtin(id)
        .map(|b| b.name.to_owned())
        .or_else(|| {
            id.strip_prefix(crate::providers::custom::CUSTOM_ID_PREFIX)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| id.to_owned());
    let name = crate::mcp::config::shown(&name);
    AppError::ProviderKey(format!(
        "This is the {name} provider key; remove it in Settings → Providers"
    ))
}

impl App {
    /// Every provider for Settings: the built-ins in table order, then the custom providers by
    /// name, each with its Rust-worded status. Never a key.
    pub async fn providers(&self) -> Result<Vec<UiProvider>, AppError> {
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        let reg = self.registry(&CustomStore::open(&self.config_dir())?, &keys)?;
        // The running agent's model list, the one `App::models` filters; none while stopped.
        let mut counts = HashMap::<String, u32>::new();
        let mut refreshable = HashSet::<String>::new();
        if let Some(agent) = slot.as_ref() {
            match agent.refreshable_providers().await {
                Ok(ids) => refreshable.extend(ids),
                Err(e) => {
                    log::warn!(target: "pidroid::ui", "reading the refreshable providers: {e}")
                }
            }
            match agent.models().await {
                Ok(models) => {
                    for m in models {
                        *counts.entry(m.provider).or_default() += 1;
                    }
                }
                Err(e) => log::warn!(target: "pidroid::ui", "reading the model list: {e}"),
            }
        }
        Ok(ui_providers(&reg, &counts, &refreshable))
    }

    /// Stores `key` as provider `provider`'s API key: a built-in id, or a saved custom
    /// provider that takes a key (`custom-<name>`). The key's rule is checked first. With the
    /// agent running it is applied live ([`Agent::apply_providers`]: egress uses it from its
    /// next hop, the runtime's provider gets its placeholder); otherwise it is stored and the
    /// agent booted (the gate: any usable provider), even while paused (the UI calls
    /// [`App::app_opened`] first, which unpauses). While `Failed` it first recovers as
    /// [`App::app_opened`] does; if that cannot close the failed agent in time it stores
    /// nothing and returns [`AgentError::CloseTimeout`].
    pub async fn set_provider_key(
        self: &Arc<Self>,
        provider: &str,
        key: &str,
    ) -> Result<AppStatus, AppError> {
        check_key(key)?;
        {
            let _boot = self.boot_lock.lock().await;
            if !self.clear_failed().await {
                return Err(AgentError::CloseTimeout(
                    "failed agent still busy; key not stored".into(),
                )
                .into());
            }
            let running = {
                let slot = self.agent.read().await;
                let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
                let customs = CustomStore::open(&self.config_dir())?;
                let (binding, local) = match builtin(provider).and_then(builtin_binding) {
                    Some(b) => (b, false),
                    None if provider.starts_with(EXT_ID_PREFIX) => {
                        // The declaration of an extension provider decides where its key goes;
                        // an id the registry does not know has no place for one.
                        let reg = self.registry(&customs, &keys)?;
                        let e = reg.ext(provider).ok_or_else(|| no_provider(provider))?;
                        let binding = e.decl.binding().ok_or_else(|| {
                            AppError::Invalid("This provider takes no key".into())
                        })?;
                        let local = e.decl.key_origins_local();
                        (binding, local)
                    }
                    None => {
                        let c = customs
                            .providers()
                            .iter()
                            .find(|c| c.key && c.id() == provider)
                            .ok_or_else(|| no_provider(provider))?;
                        (c.binding(), c.local_network)
                    }
                };
                keys.set_token(binding, key, local)?;
                self.apply(slot.as_ref(), &customs, &keys).await?;
                slot.is_some()
            };
            if running {
                return Ok(self.status());
            }
            self.boot_locked().await;
        }
        self.wake();
        Ok(self.status())
    }

    /// Removes provider `provider`'s credential, whatever its kind (a key now; a sign-in later,
    /// C20). A running agent applies it live: its egress stops using the key from its next hop,
    /// and the runtime's provider loses its placeholder. The last usable provider's removal does
    /// not stop the agent; new turns meet the no-key check.
    pub async fn remove_provider_credential(&self, provider: &str) -> Result<(), AppError> {
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        let customs = CustomStore::open(&self.config_dir())?;
        // An extension provider's key can be removed while its extension is off, and after the
        // extension is gone, as long as the key is stored.
        let secret = secret_name(provider);
        let known = builtin(provider).is_some()
            || customs.providers().iter().any(|c| c.id() == provider)
            || self.registry(&customs, &keys)?.ext(provider).is_some()
            || (provider.starts_with(EXT_ID_PREFIX)
                && keys.list()?.iter().any(|(b, _)| b.name == secret));
        if !known {
            return Err(no_provider(provider));
        }
        let removed = keys.remove_token(&secret);
        self.apply(slot.as_ref(), &customs, &keys).await?;
        removed
    }

    /// Adds custom provider `input` (`original` is `None`) or replaces provider `original`,
    /// whose name it must keep (C18). In order: the key's rule (an empty key is none) and every
    /// save rule ([`CustomStore::prepare`], with the MCP servers' origins, and the built-ins' for On my local network, 2i Q4, Q5)
    /// are checked; `providers.json` is written; then the key is written, or removed when it is
    /// not the provider's any more ([`crate::providers::custom::PreparedSave::drops_key`]) or
    /// the provider takes none, or kept when none is given; a dropped key is removed before a
    /// new one is written. A failed key write or removal leaves the provider saved (`Key
    /// needed`) and returns `Provider saved, but the key could not be stored: <reason>. Enter
    /// it again.` A running agent applies the change either way; a stopped one boots once the
    /// saved provider makes some provider usable (Decision 8), even while paused, as
    /// [`App::set_provider_key`] does. While `Failed` it first recovers as
    /// [`App::set_provider_key`] does (or stores nothing and returns
    /// [`AgentError::CloseTimeout`]).
    pub async fn save_custom_provider(
        self: &Arc<Self>,
        input: CustomProvider,
        original: Option<String>,
        key: Option<Zeroizing<String>>,
    ) -> Result<AppStatus, AppError> {
        let key = key.filter(|k| !k.is_empty());
        if let Some(k) = &key {
            check_key(k)?;
        }
        let boot_lock = self.boot_lock.lock().await;
        self.save_custom_locked(boot_lock, input, original, key)
            .await
    }

    /// [`App::save_custom_provider`] once its key is checked, under `boot_lock`.
    async fn save_custom_locked(
        self: &Arc<Self>,
        boot_lock: tokio::sync::MutexGuard<'_, ()>,
        input: CustomProvider,
        original: Option<String>,
        key: Option<Zeroizing<String>>,
    ) -> Result<AppStatus, AppError> {
        if !self.clear_failed().await {
            return Err(AgentError::CloseTimeout(
                "failed agent still busy; provider not saved".into(),
            )
            .into());
        }
        let boot = {
            let slot = self.agent.read().await;
            let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
            let (store, key_write) = self.save_custom(&keys, input, original, key)?;
            self.apply(slot.as_ref(), &store, &keys).await?;
            key_write?;
            slot.is_none() && !self.registry(&store, &keys)?.usable().is_empty()
        };
        if boot {
            self.boot_locked().await;
            drop(boot_lock);
            self.wake();
        }
        Ok(self.status())
    }

    /// Lists saved custom provider `name`'s models from its server (spec "Fetch models", C9):
    /// `GET <baseUrl>/models` through the running agent's egress, on the provider's route with
    /// its key's placeholder while it takes one and the key is stored, metered, with no card
    /// ([`crate::providers::fetch::fetch_models`]). Settings are read under `boot_lock`, which
    /// is not held while the request runs, so the provider may be changed or deleted meanwhile:
    /// each hop is checked against the routes current then. [`AppError::NotRunning`] while
    /// stopped; `invalid` for a name no custom provider has; a failure is
    /// `Could not fetch models: <reason>`.
    pub async fn fetch_provider_models(&self, name: &str) -> Result<FetchedModels, AppError> {
        let (fetch, provider, placeholder) = {
            let _boot = self.boot_lock.lock().await;
            let slot = self.agent.read().await;
            let agent = self.running(&slot)?;
            let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
            let store = CustomStore::open(&self.config_dir())?;
            let provider = store.get(name).cloned().ok_or_else(|| no_provider(name))?;
            let reg = self.registry(&store, &keys)?;
            let placeholder = (provider.key && reg.has_usable_credential(&provider.id()))
                .then(|| provider.binding().placeholder());
            (agent.private_fetch().await?, provider, placeholder)
        };
        fetch_models(&fetch, &provider, placeholder)
            .await
            .map_err(|reason| AppError::Failed(format!("Could not fetch models: {reason}")))
    }

    /// Asks the runtime to refresh provider `provider`'s model list and returns when the running agent has it (the
    /// Settings button, offered where [`UiProvider::can_refresh_models`]; the runtime also refreshes a list at boot
    /// and when its key changes). pi-ai decides which providers have a list to refresh.
    /// [`AppError::NotRunning`] while stopped; `invalid` for an id no provider has; a failed fetch is
    /// `Could not refresh models: <reason>`, and the previous list stays; a provider that needs a key and has none
    /// stored cannot be refreshed (`Could not refresh models: add a key first`).
    pub async fn refresh_provider_models(&self, provider: &str) -> Result<(), AppError> {
        let slot = self.slot().await;
        let agent = self.running(&slot)?;
        if agent.registry()?.status(provider).is_none() {
            return Err(no_provider(provider));
        }
        if !agent.registry()?.usable().iter().any(|id| id == provider) {
            return Err(AppError::Failed(
                "Could not refresh models: add a key first".into(),
            ));
        }
        agent.refresh_models(provider).await.map_err(|e| {
            AppError::Failed(format!(
                "Could not refresh models: {}",
                crate::mcp::shown_reason(&e.to_string())
            ))
        })
    }

    /// Adds models `ids` to saved custom provider `name`, each with default fields, in one save
    /// checked by [`App::save_custom_provider`]'s rules (the model id rule, no duplicate, at most
    /// 200 in all); its key is kept. The number added.
    pub async fn add_provider_models(
        self: &Arc<Self>,
        name: &str,
        ids: Vec<String>,
    ) -> Result<u32, AppError> {
        let boot_lock = self.boot_lock.lock().await;
        let mut provider = CustomStore::open(&self.config_dir())?
            .get(name)
            .cloned()
            .ok_or_else(|| no_provider(name))?;
        let added = u32::try_from(ids.len()).unwrap_or(u32::MAX);
        provider
            .models
            .extend(ids.into_iter().map(|id| CustomModel {
                id,
                name: None,
                context_window: None,
                input: None,
            }));
        self.save_custom_locked(boot_lock, provider, Some(name.to_owned()), None)
            .await?;
        Ok(added)
    }

    /// [`App::save_custom_provider`]'s writes, in its order: the checks, `providers.json`, then
    /// the key. The store as saved, and the key write's outcome (the provider is saved either
    /// way).
    fn save_custom(
        &self,
        keys: &McpKeys<'_>,
        input: CustomProvider,
        original: Option<String>,
        key: Option<Zeroizing<String>>,
    ) -> Result<(CustomStore, Result<(), AppError>), AppError> {
        let mut store = CustomStore::open(&self.config_dir())?;
        let mcp = McpStore::open(&self.config_dir())?.origins();
        let prepared = store.prepare(input, original.as_deref(), &mcp, &builtin_owners())?;
        let drops_key = prepared.drops_key;
        let saved = prepared.provider.clone();
        store.commit_prepared(prepared)?;
        let secret = secret_name(&saved.id());
        // The reason is fixed text: the store's error names a device path (C18).
        let not_stored = |e: AppError| {
            log::warn!(target: "pidroid::ui", "storing a provider key: {e}");
            AppError::Failed(
                "Provider saved, but the key could not be stored: the key store could not be \
                 written. Enter it again."
                    .into(),
            )
        };
        // A dropped key goes before a new one is written: a custom binding depends only on the
        // origin, so an old key left by a failed write would still be bound to the new route
        // (C8, C18).
        let key_write = if drops_key || !saved.key {
            keys.remove_token(&secret).map_err(not_stored)
        } else {
            Ok(())
        }
        .and_then(|()| match &key {
            Some(k) if saved.key => keys
                .set_token(saved.binding(), k, saved.local_network)
                .map_err(not_stored),
            _ => Ok(()),
        });
        Ok((store, key_write))
    }

    /// Deletes custom provider `name`: `providers.json` first, then its key. A running agent
    /// applies the change either way.
    pub async fn delete_custom_provider(&self, name: &str) -> Result<(), AppError> {
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        let mut store = CustomStore::open(&self.config_dir())?;
        let gone = store.remove(name)?;
        let removed = keys.remove_token(&secret_name(&gone.id()));
        self.apply(slot.as_ref(), &store, &keys).await?;
        removed
    }

    /// The registry of `store`, the extension providers `keys` reads and the credentials in
    /// `keys`.
    fn registry(&self, store: &CustomStore, keys: &McpKeys<'_>) -> Result<Registry, AppError> {
        Ok(Registry::new(
            store.providers().to_vec(),
            keys.ext_providers(),
            keys.list()?,
        ))
    }

    /// Applies `store`'s providers and the keys stored now to a running `agent` (C4); nothing
    /// without one.
    pub(crate) async fn apply(
        &self,
        agent: Option<&Agent>,
        store: &CustomStore,
        keys: &McpKeys<'_>,
    ) -> Result<(), AppError> {
        if let Some(agent) = agent {
            agent.apply_providers(&self.registry(store, keys)?).await?;
        }
        Ok(())
    }
}

fn no_provider(id: &str) -> AppError {
    AppError::Invalid(format!(
        "No provider is named {}",
        crate::mcp::config::shown(id)
    ))
}

/// Every provider of `reg` for Settings, built-ins first. `counts` is the running agent's model
/// count per provider id (a built-in's `model_count`; empty while stopped).
fn ui_providers(
    reg: &Registry,
    counts: &HashMap<String, u32>,
    refreshable: &HashSet<String>,
) -> Vec<UiProvider> {
    let api_key = || UiAuthMethod {
        id: API_KEY_METHOD.into(),
        kind: UiAuthKind::ApiKey,
        label: "API key".into(),
    };
    let row =
        |id: String, name: String, kind: &str, origin: &str, takes_key: bool, model_count: u32| {
            // A built-in's OAuth methods in table order, then `API key`; a custom one has the
            // key alone.
            let methods: Vec<UiAuthMethod> = builtin(&id)
                .into_iter()
                .flat_map(|b| b.oauth_methods())
                .map(|m| UiAuthMethod {
                    id: m.id.into(),
                    kind: UiAuthKind::OAuth,
                    label: m.label.into(),
                })
                .chain(std::iter::once(api_key()))
                .collect();
            let status = reg.status(&id).expect("a provider of the registry");
            let has_key = reg.has_usable_credential(&id);
            UiProvider {
                status: status.into(),
                status_text: status.text().into(),
                methods,
                active_method: reg.active_method(&id).map(Into::into),
                account_label: None,
                key_hint: None,
                key_help: None,
                origin_host: origin_host(origin),
                has_key,
                takes_key,
                model_count,
                base_url: None,
                local_network: None,
                models: None,
                extension_name: None,
                can_refresh_models: refreshable.contains(&id),
                kind: kind.into(),
                name,
                id,
            }
        };
    let builtins = BUILTINS.iter().filter_map(|b| {
        let m = b.api_key()?;
        Some(UiProvider {
            key_hint: b.key_hint.map(Into::into),
            key_help: Some(b.key_help()),
            ..row(
                b.id.into(),
                b.name.into(),
                "builtin",
                m.origin,
                true,
                counts.get(b.id).copied().unwrap_or(0),
            )
        })
    });
    let customs = reg.customs.iter().map(|c| UiProvider {
        base_url: Some(c.base_url.clone()),
        local_network: Some(c.local_network),
        models: Some(
            c.models
                .iter()
                .map(|m| UiCustomModel {
                    id: m.id.clone(),
                    name: m.name.clone(),
                    context_window: m.context_window,
                    images: m.images(),
                })
                .collect(),
        ),
        ..row(
            c.id(),
            c.name.clone(),
            "custom",
            &c.origin(),
            c.key,
            u32::try_from(c.models.len()).unwrap_or(u32::MAX),
        )
    });
    let exts = reg.exts.iter().map(|e| {
        let d = &e.decl;
        // The key goes to its own origins; a provider without a key shows where it connects.
        let hosts: Vec<String> = match &d.key {
            Some(k) => k.origins.iter().map(|o| origin_host(o)).collect(),
            None => d.origins.iter().map(|o| origin_host(&o.origin)).collect(),
        };
        let mut r = row(
            d.id.clone(),
            d.name.clone(),
            "extension",
            "",
            d.key.is_some(),
            counts.get(&d.id).copied().unwrap_or(0),
        );
        // Only an API key: no sign-in, and nothing to enter for a provider without a key.
        r.methods = if d.key.is_some() {
            vec![api_key()]
        } else {
            Vec::new()
        };
        r.origin_host = hosts.join(", ");
        r.key_hint = d.key_hint.clone();
        r.extension_name = Some(e.ext.clone());
        r
    });
    builtins.chain(customs).chain(exts).collect()
}

/// The host of `origin`, with its port when that is not the scheme's default.
fn origin_host(origin: &str) -> String {
    Url::parse(origin)
        .ok()
        .and_then(|u| {
            let host = u.host_str()?.to_owned();
            Some(match u.port() {
                Some(p) => format!("{host}:{p}"),
                None => host,
            })
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ext::{ExtKey, ExtOrigin, ExtProviderDecl};
    use crate::providers::extension::ExtProvider;
    use crate::ui::api::types::UiProviderStatus;

    fn decl(id: &str, keyed: bool) -> ExtProviderDecl {
        ExtProviderDecl {
            tool_origins: vec![],
            id: id.into(),
            name: "Example".into(),
            key_hint: Some("example.test/keys".into()),
            key: keyed.then(|| ExtKey {
                origins: vec!["https://key.example.test".into()],
                header: "authorization".into(),
                prefix: "Bearer ".into(),
            }),
            origins: vec![
                ExtOrigin {
                    origin: "https://key.example.test".into(),
                    path_prefix: None,
                    methods: None,
                    local_network: false,
                },
                ExtOrigin {
                    origin: "https://api.example.test:8443".into(),
                    path_prefix: None,
                    methods: None,
                    local_network: false,
                },
            ],
        }
    }

    fn registry(decl: &ExtProviderDecl, enabled: bool) -> Registry {
        Registry::new(
            Vec::new(),
            vec![ExtProvider {
                decl: decl.clone(),
                ext: "example-ext".into(),
                enabled,
            }],
            Vec::new(),
        )
    }

    fn row_of(reg: &Registry, counts: &HashMap<String, u32>, id: &str) -> UiProvider {
        ui_providers(reg, counts, &HashSet::new())
            .into_iter()
            .find(|p| p.id == id)
            .unwrap_or_else(|| panic!("no row {id}"))
    }

    #[test]
    fn rows_include_extension_providers() {
        let d = decl("ext-a", true);
        let counts = HashMap::from([("ext-a".to_owned(), 3)]);
        let row = row_of(&registry(&d, true), &counts, "ext-a");
        assert_eq!(row.kind, "extension");
        assert_eq!(row.name, "Example");
        assert_eq!(row.extension_name.as_deref(), Some("example-ext"));
        assert_eq!(row.status_text, "Key needed");
        assert_eq!(row.key_hint.as_deref(), Some("example.test/keys"));
        assert_eq!(row.origin_host, "key.example.test");
        assert!(row.takes_key && !row.has_key);
        assert_eq!(row.model_count, 3);
        assert_eq!(row.methods.len(), 1);
        assert!(row.base_url.is_none() && row.models.is_none());

        // Off: its own status text, and the model count is the running agent's (none here).
        let off = row_of(&registry(&d, false), &HashMap::new(), "ext-a");
        assert_eq!(off.status_text, "Extension off");
        assert_eq!(off.status, UiProviderStatus::ExtensionOff);
        assert_eq!(off.model_count, 0);

        // No key: nothing to enter, and the row names where it connects.
        let open = row_of(
            &registry(&decl("ext-b", false), true),
            &HashMap::new(),
            "ext-b",
        );
        assert_eq!(open.status_text, "No key needed");
        assert!(!open.takes_key && open.methods.is_empty());
        assert_eq!(open.origin_host, "key.example.test, api.example.test:8443");

        // Built-ins keep their kind and have no extension.
        let rows = ui_providers(&registry(&d, true), &HashMap::new(), &HashSet::new());
        assert!(rows
            .iter()
            .filter(|p| p.kind == "builtin")
            .all(|p| p.extension_name.is_none()));
        assert_eq!(rows.last().map(|p| p.id.as_str()), Some("ext-a"));
    }
}
