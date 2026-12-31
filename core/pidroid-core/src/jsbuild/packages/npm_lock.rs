//! npm's `package-lock.json` (`lockfileVersion` 3), read as a consumer's lock: what a `package.json`
//! asks for, and every package the lock holds for it. Both files are untrusted. Shared packages
//! (those PiDroid itself provides) are never in a [`Lock`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde_json::{Map, Value};

use super::{name_ok, CheckedEntry, LockEntry};

/// The lock's name among a consumer's files.
pub const LOCK_FILE: &str = "package-lock.json";

/// One plain sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NpmLockError(pub String);

impl fmt::Display for NpmLockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NpmLockError {}

fn refused(text: impl Into<String>) -> NpmLockError {
    NpmLockError(text.into())
}

/// Untrusted text in a message: no more of it than a real name needs, without control characters.
fn shown(text: &str) -> String {
    text.chars()
        .take(214)
        .collect::<String>()
        .escape_debug()
        .to_string()
}

/// Whether the lock `lock_json` was made from a `package.json` that asks for `declared`: its own
/// package's entry asks for the same. `false` for a lock that does not read.
pub fn made_from(lock_json: &[u8], declared: &Declared) -> bool {
    let Ok(value) = serde_json::from_slice::<Value>(lock_json) else {
        return false;
    };
    value
        .get("packages")
        .and_then(|packages| packages.get(""))
        .and_then(Value::as_object)
        .is_some_and(|root| {
            Declared::of(root, "`package-lock.json`").is_ok_and(|asked| asked == *declared)
        })
}

/// The package and range `name: range` asks for: the target's of an `npm:` alias.
pub fn target<'a>(name: &'a str, range: &'a str) -> (&'a str, &'a str) {
    let Some(rest) = range.strip_prefix("npm:") else {
        return (name, range);
    };
    match rest.char_indices().skip(1).find(|(_, c)| *c == '@') {
        Some((at, _)) => (&rest[..at], &rest[at + 1..]),
        None => (rest, ""),
    }
}

/// The package a spec belongs to: `@s/n/sub` -> `@s/n`.
pub fn package_of(spec: &str) -> &str {
    let slashes = if spec.starts_with('@') { 2 } else { 1 };
    match spec.match_indices('/').nth(slashes - 1) {
        Some((end, _)) => &spec[..end],
        None => spec,
    }
}

/// What a package.json asks for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Declared {
    pub dependencies: BTreeMap<String, String>,
    pub peer_dependencies: BTreeMap<String, String>,
    pub optional_dependencies: BTreeMap<String, String>,
}

/// The map of names to ranges at `key` of `object`, empty if there is none.
fn ranges(
    object: &Map<String, Value>,
    key: &str,
    owner: &str,
) -> Result<BTreeMap<String, String>, NpmLockError> {
    let bad = || {
        refused(format!(
            "{owner} has a `{key}` that is not a map of versions."
        ))
    };
    let Some(value) = object.get(key) else {
        return Ok(BTreeMap::new());
    };
    value
        .as_object()
        .ok_or_else(bad)?
        .iter()
        .map(|(name, range)| Ok((name.clone(), range.as_str().ok_or_else(bad)?.to_owned())))
        .collect()
}

impl Declared {
    fn of(object: &Map<String, Value>, owner: &str) -> Result<Self, NpmLockError> {
        Ok(Self {
            dependencies: ranges(object, "dependencies", owner)?,
            peer_dependencies: ranges(object, "peerDependencies", owner)?,
            optional_dependencies: ranges(object, "optionalDependencies", owner)?,
        })
    }

    /// What `package_json` asks for; a value that is not a string is an error.
    pub fn parse(package_json: &[u8]) -> Result<Self, NpmLockError> {
        let value: Value = serde_json::from_slice(package_json)
            .map_err(|_| refused("`package.json` is not JSON."))?;
        let object = value
            .as_object()
            .ok_or_else(|| refused("`package.json` is not an object."))?;
        Self::of(object, "`package.json`")
    }

    /// Every name asked for with its range.
    pub fn all(&self) -> impl Iterator<Item = (&String, &String)> {
        self.dependencies
            .iter()
            .chain(&self.peer_dependencies)
            .chain(&self.optional_dependencies)
    }

    /// Some dependency, peer or optional dependency is not a shared package.
    pub fn needs_packages(&self, shared: &BTreeSet<String>) -> bool {
        self.all().any(|(name, _)| !shared.contains(name))
    }

    /// Every name with whether the lock must hold it.
    fn wanted(&self) -> impl Iterator<Item = (&String, bool)> {
        let required = self
            .dependencies
            .keys()
            .filter(|n| !self.optional_dependencies.contains_key(*n))
            .map(|n| (n, true));
        let others = self
            .optional_dependencies
            .keys()
            .chain(self.peer_dependencies.keys())
            .map(|n| (n, false));
        required.chain(others)
    }

    /// Refuses a dependency that names something other than a version in the registry.
    pub fn check_sources(&self) -> Result<(), NpmLockError> {
        const ELSEWHERE: [&str; 6] = ["file:", "link:", "git", "http", "github:", "workspace:"];
        match self
            .all()
            .find(|(_, range)| ELSEWHERE.iter().any(|p| range.starts_with(p)))
        {
            Some((name, _)) => Err(refused(format!(
                "{} does not come from the npm registry.",
                shown(name)
            ))),
            None => Ok(()),
        }
    }
}

/// One package of a [`Lock`].
#[derive(Debug, Clone)]
pub struct LockedPackage {
    /// The lock's key, `node_modules/a/node_modules/b`.
    pub place: String,
    pub entry: CheckedEntry,
    pub dependencies: BTreeMap<String, String>,
    pub peer_dependencies: BTreeMap<String, String>,
    /// It has a script npm would run when installing it, which PiDroid does not.
    pub install_script: bool,
}

/// Every package the consumer needs, by place.
#[derive(Debug, Clone, Default)]
pub struct Lock {
    pub packages: Vec<LockedPackage>,
    /// The names of the native builds for one platform that are not used.
    pub left_out: Vec<String>,
}

/// The place a package at `from` (`""`: the consumer) finds `name` at, as Node looks for it.
fn find<'a>(
    packages: &'a Map<String, Value>,
    from: &str,
    name: &str,
) -> Option<(String, &'a Value)> {
    let mut at = from;
    loop {
        let place = if at.is_empty() {
            format!("node_modules/{name}")
        } else {
            format!("{at}/node_modules/{name}")
        };
        if let Some(entry) = packages.get(&place) {
            return Some((place, entry));
        }
        if at.is_empty() {
            return None;
        }
        at = at.rfind("/node_modules/").map_or("", |end| &at[..end]);
    }
}

fn text(entry: &Map<String, Value>, key: &str) -> String {
    entry
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn set(entry: &Map<String, Value>, key: &str) -> bool {
    entry.get(key).and_then(Value::as_bool) == Some(true)
}

impl Lock {
    /// The lock of a consumer that asks for `declared`: the packages reached from there, never
    /// through a shared package. Entries nothing reaches (development dependencies, what only
    /// shared packages need) are not read.
    pub fn parse(
        lock_json: &[u8],
        declared: &Declared,
        shared: &BTreeSet<String>,
    ) -> Result<Self, NpmLockError> {
        let value: Value = serde_json::from_slice(lock_json)
            .map_err(|_| refused("`package-lock.json` is not JSON."))?;
        if value.get("lockfileVersion").and_then(Value::as_u64) != Some(3) {
            return Err(refused(
                "`package-lock.json` must have `lockfileVersion` 3, as npm 7 and later write it.",
            ));
        }
        let packages = value
            .get("packages")
            .and_then(Value::as_object)
            .ok_or_else(|| refused("`package-lock.json` lists no packages."))?;
        let root = packages
            .get("")
            .and_then(Value::as_object)
            .ok_or_else(|| refused("`package-lock.json` does not describe its own package."))?;
        if Declared::of(root, "`package-lock.json`")? != *declared {
            return Err(refused(
                "`package-lock.json` was not made from this `package.json`: run `npm install` again.",
            ));
        }
        declared.check_sources()?;

        let mut reached: BTreeMap<String, LockedPackage> = BTreeMap::new();
        // Skipped places are remembered too, so a cycle through one ends.
        let mut seen = BTreeSet::new();
        let mut left_out = BTreeSet::new();
        let mut queue: Vec<(String, String, bool)> = declared
            .wanted()
            .map(|(name, required)| (String::new(), name.clone(), required))
            .collect();
        while let Some((from, name, required)) = queue.pop() {
            if shared.contains(&name) {
                continue;
            }
            if !name_ok(&name) {
                return Err(refused(format!("{} is not a package name.", shown(&name))));
            }
            let Some((place, entry)) = find(packages, &from, &name) else {
                if required {
                    return Err(refused(format!(
                        "The lock is incomplete: it has no entry for {}.",
                        shown(&name)
                    )));
                }
                continue;
            };
            if !seen.insert(place.clone()) {
                continue;
            }
            let entry = entry.as_object().ok_or_else(|| {
                refused(format!("The lock's entry for {} is not one.", shown(&name)))
            })?;
            if set(entry, "link") {
                return Err(refused(format!(
                    "{} is a link to a folder, not a package from the npm registry.",
                    shown(&name)
                )));
            }
            if set(entry, "inBundle") {
                return Err(refused(format!(
                    "{} comes inside another package, so it cannot be checked.",
                    shown(&name)
                )));
            }
            // A native build for one platform.
            if set(entry, "optional") && (entry.contains_key("os") || entry.contains_key("cpu")) {
                left_out.insert(name);
                continue;
            }
            let real = match entry.get("name") {
                Some(_) => text(entry, "name"),
                None => name.clone(),
            };
            if shared.contains(&real) {
                return Err(refused(format!(
                    "{} is another name for {}, which PiDroid provides itself.",
                    shown(&name),
                    shown(&real)
                )));
            }
            let entry_ranges = Declared::of(entry, &shown(&name))?;
            entry_ranges.check_sources()?;
            let checked = LockEntry {
                name: real,
                version: text(entry, "version"),
                resolved: text(entry, "resolved"),
                integrity: text(entry, "integrity"),
            }
            .check()
            .map_err(|e| NpmLockError(e.to_string()))?;
            queue.extend(
                entry_ranges
                    .wanted()
                    .map(|(n, required)| (place.clone(), n.clone(), required)),
            );
            reached.insert(
                place.clone(),
                LockedPackage {
                    place,
                    entry: checked,
                    dependencies: entry_ranges.dependencies,
                    peer_dependencies: entry_ranges.peer_dependencies,
                    install_script: set(entry, "hasInstallScript"),
                },
            );
        }
        Ok(Self {
            packages: reached.into_values().collect(),
            left_out: left_out.into_iter().collect(),
        })
    }

    /// The optional dependencies `declared` asks for that the lock holds no package of, and does
    /// not leave out as another system's.
    pub fn absent_optional(&self, declared: &Declared, shared: &BTreeSet<String>) -> Vec<String> {
        declared
            .optional_dependencies
            .keys()
            .filter(|name| !shared.contains(*name) && !self.left_out.contains(name))
            .filter(|name| {
                let place = format!("node_modules/{name}");
                !self.packages.iter().any(|p| p.place == place)
            })
            .cloned()
            .collect()
    }

    /// The entries to store, once per integrity.
    pub fn entries(&self) -> Vec<CheckedEntry> {
        let mut seen = std::collections::HashSet::new();
        self.packages
            .iter()
            .filter(|p| seen.insert(p.entry.integrity))
            .map(|p| p.entry.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests;
