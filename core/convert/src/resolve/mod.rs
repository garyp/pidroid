//! `Op::Resolve`: an npm lock for a `package.json`, made by `deno_npm` from the documents and
//! stored packages the core gives, or the names it still needs a document of. Everything read here
//! but the record framing is another's.

mod lock;
mod registry;

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::sync::Arc;

use deno_npm::registry::{NpmPackageInfo, NpmRegistryPackageInfoLoadError};
use deno_npm::resolution::{
    AddPkgReqsOptions, NpmOverrides, NpmPackageVersionResolutionError, NpmResolutionError,
    NpmResolutionSnapshot, NpmVersionResolver, ValidSerializedNpmResolutionSnapshot,
};
use deno_semver::package::{PackageName, PackageNv, PackageReq};
use deno_semver::VersionReq;
use pidroid_convert_wire::{
    encode_resolved, read_resolve_record, ResolveRecord, Resolved, RESOLVE_MAX_OUTPUT,
};
use serde_json::{Map, Value};

use self::registry::Registry;

/// The most characters of another's text in a message.
const SHOWN: usize = 500;

/// `text`, short enough and safe enough to say.
fn shown(text: &str) -> String {
    let mut out: String = text
        .chars()
        .take(SHOWN)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if text.chars().nth(SHOWN).is_some() {
        out.push('…');
    }
    out
}

/// Reads records up to [`ResolveRecord::End`] and writes the answer. A document is parsed as it
/// arrives and its bytes dropped.
pub fn resolve(mut input: impl Read, out: &mut impl Write) -> io::Result<()> {
    let mut registry = Registry::default();
    let mut root = None;
    let mut previous = None;
    let mut shared = BTreeMap::new();
    let mut unreadable = None;
    loop {
        match read_resolve_record(&mut input)? {
            ResolveRecord::Root(body) => root = Some(body),
            ResolveRecord::Shared { name, version } => {
                shared.insert(name, version);
            }
            ResolveRecord::Previous(body) => previous = Some(body),
            ResolveRecord::Document { name, body } => {
                if let Err(why) = registry.document(&name, &body) {
                    unreadable = Some(why);
                }
            }
            ResolveRecord::NotFound { name } => registry.not_found(name),
            ResolveRecord::Stored {
                name,
                version,
                integrity,
                package_json,
            } => registry.stored(&name, &version, &integrity, &package_json),
            ResolveRecord::Held { integrity } => registry.held(integrity),
            ResolveRecord::End => break,
        }
    }
    let answer = match unreadable {
        Some(why) => Err(why),
        None => answer(root.as_deref(), previous.as_deref(), &shared, registry),
    };
    let mut bytes = encode_resolved(&answer.unwrap_or_else(Resolved::Refused));
    if bytes.len() > RESOLVE_MAX_OUTPUT {
        bytes = encode_resolved(&Resolved::Refused(
            "The list of these packages is too large.".into(),
        ));
    }
    out.write_all(&bytes)?;
    out.flush()
}

/// What one root dependency asks for.
struct Wanted {
    /// What the consumer calls it.
    alias: String,
    req: PackageReq,
    optional: bool,
}

/// The name and range `alias: spec` names.
fn split<'a>(alias: &'a str, spec: &'a str) -> (&'a str, &'a str) {
    match spec.strip_prefix("npm:") {
        Some(rest) => match rest.char_indices().skip(1).find(|(_, c)| *c == '@') {
            Some((at, _)) => (&rest[..at], &rest[at + 1..]),
            None => (rest, "*"),
        },
        None => (alias, spec),
    }
}

/// The package and range a dependency `alias: spec` asks for.
fn requirement(alias: &str, spec: &str) -> Result<PackageReq, String> {
    let (name, range) = split(alias, spec);
    let version_req = VersionReq::parse_from_npm(range).map_err(|_| {
        format!(
            "{} asks for a version that is not an npm range: {}",
            shown(name),
            shown(range)
        )
    })?;
    Ok(PackageReq {
        name: name.into(),
        version_req,
    })
}

/// The root's dependencies: `dependencies`, then `optionalDependencies` and `peerDependencies`
/// for the names the ones before do not have.
fn wanted(root: &Map<String, Value>) -> Result<Vec<Wanted>, String> {
    let mut out: Vec<Wanted> = Vec::new();
    let mut seen = BTreeSet::new();
    for (field, optional) in [
        ("dependencies", false),
        ("optionalDependencies", true),
        ("peerDependencies", false),
    ] {
        let Some(value) = root.get(field) else {
            continue;
        };
        let map = value
            .as_object()
            .ok_or_else(|| format!("`package.json`'s `{field}` is not an object."))?;
        for (alias, spec) in map {
            let spec = spec.as_str().ok_or_else(|| {
                format!("`package.json`'s `{field}` has a range that is not text.")
            })?;
            if seen.insert(alias.clone()) {
                let optional = optional
                    || root
                        .get("peerDependenciesMeta")
                        .filter(|_| field == "peerDependencies")
                        .and_then(|meta| meta.get(alias)?.get("optional")?.as_bool())
                        == Some(true);
                out.push(Wanted {
                    alias: alias.clone(),
                    req: requirement(alias, spec)?,
                    optional,
                });
            }
        }
    }
    Ok(out)
}

fn overrides(shared: &BTreeMap<String, String>) -> Result<NpmOverrides, String> {
    let pins: Map<String, Value> = shared
        .iter()
        .map(|(name, version)| (name.clone(), Value::String(version.clone())))
        .collect();
    NpmOverrides::from_value(Value::Object(pins), &HashMap::new(), &Default::default())
        .map_err(|e| shown(&e.to_string()))
}

fn answer(
    root: Option<&[u8]>,
    previous: Option<&[u8]>,
    shared: &BTreeMap<String, String>,
    mut registry: Registry,
) -> Result<Resolved, String> {
    let root: Map<String, Value> = root
        .and_then(|bytes| serde_json::from_slice(bytes).ok())
        .ok_or("`package.json` is not a JSON object.")?;
    let wanted = wanted(&root)?;
    let mut shared_reqs = Vec::with_capacity(shared.len());
    for (name, version) in shared {
        registry.shared(name, version)?;
        shared_reqs.push(requirement(name, version)?);
    }
    let start = previous
        .and_then(|lock| lock::start(lock, &wanted, shared, &|name| registry.is_not_found(name)));
    let locked: Vec<&PackageNv> = start
        .iter()
        .flat_map(|start| &start.snapshot.as_serialized().packages)
        .map(|package| &package.id.nv)
        .collect();
    let overrides = Arc::new(overrides(shared)?);
    let mut on_phone = registry.on_phone(&locked);
    registry.judge_with(NpmVersionResolver {
        link_packages: Arc::new(on_phone.clone()),
        overrides: overrides.clone(),
        ..Default::default()
    });
    for version in on_phone.values_mut().flatten() {
        registry.drop_uninstallable(version);
    }
    let version_resolver = NpmVersionResolver {
        // `deno_npm` takes a linked version before any other that satisfies a range.
        link_packages: Arc::new(on_phone),
        overrides,
        ..Default::default()
    };
    // npm leaves out an optional dependency it cannot install.
    let mut reqs: Vec<PackageReq> = wanted
        .iter()
        .filter(|w| !w.optional || registry.installable(&w.req, true))
        .map(|w| w.req.clone())
        .chain(shared_reqs)
        .collect();
    reqs.sort();
    reqs.dedup();
    let resolve = |start: ValidSerializedNpmResolutionSnapshot| {
        futures::executor::block_on(NpmResolutionSnapshot::new(start).add_pkg_reqs(
            &registry,
            AddPkgReqsOptions {
                package_reqs: &reqs,
                version_resolver: &version_resolver,
                should_dedup: true,
            },
            None,
        ))
        .dep_graph_result
    };
    // Resolving from a previous lock reads each of its packages' documents, and stops at the
    // first one that is not there: they are asked for together instead.
    let unlisted: BTreeSet<String> = start
        .iter()
        .flat_map(|start| &start.names)
        .filter(|name| registry.info(name).is_none() && !registry.is_not_found(name))
        .cloned()
        .collect();
    let mut result = None;
    if unlisted.is_empty() {
        // A previous lock naming what is no longer there is as none.
        result = start.and_then(|start| resolve(start.snapshot).ok()).map(Ok);
    }
    let result = match result {
        Some(result) => result,
        None => resolve(Default::default()),
    };
    // A name with no document wins over any error, which it may be the cause of.
    let mut missing = registry.take_missing();
    missing.extend(unlisted);
    if !missing.is_empty() {
        below(&registry, &version_resolver, &reqs, &mut missing);
        return Ok(Resolved::Missing(missing.into_iter().collect()));
    }
    let snapshot = match result {
        Ok(snapshot) => snapshot,
        Err(NpmResolutionError::Registry(NpmRegistryPackageInfoLoadError::PackageNotExists {
            package_name,
        })) => {
            return Ok(Resolved::Unmet {
                why: format!("{} is not on npm.", shown(&package_name)),
                package: package_name,
            })
        }
        Err(NpmResolutionError::Resolution(
            e @ NpmPackageVersionResolutionError::VersionReqNotMatched { .. },
        )) => {
            let why = shown(&e.to_string());
            let NpmPackageVersionResolutionError::VersionReqNotMatched { package_name, .. } = e
            else {
                return Err(why);
            };
            return Ok(Resolved::Unmet {
                package: package_name.to_string(),
                why,
            });
        }
        Err(e) => return Err(shown(&e.to_string())),
    };
    for package in snapshot.all_packages_for_every_system() {
        let nv = &package.id.nv;
        if registry.bundles(&nv.name, &nv.version.to_string()) {
            return Err(format!(
                "{} carries its own copies of other packages, which the card could not show.",
                shown(&nv.name)
            ));
        }
    }
    Ok(Resolved::Lock(lock::write(
        &root, &wanted, shared, &snapshot, &registry,
    )?))
}

/// Adds to `missing` the names with no document that are needed below the documents there are,
/// taking for each range the version a fresh resolution would, so that one round asks for a whole
/// level of the tree.
fn below(
    registry: &Registry,
    version_resolver: &NpmVersionResolver,
    roots: &[PackageReq],
    missing: &mut BTreeSet<String>,
) {
    let mut queue: VecDeque<PackageReq> = roots.iter().cloned().collect();
    let mut seen = BTreeSet::new();
    while let Some(req) = queue.pop_front() {
        let name = req.name.to_string();
        let Some(info) = registry.info(&name) else {
            if !registry.is_not_found(&name) {
                missing.insert(name);
            }
            continue;
        };
        let info: &NpmPackageInfo = &info;
        let resolver = version_resolver.get_for_package(info);
        let Ok(version) =
            resolver.resolve_best_package_version_info(&req.version_req, std::iter::empty())
        else {
            continue;
        };
        if !seen.insert((name, version.version.to_string())) {
            continue;
        }
        let optional_peer = |name: &str| {
            version
                .peer_dependencies_meta
                .iter()
                .any(|(peer, meta)| peer.as_str() == name && meta.optional)
        };
        let peers = version
            .peer_dependencies
            .iter()
            .filter(|(name, _)| !optional_peer(name));
        for (alias, spec) in version
            .dependencies
            .iter()
            .chain(&version.optional_dependencies)
            .chain(peers)
        {
            let pinned = version_resolver
                .overrides
                .get_override_for(&PackageName::from_str(alias), None)
                .is_some();
            // A pinned name is shared: its made-up document has no dependencies.
            if let (false, Ok(next)) = (pinned, requirement(alias, spec)) {
                queue.push_back(next);
            }
        }
    }
}
