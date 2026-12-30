//! The `package-lock.json` of a resolution, with the places `node_modules` puts each package.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use deno_npm::resolution::{
    NpmResolutionSnapshot, SerializedNpmResolutionSnapshotPackage,
    ValidSerializedNpmResolutionSnapshot,
};
use deno_npm::NpmPackageId;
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

/// What a resolution starts from.
pub(super) fn snapshot(
    _previous: &[u8],
    _wanted: &[Wanted],
) -> Option<ValidSerializedNpmResolutionSnapshot> {
    None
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
            Some(found) if self.places[&found].package.id == *id => return Ok(Some(found)),
            // Another is in the way: this one goes beside the dependent's own.
            Some(_) => match from {
                Some(from) => (
                    Some(from.to_string()),
                    format!("{from}/node_modules/{alias}"),
                ),
                None => return Err(format!("{} is asked for twice.", shown(alias))),
            },
            None => (None, format!("node_modules/{alias}")),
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
            let mut dependencies: Vec<_> = package.dependencies.iter().collect();
            dependencies.sort_by(|a, b| a.0.cmp(b.0));
            let mut needs = Vec::with_capacity(dependencies.len());
            for (alias, id) in dependencies {
                let optional = package.optional_dependencies.contains(alias);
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
