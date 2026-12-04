//! The skills an extension ships (plan 2d Task 7; owner answers 1, 11 and 12): declared the Pi
//! package way and found in the extension's snapshot, never on disk, so the install card, the
//! pin and the loader all see the same skills.
//!
//! Upstream is pi-coding-agent 1.8.0 (`dist/core/package-manager.js`, `dist/core/skills.js`):
//!
//! - **Which directories** (`collectPackageResources`, L2016–2061): when `package.json`'s `pi`
//!   lists any resource (`hasManifestResourceFields`, L490–492; [`Manifest::pi_skills`] is then
//!   `Some`), the skills are exactly what `pi.skills` names (`addManifestEntries`, L2125–2136):
//!   each entry that is not a pattern resolves inside the package (`collectFilesFromManifestEntries`,
//!   L2137–2146: a glob is expanded, L157–164, skipping hidden paths), a directory is scanned and a
//!   `SKILL.md` names its directory (`collectFilesFromPaths`, L2243–2261); then the `!`, `+` and `-`
//!   patterns filter them (`applyPatterns`, L592–633, with `matchesAnyPattern`, L515–537, and
//!   `matchesAnyExactPattern`, L542–561). Otherwise the conventional `skills/` directory is scanned.
//! - **The scan** (`collectSkillEntries`, L222–288): a directory holding a `SKILL.md` file is a
//!   skill and is not searched further; names starting with `.` and `node_modules` are skipped.
//! - **Name clashes** inside one extension (`loadSkills`, `skills.js` L321–358): the first wins
//!   (here, by path) and every later one gets a `collision` diagnostic.
//!
//! Where PiDroid differs (plan 2d "Where PiDroid differs from Pi"):
//!
//! - only `SKILL.md` directories are skills: no root `.md` files (`collectSkillEntries`' `pi`
//!   mode, L262–265), as `discover.ts` does for the user's skills; a `SKILL.md` at the package's
//!   own root is not a skill (its directory would be the extension's code);
//! - no `.gitignore`/`.ignore` files (L227), no symlinks (a snapshot has none);
//! - an entry outside the package, or one that matches no skill, refuses the extension (upstream
//!   skips it silently), so the card never lists less than the author meant;
//! - globs use `globset` with `*` not crossing `/`, as minimatch's does.

use std::collections::{BTreeMap, BTreeSet};

use globset::{GlobBuilder, GlobMatcher};

use super::manifest::Manifest;
use super::snapshot::Snapshot;
use crate::skills::frontmatter;

/// One skill of an extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtSkill {
    /// The skill's directory in the snapshot, `/`-separated (`skills/trip-notes`).
    pub root: String,
    /// The frontmatter `name` (Rust's reader, [`frontmatter`]), else the directory's last
    /// segment, as upstream falls back to the parent directory. Not cleaned.
    pub name: String,
    /// The frontmatter `description`, trimmed. Not cleaned.
    pub description: String,
    /// The digest of the root's files, as [`crate::skills::hash_dir`] gives it for the installed
    /// directory: [`Snapshot::digest`] over the files below `root`, paths relative to it.
    pub hash: [u8; 32],
}

/// What [`extension_skills`] found: the skills, by root path, and the diagnostics (a skill left
/// out for a name clash or a missing description), each `<path>: <message>`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtSkills {
    pub skills: Vec<ExtSkill>,
    pub diagnostics: Vec<String>,
}

impl ExtSkills {
    /// The skill roots.
    pub fn roots(&self) -> Vec<String> {
        self.skills.iter().map(|s| s.root.clone()).collect()
    }
}

/// The skills `snapshot`, whose manifest is `manifest`, ships (module docs). Refused, with the
/// reason for the agent and the card (plan 2d Copy, "Install refusal, skills"), when a
/// `pi.skills` entry is outside the package or matches no skill, or a skill's `SKILL.md` is not
/// UTF-8 (Rust reads its name and description).
pub fn extension_skills(snapshot: &Snapshot, manifest: &Manifest) -> Result<ExtSkills, String> {
    let tree = Tree::new(snapshot);
    let roots: Vec<String> = match &manifest.pi_skills {
        None => tree.scan("skills"),
        Some(entries) => explicit(&tree, entries)?,
    };
    let mut out = ExtSkills::default();
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    for root in roots {
        let prefix = format!("{root}/");
        let files: BTreeMap<String, Vec<u8>> = snapshot
            .files
            .iter()
            .filter_map(|(p, b)| p.strip_prefix(&prefix).map(|r| (r.to_owned(), b.clone())))
            .collect();
        let md = files.get("SKILL.md").expect("a root holds SKILL.md");
        let md = std::str::from_utf8(md).map_err(|_| format!("{root}/SKILL.md: not UTF-8 text"))?;
        let fm = frontmatter(md);
        let last = root.rsplit('/').next().unwrap_or(&root).to_owned();
        let name = fm
            .name
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or(last);
        let description = fm.description.unwrap_or_default().trim().to_owned();
        if description.is_empty() {
            // `loadSkillFromFile` (`skills.js` L236–241): no description, no skill.
            out.diagnostics
                .push(format!("{root}/SKILL.md: description is required"));
            continue;
        }
        if let Some(winner) = names.get(&name) {
            out.diagnostics.push(format!(
                "{root}/SKILL.md: name \"{name}\" collision (kept {winner}/SKILL.md)"
            ));
            continue;
        }
        names.insert(name.clone(), root.clone());
        out.skills.push(ExtSkill {
            hash: Snapshot { files }.digest(),
            root,
            name,
            description,
        });
    }
    Ok(out)
}

/// The snapshot's files and directories, for the scan and the globs.
struct Tree<'a> {
    files: &'a BTreeMap<String, Vec<u8>>,
    dirs: BTreeSet<String>,
}

impl<'a> Tree<'a> {
    fn new(snapshot: &'a Snapshot) -> Self {
        let mut dirs = BTreeSet::new();
        for p in snapshot.files.keys() {
            let mut at = p.as_str();
            while let Some((parent, _)) = at.rsplit_once('/') {
                dirs.insert(parent.to_owned());
                at = parent;
            }
        }
        Self {
            files: &snapshot.files,
            dirs,
        }
    }

    fn is_root(&self, dir: &str) -> bool {
        !dir.is_empty() && self.files.contains_key(&format!("{dir}/SKILL.md"))
    }

    /// `collectSkillEntries` over `dir` (`""` is the package): the skill directories in it, by
    /// path. A directory with `SKILL.md` is one and is not searched further; hidden names and
    /// `node_modules` below `dir` are skipped.
    fn scan(&self, dir: &str) -> Vec<String> {
        if self.is_root(dir) {
            return vec![dir.to_owned()];
        }
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let mut out = Vec::new();
        for d in self.dirs.iter().filter(|d| d.starts_with(&prefix)) {
            let below = &d[prefix.len()..];
            if below
                .split('/')
                .any(|s| s.starts_with('.') || s == "node_modules")
            {
                continue;
            }
            if !self.is_root(d) {
                continue;
            }
            // Not inside another skill: an ancestor below `dir` that is a root hides it.
            let mut at = d.as_str();
            let mut hidden = false;
            while let Some((parent, _)) = at.rsplit_once('/') {
                if parent.len() < dir.len() {
                    break;
                }
                if self.is_root(parent) {
                    hidden = true;
                    break;
                }
                at = parent;
            }
            if !hidden {
                out.push(d.clone());
            }
        }
        out
    }

    /// The skills a resolved path names: a directory is scanned, a `SKILL.md` file names its
    /// directory, anything else names none (`collectFilesFromPaths`).
    fn resolve(&self, path: &str) -> Vec<String> {
        if path.is_empty() || self.dirs.contains(path) {
            return self.scan(path);
        }
        if self.files.contains_key(path) {
            if let Some((dir, "SKILL.md")) = path.rsplit_once('/') {
                if self.is_root(dir) {
                    return vec![dir.to_owned()];
                }
            }
        }
        Vec::new()
    }
}

/// `addManifestEntries`: the skills named by the non-pattern entries, in entry order, then
/// filtered by the `!`, `+` and `-` patterns; returned by path, once each.
fn explicit(tree: &Tree<'_>, entries: &[String]) -> Result<Vec<String>, String> {
    let outside = |e: &str| format!("pi.skills: {e} is outside the package");
    let none = |e: &str| format!("pi.skills: {e} matches no skill");
    let mut all: Vec<String> = Vec::new();
    for e in entries.iter().filter(|e| !is_override(e)) {
        let found = if e.contains(['*', '?']) {
            let pattern = inside(e).ok_or_else(|| outside(e))?;
            let glob = matcher(&pattern).map_err(|_| none(e))?;
            let mut found = Vec::new();
            // Globs see visible paths only (`expandPackageGlob`, L157–164).
            for p in tree.files.keys().chain(tree.dirs.iter()) {
                if glob.is_match(p) && !p.split('/').any(|s| s.starts_with('.')) {
                    found.extend(tree.resolve(p));
                }
            }
            found
        } else {
            tree.resolve(&inside(e).ok_or_else(|| outside(e))?)
        };
        if found.is_empty() {
            return Err(none(e));
        }
        for r in found {
            if !all.contains(&r) {
                all.push(r);
            }
        }
    }
    let patterns: Vec<&str> = entries
        .iter()
        .map(String::as_str)
        .filter(|e| is_override(e))
        .collect();
    let mut kept = apply_patterns(&all, &patterns)?;
    kept.sort();
    kept.dedup();
    Ok(kept)
}

fn is_override(e: &str) -> bool {
    e.starts_with(['!', '+', '-'])
}

/// `entry` as a path inside the package, `./` and `.` dropped and `..` resolved lexically;
/// `None` when it is absolute or climbs out.
fn inside(entry: &str) -> Option<String> {
    if entry.starts_with('/') || entry.starts_with('\\') {
        return None;
    }
    let mut out: Vec<&str> = Vec::new();
    for s in entry.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            s => out.push(s),
        }
    }
    Some(out.join("/"))
}

/// A minimatch-like glob: `*` and `?` never cross `/`.
fn matcher(pattern: &str) -> Result<GlobMatcher, globset::Error> {
    Ok(GlobBuilder::new(pattern)
        .literal_separator(true)
        .build()?
        .compile_matcher())
}

/// `applyPatterns` over the skills `roots` (each the file `<root>/SKILL.md` upstream):
/// excludes (`!`), then force-includes (`+`, exact), then force-excludes (`-`, exact).
fn apply_patterns(roots: &[String], patterns: &[&str]) -> Result<Vec<String>, String> {
    let mut excludes = Vec::new();
    let mut force_in = Vec::new();
    let mut force_out = Vec::new();
    for p in patterns {
        let (kind, rest) = p.split_at(1);
        let normalized = inside(rest).ok_or_else(|| format!("pi.skills: {p} is outside the package"))?;
        match kind {
            "!" => excludes.push(
                matcher(&normalized).map_err(|e| format!("pi.skills: {p}: {e}"))?,
            ),
            "+" => force_in.push(normalized),
            _ => force_out.push(normalized),
        }
    }
    // `matchesAnyPattern`: the file's relative path or name, or its directory's path or name.
    let matches_any = |root: &str| {
        let name = root.rsplit('/').next().unwrap_or(root);
        let file = format!("{root}/SKILL.md");
        excludes.iter().any(|g| {
            g.is_match(&file) || g.is_match("SKILL.md") || g.is_match(root) || g.is_match(name)
        })
    };
    // `matchesAnyExactPattern`: the file's relative path, or its directory's.
    let exact = |root: &str, list: &[String]| {
        let file = format!("{root}/SKILL.md");
        list.iter().any(|p| *p == file || p == root)
    };
    let mut out: Vec<String> = roots.iter().filter(|r| !matches_any(r)).cloned().collect();
    for r in roots {
        if !out.contains(r) && exact(r, &force_in) {
            out.push(r.clone());
        }
    }
    out.retain(|r| !exact(r, &force_out));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inside_resolves_lexically() {
        assert_eq!(inside("./a/b").as_deref(), Some("a/b"));
        assert_eq!(inside("a/../b").as_deref(), Some("b"));
        assert_eq!(inside("./").as_deref(), Some(""));
        assert_eq!(inside("../x"), None);
        assert_eq!(inside("a/../../x"), None);
        assert_eq!(inside("/etc"), None);
    }
}
