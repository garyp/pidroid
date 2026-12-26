//! Extension providers: the model providers extensions declare in `pidroid.providers`
//! ([`crate::ext::providers`]), as [`super::registry::Registry`] sees them. The declarations come
//! from the built-ins ([`crate::jsbuild::derived::Derived::providers`]) and from the installed
//! extensions' versions ([`crate::ext::ExtensionStore::versions`]).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::OnceLock;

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
    ext_providers_of(&derived.providers, versions)
}

/// [`ext_providers`] over the built-ins' declarations `builtin`, by built-in name.
fn ext_providers_of(
    builtin: &BTreeMap<String, Vec<ExtProviderDecl>>,
    versions: &[ExtensionVersion],
) -> Vec<ExtProvider> {
    let builtins = builtin.iter().flat_map(|(name, decls)| {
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
    let taken = ext_providers_of(&builtin_providers(derived), versions);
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

/// The refusal for `decls` when one of their origins is a saved MCP server's (`mcp`: the
/// `(origin, owner label)` of the servers): a model provider and an MCP server never share an
/// origin.
pub fn mcp_origin_clash(decls: &[ExtProviderDecl], mcp: &[(String, String)]) -> Result<(), String> {
    for d in decls {
        for o in &d.origins {
            if let Some((_, owner)) = mcp.iter().find(|(m, _)| *m == o.origin) {
                return Err(format!(
                    "pidroid.providers.{}: {}",
                    d.id,
                    super::custom::taken_text(owner)
                ));
            }
        }
    }
    Ok(())
}

/// [`provider_clash`] against the current build's built-ins and `store`'s versions, then
/// [`mcp_origin_clash`] against the MCP servers saved in the data directory.
pub fn check_provider_clash(
    store: &ExtensionStore,
    name: &str,
    decls: &[ExtProviderDecl],
) -> Result<(), String> {
    let mut versions = store.versions().map_err(|e| e.to_string())?;
    // A version left off because a built-in has its name can never be turned on, so what it
    // declares is free for the extension installed in its place.
    versions.retain(|v| !crate::ext::is_reserved_name(&v.name));
    provider_clash(&crate::jsbuild::derived::current(), &versions, name, decls)?;
    let mcp = crate::mcp::McpStore::open(&store.config_dir())
        .map_err(|e| e.to_string())?
        .origins();
    mcp_origin_clash(decls, &mcp)
}

/// [`ext_providers`] of the current build's built-ins and `store`'s versions. A store that
/// cannot be read yields the built-ins' alone, so no installed provider is routed on a guess.
///
/// Before the process's first boot the build's derived facts are not set. The built-ins' declarations
/// then come from the APK's own base ([`embedded_builtin_providers`]), so a built-in provider's key
/// can be set, and its row shown, before the agent has ever started.
pub fn current_ext_providers(store: &ExtensionStore) -> Vec<ExtProvider> {
    let versions = store.versions().unwrap_or_else(|e| {
        log::error!(target: "pidroid::providers", "reading the installed extensions: {e}");
        Vec::new()
    });
    ext_providers_of(
        &builtin_providers(&crate::jsbuild::derived::current()),
        &versions,
    )
}

/// The built-ins' provider declarations of `derived`, or, while it is the empty pre-boot value (a
/// booted build always lists its built-ins; one with neither built-ins nor providers is not booted),
/// those of the embedded base.
fn builtin_providers(derived: &Derived) -> Cow<'_, BTreeMap<String, Vec<ExtProviderDecl>>> {
    if derived.builtins.is_empty() && derived.providers.is_empty() {
        Cow::Borrowed(embedded_builtin_providers())
    } else {
        Cow::Borrowed(&derived.providers)
    }
}

/// The built-ins' `pidroid.providers`, by built-in name, as the embedded base
/// ([`crate::jsbuild::BASE_TGZ`]) declares them: `parse_providers` over
/// `pidroid_bundle::derive_static(tree).providers`, the same facts a boot derives. Read once.
/// A base that cannot be read yields none (logged): the first boot sets the real ones.
pub(crate) fn embedded_builtin_providers() -> &'static BTreeMap<String, Vec<ExtProviderDecl>> {
    static PROVIDERS: OnceLock<BTreeMap<String, Vec<ExtProviderDecl>>> = OnceLock::new();
    PROVIDERS.get_or_init(|| {
        providers_of_archive(crate::jsbuild::BASE_TGZ).unwrap_or_else(|e| {
            log::error!(target: "pidroid::providers", "reading the built-in providers from the base: {e}");
            BTreeMap::new()
        })
    })
}

/// The built-in providers of the base archive `tgz` (a gzip tar of the build's tree): only the
/// files `derive_static` reads (`build-config.json` and the `package.json` files) are loaded.
fn providers_of_archive(tgz: &[u8]) -> Result<BTreeMap<String, Vec<ExtProviderDecl>>, String> {
    let mut files = BTreeMap::new();
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(tgz));
    for entry in archive.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry
            .path()
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .into_owned();
        if path == "build-config.json" || path.ends_with("/package.json") {
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            files.insert(path, bytes);
        }
    }
    let stat = pidroid_bundle::derive_static(&pidroid_bundle::Tree { files })
        .map_err(|e| e.to_string())?;
    let serde_json::Value::Object(by_ext) = &stat.providers else {
        return Err("the built-in providers are not an object".into());
    };
    let mut providers = BTreeMap::new();
    for (key, decls) in by_ext {
        let decls =
            crate::ext::parse_providers(decls).map_err(|e| format!("built-in {key}: {e}"))?;
        let name = key.rsplit_once('@').map_or(key.as_str(), |(n, _)| n);
        providers.insert(name.to_owned(), decls);
    }
    Ok(providers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ext::{ExtKey, ExtOrigin, Manifest};

    fn decl(id: &str) -> ExtProviderDecl {
        ExtProviderDecl {
            tool_origins: vec![],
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
    fn embedded_base_declares_tinfoil() {
        let embedded = embedded_builtin_providers();
        let tinfoil = &embedded["tinfoil"];
        assert_eq!(tinfoil.len(), 1);
        assert_eq!(tinfoil[0].id, "ext-tinfoil");
        assert_eq!(tinfoil[0].name, "Tinfoil");
        let key = tinfoil[0].key.as_ref().unwrap();
        assert_eq!(
            key.origins,
            [
                "https://inference.tinfoil.sh",
                "https://websearch.tinfoil.sh"
            ]
        );
        assert_eq!(
            (key.header.as_str(), key.prefix.as_str()),
            ("authorization", "Bearer ")
        );
        // The web-search enclave holds the key but is not a model route.
        assert_eq!(tinfoil[0].tool_origins, ["https://websearch.tinfoil.sh"]);
        assert_eq!(tinfoil[0].origins.len(), 1);
        assert_eq!(tinfoil[0].origins[0].origin, "https://inference.tinfoil.sh");
    }

    #[test]
    fn empty_derived_falls_back_to_the_embedded_base() {
        // Before the first boot: nothing derived, so the embedded base's providers stand in.
        let none = Derived::default();
        let pre = builtin_providers(&none);
        assert_eq!(*pre, *embedded_builtin_providers());
        assert!(pre.contains_key("tinfoil"));
        // A booted build (it lists its built-ins) is authoritative, even with no providers.
        let booted = Derived {
            builtins: [("alpha".to_owned(), vec![])].into(),
            ..Derived::default()
        };
        assert!(builtin_providers(&booted).is_empty());
        // Declarations without built-ins are used as they are.
        let declared = Derived {
            providers: [("example".to_owned(), vec![decl("ext-a")])].into(),
            ..Derived::default()
        };
        assert_eq!(
            builtin_providers(&declared).keys().collect::<Vec<_>>(),
            ["example"]
        );
    }

    #[test]
    fn origin_shared_with_an_mcp_server_is_refused() {
        let mcp = [("https://a.example".to_owned(), "MCP server docs".to_owned())];
        assert_eq!(
            mcp_origin_clash(&[decl("ext-a")], &mcp).unwrap_err(),
            "pidroid.providers.ext-a: MCP server docs already uses this server; use it, or change the URL"
        );
        mcp_origin_clash(&[decl("ext-a")], &[]).unwrap();
    }

    #[test]
    fn clash_with_a_builtin_before_the_first_boot() {
        // The derived facts are not set yet: the embedded base's Tinfoil still owns its id.
        let e =
            provider_clash(&Derived::default(), &[], "mine", &[decl("ext-tinfoil")]).unwrap_err();
        assert_eq!(
            e,
            "pidroid.providers.ext-tinfoil: extension tinfoil already declares this provider"
        );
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
