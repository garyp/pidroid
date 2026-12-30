//! What the review card says about a lock: what it asks for, what that brings, what has still to be
//! downloaded, and where a shared package PiDroid has is not the one asked for. Every name and range
//! here is untrusted text; whoever shows it cleans it.

use std::collections::{BTreeMap, BTreeSet};

use deno_semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};

use super::{package_of, Declared, Lock, PackageStore};

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug, Default)]
pub struct PackagesSummary {
    /// The asked-for packages, `name version`, with `+`, `−` or `old → new` against the previous version.
    pub asked: Vec<String>,
    /// The other packages of the lock, the same form.
    pub others: Vec<String>,
    /// Bytes of stored packages' compressed files.
    pub stored_bytes: u64,
    /// How many packages are not stored.
    pub to_download: usize,
    /// Lines the user must see: shared version mismatches.
    pub warnings: Vec<String>,
}

/// Versions by package name.
type Versions = BTreeMap<String, BTreeSet<String>>;

/// The lock's packages as (asked for, the others).
fn split(declared: &Declared, lock: &Lock) -> (Versions, Versions) {
    let asked_places: BTreeSet<String> = declared
        .dependencies
        .keys()
        .chain(declared.peer_dependencies.keys())
        .chain(declared.optional_dependencies.keys())
        .map(|name| format!("node_modules/{name}"))
        .collect();
    let (mut asked, mut others) = (Versions::new(), Versions::new());
    for package in &lock.packages {
        let into = match asked_places.contains(&package.place) {
            true => &mut asked,
            false => &mut others,
        };
        into.entry(package.entry.name.clone())
            .or_default()
            .insert(package.entry.version.clone());
    }
    // A second copy of an asked-for version is not one more package.
    for (name, versions) in &asked {
        if let Some(rest) = others.get_mut(name) {
            rest.retain(|v| !versions.contains(v));
        }
    }
    others.retain(|_, versions| !versions.is_empty());
    (asked, others)
}

fn joined(versions: &BTreeSet<String>) -> String {
    versions.iter().cloned().collect::<Vec<_>>().join(", ")
}

/// One line for each name of `now` or `before`, marked with how it differs.
fn lines(now: &Versions, before: Option<&Versions>) -> Vec<String> {
    let names: BTreeSet<&String> = now
        .keys()
        .chain(before.into_iter().flat_map(|b| b.keys()))
        .collect();
    names
        .into_iter()
        .map(|name| {
            let new = now.get(name);
            let Some(before) = before else {
                return format!("{name} {}", joined(&now[name]));
            };
            match (before.get(name), new) {
                (None, Some(new)) => format!("+ {name} {}", joined(new)),
                (Some(old), None) => format!("− {name} {}", joined(old)),
                (Some(old), Some(new)) if old != new => {
                    format!("{name} {} → {}", joined(old), joined(new))
                }
                (_, new) => format!("{name} {}", new.map(joined).unwrap_or_default()),
            }
        })
        .collect()
}

/// Whether `version` is in npm's `range`. A range that cannot be read, or names a tag, is not met.
fn met(range: &str, version: &str) -> bool {
    let (Ok(range), Ok(version)) = (
        VersionReq::parse_from_npm(range),
        Version::parse_from_npm(version),
    ) else {
        return false;
    };
    range.range().is_some() && range.matches(&version)
}

pub fn summarize(
    declared: &Declared,
    lock: &Lock,
    previous: Option<(&Declared, &Lock)>,
    store: &PackageStore,
    running: &BTreeMap<String, String>,
) -> PackagesSummary {
    let (asked, others) = split(declared, lock);
    let before = previous.map(|(declared, lock)| split(declared, lock));

    let mut stored_bytes = 0;
    let mut to_download = 0;
    for entry in lock.entries() {
        match store.get(&entry.integrity) {
            Some(found) => {
                // The compressed file is beside the folder of its files.
                let tarball = found.files.with_file_name("pkg.tgz");
                stored_bytes += std::fs::metadata(tarball).map_or(0, |m| m.len());
            }
            None => to_download += 1,
        }
    }

    let own = declared
        .dependencies
        .iter()
        .chain(&declared.peer_dependencies)
        .map(|(name, range)| (None, name, range));
    let theirs = lock.packages.iter().flat_map(|p| {
        p.dependencies
            .iter()
            .chain(&p.peer_dependencies)
            .map(|(name, range)| (Some(p.entry.name.as_str()), name, range))
    });
    let mut warnings = Vec::new();
    for (by, name, range) in own.chain(theirs) {
        let Some(have) = running.get(package_of(name)) else {
            continue;
        };
        if met(range, have) {
            continue;
        }
        let line = match by {
            None => format!("Made for {name} {range}, PiDroid has {have}."),
            Some(by) => format!("{by} needs {name} {range}, PiDroid has {have}."),
        };
        if !warnings.contains(&line) {
            warnings.push(line);
        }
    }

    PackagesSummary {
        asked: lines(&asked, before.as_ref().map(|b| &b.0)),
        others: lines(&others, before.as_ref().map(|b| &b.1)),
        stored_bytes,
        to_download,
        warnings,
    }
}

#[cfg(test)]
mod tests;
