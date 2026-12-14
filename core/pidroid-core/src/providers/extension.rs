//! Extension providers: the model providers extensions declare in `pidroid.providers`
//! ([`crate::ext::providers`]), as [`super::registry::Registry`] sees them. The declarations come
//! from the built-ins ([`crate::jsbuild::derived::Derived::providers`]) and from the installed
//! extensions' versions ([`crate::ext::ExtensionStore::versions`]).

use crate::ext::{ExtProviderDecl, ExtensionStore, ExtensionVersion};
use crate::jsbuild::derived::Derived;

/// One declared provider with the extension it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtProvider {
    pub decl: ExtProviderDecl,
    /// The extension's name: the built-in's, or the installed extension's.
    pub ext: String,
    /// Whether the extension is on. A built-in always is; an installed extension is while one of
    /// its versions is active.
    pub enabled: bool,
}

/// Every declared extension provider: the built-ins' first (always enabled), then the installed
/// extensions' by name. An installed extension contributes the declarations of its active
/// version, or of its latest version while none is active (then `enabled` is false).
/// `versions` is in [`crate::ext::ExtensionStore::versions`]'s order: by name, oldest first.
pub fn ext_providers(derived: &Derived, versions: &[ExtensionVersion]) -> Vec<ExtProvider> {
    let builtins = derived.providers.iter().flat_map(|(name, decls)| {
        decls.iter().map(|decl| ExtProvider {
            decl: decl.clone(),
            ext: name.clone(),
            enabled: true,
        })
    });
    // One version per name: the active one, else the latest.
    let mut chosen: Vec<&ExtensionVersion> = Vec::new();
    for v in versions {
        match chosen.iter().position(|c| c.name == v.name) {
            None => chosen.push(v),
            Some(i) if v.active || !chosen[i].active => chosen[i] = v,
            Some(_) => {}
        }
    }
    let installed = chosen.into_iter().flat_map(|v| {
        v.manifest.providers.iter().map(move |decl| ExtProvider {
            decl: decl.clone(),
            ext: v.name.clone(),
            enabled: v.active,
        })
    });
    builtins.chain(installed).collect()
}

/// The refusal for `decls`, the providers version of extension `name` declares, when another
/// extension (a built-in, or an installed one that is on or off) already declares one of the
/// ids: `pidroid.providers.<id>: extension <other> already declares this provider`. Another
/// version of `name` itself never clashes.
pub fn provider_clash(
    derived: &Derived,
    versions: &[ExtensionVersion],
    name: &str,
    decls: &[ExtProviderDecl],
) -> Result<(), String> {
    let taken = ext_providers(derived, versions);
    for d in decls {
        if let Some(other) = taken.iter().find(|p| p.decl.id == d.id && p.ext != name) {
            return Err(format!(
                "pidroid.providers.{}: extension {} already declares this provider",
                d.id, other.ext
            ));
        }
    }
    Ok(())
}

/// [`provider_clash`] against the current build's built-ins and `store`'s versions.
pub fn check_provider_clash(
    store: &ExtensionStore,
    name: &str,
    decls: &[ExtProviderDecl],
) -> Result<(), String> {
    let versions = store.versions().map_err(|e| e.to_string())?;
    provider_clash(&crate::jsbuild::derived::current(), &versions, name, decls)
}

/// [`ext_providers`] of the current build's built-ins and `store`'s versions. A store that
/// cannot be read yields the built-ins' alone, so no installed provider is routed on a guess.
pub fn current_ext_providers(store: &ExtensionStore) -> Vec<ExtProvider> {
    let versions = store.versions().unwrap_or_else(|e| {
        log::error!(target: "pidroid::providers", "reading the installed extensions: {e}");
        Vec::new()
    });
    ext_providers(&crate::jsbuild::derived::current(), &versions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ext::{ExtKey, ExtOrigin, Manifest};

    fn decl(id: &str) -> ExtProviderDecl {
        ExtProviderDecl {
            id: id.into(),
            name: id.into(),
            key_hint: None,
            key: Some(ExtKey {
                origins: vec!["https://a.example".into()],
                header: "authorization".into(),
                prefix: "Bearer ".into(),
            }),
            origins: vec![ExtOrigin {
                origin: "https://a.example".into(),
                path_prefix: None,
                methods: None,
                local_network: false,
            }],
        }
    }

    fn version(name: &str, version: &str, active: bool, id: &str) -> ExtensionVersion {
        ExtensionVersion {
            name: name.into(),
            version: version.into(),
            digest: String::new(),
            manifest: Manifest {
                name: name.into(),
                version: version.into(),
                description: None,
                entries: vec![],
                test: String::new(),
                capabilities: Default::default(),
                tool_views: serde_json::json!({}),
                providers: vec![decl(id)],
                pi_skills: None,
            },
            installed_ms: 0,
            active,
            load_error: None,
            tests_stamp: None,
        }
    }

    #[test]
    fn clash_names_the_other_owner() {
        let mut derived = Derived::default();
        derived
            .providers
            .insert("near".into(), vec![decl("ext-near")]);
        let versions = [version("a", "1.0.0", false, "ext-a1")];
        let again = |id: &str| [decl(id)];
        // A built-in's id, an installed (even off) extension's id.
        assert_eq!(
            provider_clash(&derived, &versions, "b", &again("ext-near")).unwrap_err(),
            "pidroid.providers.ext-near: extension near already declares this provider"
        );
        assert_eq!(
            provider_clash(&derived, &versions, "b", &again("ext-a1")).unwrap_err(),
            "pidroid.providers.ext-a1: extension a already declares this provider"
        );
        // Another version of the same extension, and a free id, are fine.
        provider_clash(&derived, &versions, "a", &again("ext-a1")).unwrap();
        provider_clash(&derived, &versions, "b", &again("ext-b")).unwrap();
    }

    #[test]
    fn builtins_first_then_active_else_latest() {
        let mut derived = Derived::default();
        derived
            .providers
            .insert("near".into(), vec![decl("ext-near")]);
        let versions = [
            version("a", "1.0.0", false, "ext-a1"),
            version("a", "2.0.0", true, "ext-a2"),
            version("a", "3.0.0", false, "ext-a3"),
            version("b", "1.0.0", false, "ext-b1"),
            version("b", "2.0.0", false, "ext-b2"),
        ];
        let got: Vec<_> = ext_providers(&derived, &versions)
            .into_iter()
            .map(|p| (p.decl.id, p.ext, p.enabled))
            .collect();
        assert_eq!(
            got,
            [
                ("ext-near".into(), "near".into(), true),
                ("ext-a2".into(), "a".into(), true),
                ("ext-b2".into(), "b".into(), false),
            ]
        );
    }
}
