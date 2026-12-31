//! The `package-lock.json` of a resolution, with the places `node_modules` puts each package.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use deno_npm::resolution::{
    NpmResolutionSnapshot, SerializedNpmResolutionSnapshot, SerializedNpmResolutionSnapshotPackage,
    ValidSerializedNpmResolutionSnapshot,
};
use deno_npm::NpmPackageId;
use deno_semver::package::PackageNv;
use deno_semver::Version;
use pidroid_convert_wire::RESOLVE_MAX_OUTPUT;
use serde_json::{Map, Value};

use super::registry::Registry;
use super::{shown, Wanted};

/// The dependency maps of a `package.json` that a lock repeats.
const DECLARED: [&str; 3] = ["dependencies", "optionalDependencies", "peerDependencies"];

/// How many times a package may hold itself, at any depth, before the nesting is taken to have no
/// end: versions that need each other in a circle cannot be laid out, since `node_modules` has no
/// links to close it with.
const MAX_HELD_IN_ITSELF: usize = 3;

/// What a resolution starts from: the packages of a previous lock that are reached from the root
/// dependencies asking for what they asked for then.
pub(super) struct Start {
    pub snapshot: ValidSerializedNpmResolutionSnapshot,
    /// The names of those packages: resolving from them reads a document of each.
    pub names: BTreeSet<String>,
}

/// The entry Node takes `alias` from for the entry at `from` (`""`: the root) in a lock's
/// `packages`.
fn found<'a>(
    packages: &'a Map<String, Value>,
    from: &str,
    alias: &str,
) -> Option<(&'a String, &'a Value)> {
    let mut at = from;
    loop {
        let place = match at {
            "" => format!("node_modules/{alias}"),
            at => format!("{at}/node_modules/{alias}"),
        };
        if let Some(found) = packages.get_key_value(&place) {
            return Some(found);
        }
        if at.is_empty() {
            return None;
        }
        at = at.rfind("/node_modules/").map_or("", |end| &at[..end]);
    }
}

/// The package an entry of a lock is, and nothing of its peers.
fn id_of(entry: &Value, alias: &str) -> Option<NpmPackageId> {
    let name = entry.get("name").and_then(Value::as_str).unwrap_or(alias);
    let version = entry.get("version").and_then(Value::as_str)?;
    Some(NpmPackageId {
        nv: PackageNv {
            name: name.into(),
            version: Version::parse_from_npm(version).ok()?,
        },
        peer_dependencies: Default::default(),
    })
}

fn texts(value: Option<&Value>) -> impl Iterator<Item = &str> {
    value
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|map| map.keys().map(String::as_str))
}

/// What `previous`, a lock's text, gives to start from. `None` for one that cannot be read or
/// gives nothing. An optional package `absent` says there is none of is left out.
pub(super) fn start(
    previous: &[u8],
    wanted: &[Wanted],
    shared: &BTreeMap<String, String>,
    absent: &dyn Fn(&str) -> bool,
) -> Option<Start> {
    let lock: Value = serde_json::from_slice(previous).ok()?;
    let packages = lock.get("packages")?.as_object()?;
    let asked = super::wanted(packages.get("")?.as_object()?).ok()?;

    let package = |id: NpmPackageId| SerializedNpmResolutionSnapshotPackage {
        id,
        system: Default::default(),
        dist: None,
        dependencies: Default::default(),
        optional_dependencies: Default::default(),
        optional_peer_dependencies: Default::default(),
        extra: None,
        is_deprecated: false,
        has_bin: false,
        has_scripts: false,
    };
    let mut seeded: HashMap<NpmPackageId, SerializedNpmResolutionSnapshotPackage> = HashMap::new();
    let mut shared_ids = HashMap::new();
    for (name, version) in shared {
        let id = id_of(&serde_json::json!({"version": version}), name)?;
        seeded.insert(id.clone(), package(id.clone()));
        shared_ids.insert(name.as_str(), id);
    }

    let mut root_packages = HashMap::new();
    let mut names = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut queue = Vec::new();
    for want in wanted {
        let same = asked
            .iter()
            .any(|old| old.alias == want.alias && old.req == want.req);
        if !same {
            continue;
        }
        if let Some(id) = shared_ids.get(want.req.name.as_str()) {
            root_packages.insert(want.req.clone(), id.clone());
        } else if want.optional && absent(&want.req.name) {
            continue;
        } else if let Some((place, entry)) = found(packages, "", &want.alias) {
            root_packages.insert(want.req.clone(), id_of(entry, &want.alias)?);
            queue.push((place, entry, want.alias.clone()));
        }
    }
    while let Some((place, entry, alias)) = queue.pop() {
        if !seen.insert(place.as_str()) {
            continue;
        }
        let id = id_of(entry, &alias)?;
        names.insert(id.nv.name.to_string());
        let mut new = package(id.clone());
        let list = |field: &str| -> Option<Vec<_>> {
            match entry.get(field) {
                Some(value) => serde_json::from_value(value.clone()).ok(),
                None => Some(Vec::new()),
            }
        };
        new.system.os = list("os")?;
        new.system.cpu = list("cpu")?;
        new.optional_dependencies = texts(entry.get("optionalDependencies"))
            .map(Into::into)
            .collect();
        new.optional_peer_dependencies = entry
            .get("peerDependenciesMeta")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(_, meta)| meta.get("optional") == Some(&Value::Bool(true)))
            .map(|(name, _)| name.as_str().into())
            .collect();
        for needed in DECLARED.iter().flat_map(|field| texts(entry.get(field))) {
            if let Some(id) = shared_ids.get(needed) {
                new.dependencies.insert(needed.into(), id.clone());
            } else if let Some((place, target)) = found(packages, place, needed) {
                let name = target.get("name").and_then(Value::as_str).unwrap_or(needed);
                let optional = texts(entry.get("optionalDependencies")).any(|n| n == needed)
                    || new.optional_peer_dependencies.contains(needed);
                if optional && absent(name) {
                    continue;
                }
                new.dependencies
                    .insert(needed.into(), id_of(target, needed)?);
                queue.push((place, target, needed.to_string()));
            }
        }
        // One package at several places is the one first read.
        seeded.entry(id).or_insert(new);
    }
    if names.is_empty() {
        return None;
    }
    let snapshot = SerializedNpmResolutionSnapshot {
        root_packages,
        packages: seeded.into_values().collect(),
    };
    Some(Start {
        snapshot: snapshot.into_valid().ok()?,
        names,
    })
}

/// `dependencies` in the order they are placed in: each after the siblings it takes as peers, so
/// that their places are known when its own is chosen. A circle of peers is broken at its first
/// name.
fn peers_first<'d>(mut left: Vec<(&'d str, &'d NpmPackageId)>) -> Vec<(&'d str, &'d NpmPackageId)> {
    left.sort_by(|a, b| a.0.cmp(b.0));
    let mut ordered = Vec::with_capacity(left.len());
    while !left.is_empty() {
        let names: BTreeSet<&str> = left.iter().map(|(_, id)| id.nv.name.as_str()).collect();
        let next = left
            .iter()
            .position(|(_, id)| {
                !id.peer_dependencies
                    .iter()
                    .any(|peer| names.contains(peer.nv.name.as_str()))
            })
            .unwrap_or(0);
        ordered.push(left.remove(next));
    }
    ordered
}

struct Placed<'a> {
    package: &'a SerializedNpmResolutionSnapshotPackage,
    /// The place that holds this one in its `node_modules`, `None` at the top.
    within: Option<String>,
    /// The places its dependencies come from, and whether each may be left out.
    needs: Vec<(String, bool)>,
}

/// The places of the tree, filled breadth first from the root's dependencies, each as high as
/// `node_modules` can hold it.
struct Layout<'a> {
    packages: HashMap<&'a NpmPackageId, &'a SerializedNpmResolutionSnapshotPackage>,
    shared: &'a BTreeMap<String, String>,
    /// The root's optional dependencies that were left out: another version at the top of
    /// `node_modules` would be taken for them.
    left_out: BTreeSet<&'a str>,
    places: BTreeMap<String, Placed<'a>>,
    queue: VecDeque<String>,
    /// The bytes of every place's path: what the lock is at least as large as.
    bytes: usize,
}

impl<'a> Layout<'a> {
    /// The place Node takes `alias` from for the package at `from` (`None`: the root).
    fn find(&self, from: Option<&str>, alias: &str) -> Option<String> {
        let mut at = from;
        loop {
            let place = match at {
                Some(at) => format!("{at}/node_modules/{alias}"),
                None => format!("node_modules/{alias}"),
            };
            if self.places.contains_key(&place) {
                return Some(place);
            }
            at = self.places.get(at?)?.within.as_deref();
        }
    }

    /// The copies of `id`'s peers that `from` sees, by name.
    fn peers_seen<'i>(&self, from: Option<&str>, id: &'i NpmPackageId) -> Vec<(&'i str, String)> {
        id.peer_dependencies
            .iter()
            .filter_map(|peer| {
                let name = peer.nv.name.as_str();
                let copy = self.find(from, name)?;
                (self.places[&copy].package.id.nv == peer.nv).then_some((name, copy))
            })
            .collect()
    }

    /// Whether each of `copies` is what Node takes its name for at `at`.
    fn sees(&self, at: Option<&str>, copies: &[(&str, String)]) -> bool {
        copies
            .iter()
            .all(|(name, copy)| self.find(at, name).as_ref() == Some(copy))
    }

    /// The highest place that can hold `id` for the dependent at `from` so that each of its
    /// peers resolves from it to the copy `from` sees: `None` for the top of `node_modules`.
    fn holder(&self, from: Option<&str>, id: &NpmPackageId) -> Option<String> {
        let copies = self.peers_seen(from, id);
        let mut holders = vec![from];
        while let Some(at) = holders.last().copied().flatten() {
            holders.push(self.places.get(at).and_then(|p| p.within.as_deref()));
        }
        // From the top down; the dependent's own sees what it sees.
        holders
            .into_iter()
            .rev()
            .find(|at| self.sees(*at, &copies))
            .flatten()
            .map(str::to_owned)
    }

    /// The place `from`'s dependency `alias` of `id` comes from, putting the package there when
    /// Node would find none or another. `None` for a shared package, which has no place.
    fn place(
        &mut self,
        from: Option<&str>,
        alias: &str,
        id: &NpmPackageId,
    ) -> Result<Option<String>, String> {
        if self.shared.contains_key(id.nv.name.as_str()) {
            return Ok(None);
        }
        let package = *self
            .packages
            .get(id)
            .ok_or_else(|| format!("{} is not in the resolution.", shown(&id.nv.name)))?;
        let (within, place) = match self.find(from, alias) {
            // The one there serves if it sees the peers the dependent does. The dependent's own
            // place, and the root's, has no other to give.
            Some(found)
                if self.places[&found].package.id == *id
                    && from.is_none_or(|from| {
                        found == format!("{from}/node_modules/{alias}")
                            || self.sees(Some(&found), &self.peers_seen(Some(from), id))
                    }) =>
            {
                return Ok(Some(found))
            }
            // Another is in the way: this one goes beside the dependent's own.
            Some(_) => match from {
                Some(from) => (
                    Some(from.to_string()),
                    format!("{from}/node_modules/{alias}"),
                ),
                None => return Err(format!("{} is asked for twice.", shown(alias))),
            },
            None => {
                let mut within = self.holder(from, id);
                if within.is_none() && self.left_out.contains(alias) {
                    within = from.map(str::to_owned);
                }
                let place = match &within {
                    Some(at) => format!("{at}/node_modules/{alias}"),
                    None => format!("node_modules/{alias}"),
                };
                (within, place)
            }
        };
        let mut held = 0;
        let mut at = within.as_deref();
        while let Some(outer) = at.and_then(|at| self.places.get(at)) {
            held += usize::from(outer.package.id == *id);
            at = outer.within.as_deref();
        }
        if held >= MAX_HELD_IN_ITSELF {
            return Err(format!(
                "{} and packages it needs depend on each other in versions that cannot be laid out.",
                shown(&id.nv.name)
            ));
        }
        self.bytes += place.len();
        if self.bytes > RESOLVE_MAX_OUTPUT {
            return Err("The list of these packages is too large.".into());
        }
        self.places.insert(
            place.clone(),
            Placed {
                package,
                within,
                needs: Vec::new(),
            },
        );
        self.queue.push_back(place.clone());
        Ok(Some(place))
    }

    /// Places what every placed package needs, until nothing is left.
    fn fill(&mut self) -> Result<(), String> {
        while let Some(from) = self.queue.pop_front() {
            let package = self.places[&from].package;
            let dependencies = peers_first(
                package
                    .dependencies
                    .iter()
                    .map(|(alias, id)| (alias.as_str(), id))
                    .collect(),
            );
            let mut needs = Vec::with_capacity(dependencies.len());
            for (alias, id) in dependencies {
                let optional = package.optional_dependencies.iter().any(|a| *a == *alias);
                if let Some(place) = self.place(Some(&from), alias, id)? {
                    needs.push((place, optional));
                }
            }
            if let Some(placed) = self.places.get_mut(&from) {
                placed.needs = needs;
            }
        }
        Ok(())
    }
}

/// `value` with the keys of every object in order.
fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let map: BTreeMap<String, Value> = map.into_iter().collect();
            Value::Object(map.into_iter().map(|(k, v)| (k, sorted(v))).collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

/// The entry of the package at `place`, with what the registry said of its version.
fn entry(place: &str, placed: &Placed, optional: bool, registry: &Registry) -> Value {
    let nv = &placed.package.id.nv;
    let mut entry = Map::new();
    let alias = place
        .rsplit_once("node_modules/")
        .map_or(place, |(_, alias)| alias);
    if alias != nv.name.as_str() {
        entry.insert("name".into(), nv.name.to_string().into());
    }
    entry.insert("version".into(), nv.version.to_string().into());
    if let Some(dist) = &placed.package.dist {
        entry.insert("resolved".into(), dist.tarball.clone().into());
        // The field itself, as the registry wrote it, is only reachable serialized.
        if let Some(integrity) = serde_json::to_value(dist)
            .ok()
            .and_then(|d| d.get("integrity").cloned())
        {
            entry.insert("integrity".into(), integrity);
        }
    }
    if optional {
        entry.insert("optional".into(), true.into());
    }
    let info = registry.info(&nv.name);
    let link_packages = Default::default();
    let Some(version) = info
        .as_ref()
        .and_then(|info| info.version_info(nv, &link_packages).ok())
    else {
        return Value::Object(entry);
    };
    let mut put = |field: &str, value: serde_json::Result<Value>| {
        let empty = |v: &Value| {
            v.as_object().is_some_and(Map::is_empty) || v.as_array().is_some_and(Vec::is_empty)
        };
        if let Ok(value) = value {
            if !empty(&value) {
                entry.insert(field.into(), value);
            }
        }
    };
    put("dependencies", serde_json::to_value(&version.dependencies));
    put(
        "optionalDependencies",
        serde_json::to_value(&version.optional_dependencies),
    );
    put(
        "peerDependencies",
        serde_json::to_value(&version.peer_dependencies),
    );
    put(
        "peerDependenciesMeta",
        serde_json::to_value(&version.peer_dependencies_meta),
    );
    put("os", serde_json::to_value(&version.os));
    put("cpu", serde_json::to_value(&version.cpu));
    let scripts = ["preinstall", "install", "postinstall"]
        .iter()
        .any(|s| version.scripts.keys().any(|name| name.as_str() == *s));
    if version.has_install_script == Some(true) || scripts {
        entry.insert("hasInstallScript".into(), true.into());
    }
    Value::Object(entry)
}

/// The lock's text.
pub(super) fn write(
    root: &Map<String, Value>,
    wanted: &[Wanted],
    shared: &BTreeMap<String, String>,
    snapshot: &NpmResolutionSnapshot,
    registry: &Registry,
) -> Result<String, String> {
    let serialized = snapshot.as_valid_serialized();
    let serialized = serialized.as_serialized();
    let mut layout = Layout {
        packages: serialized.packages.iter().map(|p| (&p.id, p)).collect(),
        shared,
        left_out: wanted
            .iter()
            .filter(|w| w.optional && !serialized.root_packages.contains_key(&w.req))
            .map(|w| w.alias.as_str())
            .collect(),
        places: BTreeMap::new(),
        queue: VecDeque::new(),
        bytes: 0,
    };
    let mut required = Vec::new();
    for want in wanted {
        if let Some(id) = serialized.root_packages.get(&want.req) {
            if let Some(place) = layout.place(None, &want.alias, id)? {
                if !want.optional {
                    required.push(place);
                }
            }
        }
    }
    layout.fill()?;

    // What a chain of required dependencies from a required root reaches.
    let mut reached: BTreeSet<&str> = required.iter().map(String::as_str).collect();
    let mut queue: Vec<&str> = reached.iter().copied().collect();
    while let Some(place) = queue.pop() {
        for (need, optional) in &layout.places[place].needs {
            if !optional && reached.insert(need) {
                queue.push(need);
            }
        }
    }

    let mut own = Map::new();
    let mut lock = Map::new();
    for field in ["name", "version"].into_iter().chain(DECLARED) {
        if let Some(value) = root.get(field) {
            own.insert(field.into(), value.clone());
        }
    }
    for field in ["name", "version"] {
        if let Some(value) = root.get(field) {
            lock.insert(field.into(), value.clone());
        }
    }
    let mut packages = Map::new();
    packages.insert(String::new(), Value::Object(own));
    let mut size = 0;
    for (place, placed) in &layout.places {
        let optional = !reached.contains(place.as_str());
        let entry = entry(place, placed, optional, registry);
        size += entry.to_string().len();
        if size > RESOLVE_MAX_OUTPUT {
            return Err("The list of these packages is too large.".into());
        }
        packages.insert(place.clone(), entry);
    }
    lock.insert("lockfileVersion".into(), 3.into());
    lock.insert("requires".into(), true.into());
    lock.insert("packages".into(), Value::Object(packages));
    serde_json::to_string_pretty(&sorted(Value::Object(lock))).map_err(|e| e.to_string())
}
