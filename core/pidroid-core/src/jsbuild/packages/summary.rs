//! What the review card says about a lock: what it asks for, what that brings, what has still to be
//! downloaded, and where a shared package PiDroid has is not the one asked for. Every name and range
//! here is untrusted text; whoever shows it cleans it.

use crate::ext::bundle::shared_packages;
use std::collections::{BTreeMap, BTreeSet};

use deno_semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};

use super::{package_of, Declared, Facts, Lock, PackageStore, RECENT_DAYS};

const DAY_MS: u64 = 86_400_000;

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
    /// Lines the user must see: shared version mismatches, what is left out and what has an
    /// install script.
    pub warnings: Vec<String>,
    /// A line for each package to download that was published in the last [`RECENT_DAYS`] days.
    #[serde(default)]
    pub recent: Vec<String>,
    /// A line for each package to download whose publish date the registry did not give.
    #[serde(default)]
    pub undated: Vec<String>,
    /// What the registry said of the packages that were not stored when they were looked up.
    #[serde(default)]
    pub registry: Facts,
    /// The bytes of the compressed files to download, of those the registry sized.
    #[serde(default)]
    pub download_bytes: u64,
    /// How many of the packages to download have no size.
    #[serde(default)]
    pub unsized_count: usize,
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
    facts: &Facts,
    now_ms: u64,
) -> PackagesSummary {
    let (asked, others) = split(declared, lock);
    let before = previous.map(|(declared, lock)| split(declared, lock));

    let mut stored_bytes = 0;
    let mut to_download = 0;
    let (mut download_bytes, mut unsized_count) = (0u64, 0);
    let mut registry = Facts::new();
    let (mut recent, mut undated) = (Vec::new(), Vec::new());
    for entry in lock.entries() {
        let package = format!("{}@{}", entry.name, entry.version);
        let fact = facts.get(&package);
        if let Some(fact) = fact {
            registry.insert(package, fact.clone());
        }
        match store.get(&entry.integrity) {
            Some(found) => {
                // The compressed file is beside the folder of its files.
                let tarball = found.files.with_file_name("pkg.tgz");
                stored_bytes += std::fs::metadata(tarball).map_or(0, |m| m.len());
            }
            None => {
                to_download += 1;
                let Some(fact) = fact else {
                    unsized_count += 1;
                    continue;
                };
                download_bytes = download_bytes.saturating_add(fact.bytes);
                let Some(at) = fact.modified_ms else {
                    undated.push(format!(
                        "The publish date of {} {} is unknown.",
                        entry.name, entry.version
                    ));
                    continue;
                };
                let days = now_ms.saturating_sub(at) / DAY_MS;
                if days <= RECENT_DAYS {
                    let when = match days {
                        0 => "today".to_string(),
                        1 => "about 1 day ago".to_string(),
                        n => format!("about {n} days ago"),
                    };
                    recent.push(format!(
                        "{} {} was published {when}.",
                        entry.name, entry.version
                    ));
                }
            }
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

    recent.sort();
    undated.sort();
    warnings.extend(
        lock.left_out
            .iter()
            .map(|name| format!("Left out: {name}, a native build for another system.")),
    );
    warnings.extend(
        lock.absent_optional(declared, &shared_packages())
            .iter()
            .map(|name| format!("Left out: {name}, an optional package PiDroid could not get.")),
    );
    let scripted: BTreeSet<&str> = lock
        .packages
        .iter()
        .filter(|p| p.install_script)
        .map(|p| p.entry.name.as_str())
        .collect();
    warnings.extend(scripted.into_iter().map(|name| {
        format!("{name} has an install script. PiDroid does not run install scripts.")
    }));

    PackagesSummary {
        asked: lines(&asked, before.as_ref().map(|b| &b.0)),
        others: lines(&others, before.as_ref().map(|b| &b.1)),
        stored_bytes,
        to_download,
        warnings,
        recent,
        undated,
        registry,
        download_bytes,
        unsized_count,
    }
}

#[cfg(test)]
mod tests;
