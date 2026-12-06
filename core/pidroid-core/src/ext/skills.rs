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
//!   patterns filter them (`applyPatterns`, L590–633, with `matchesAnyPattern`, L515–537, and
//!   `matchesAnyExactPattern`, L542–561). Otherwise the conventional `skills/` directory is scanned.
//! - **The scan** (`collectSkillEntries`, L222–288): a directory holding a `SKILL.md` file is a
//!   skill and is not searched further; names starting with `.` and `node_modules` are skipped.
//! - **Name clashes** inside one extension (`loadSkills`, `skills.js` L321–358): the first wins
//!   (here, by path) and every later one gets a `collision` diagnostic.
//! - **Prompts** (plan 2f Task 6, [`resolve_prompt_files`]): the same manifest rules with
//!   `pi.prompts`, or the conventional `prompts/` directory, collected by `collectFiles`
//!   (L178–218): `.md` files, recursively, hidden names and `node_modules` skipped.
//!
//! Where PiDroid differs (plan 2d "Where PiDroid differs from Pi"):
//!
//! - only `SKILL.md` directories are skills: no root `.md` files (`collectSkillEntries`' `pi`
//!   mode, L262–265), as `discover.ts` does for the user's skills; a `SKILL.md` at the package's
//!   own root is not a skill (its directory would be the extension's code);
//! - no `.gitignore`/`.ignore` files (L227), no symlinks (a snapshot has none);
//! - an entry outside the package, or one that matches no skill, refuses the extension (upstream
//!   skips it silently), so the card never lists less than the author meant; a Pi package's
//!   import ([`crate::pi_package`], plan 2f Task 6) shows it as a skipped item instead (C2):
//!   the resolvers ([`resolve_skill_roots`], [`resolve_prompt_files`]) return it as a [`Note`]
//!   and each caller decides;
//! - globs use `globset` with `*` not crossing `/`, as minimatch's does.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use globset::{Glob, GlobBuilder, GlobMatcher, GlobSetBuilder};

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
    let paths: BTreeSet<String> = snapshot.files.keys().cloned().collect();
    let resolved = resolve_skill_roots(&paths, manifest.pi_skills.as_deref());
    // An extension is refused on its first note (module docs); a package skips the entry.
    if let Some(note) = resolved.notes.into_iter().next() {
        return Err(note.text);
    }
    let roots = resolved.found;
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

/// What a resolver found: the items by path, once each, and a note per manifest entry that is
/// outside the package or matches nothing (upstream skips those silently; module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resolved {
    pub found: Vec<String>,
    pub notes: Vec<Note>,
}

/// A manifest entry left out, with the text the card or the review screen shows
/// (`pi.skills: <entry> is outside the package`, `… matches no skill`; `pi.prompts: …`,
/// `… matches no prompt`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub entry: String,
    pub text: String,
}

/// The skill roots among `paths` (a package's or snapshot's file paths, `/`-separated,
/// relative to the package): the conventional `skills/` directory when `entries` is `None`,
/// else what the `pi.skills` entries name (module docs). Sorted by path.
pub fn resolve_skill_roots(paths: &BTreeSet<String>, entries: Option<&[String]>) -> Resolved {
    let tree = Tree::from_paths(paths);
    match entries {
        None => Resolved {
            found: tree.scan("skills").into_iter().map(str::to_owned).collect(),
            notes: Vec::new(),
        },
        Some(entries) => explicit(&tree, entries, Kind::Skills),
    }
}

/// The prompt files among `paths`, as upstream collects them (pi-coding-agent 1.8.0
/// `package-manager.js`): with no manifest entries, every `.md` file below the conventional
/// `prompts/` directory, recursively, skipping names that start with `.` and `node_modules`
/// (`collectResourceFiles` L479–487 → `collectFiles` L178–218 with `FILE_PATTERNS.prompts`
/// `/\.md$/`, L87–92); else what the `pi.prompts` entries name (`addManifestEntries`,
/// L2125–2136): a directory is collected the same way, a file counts only when its name ends
/// `.md` (upstream takes any file there, `collectFilesFromPaths` L2243–2261, and the template
/// loader then reads only `.md` ones, `prompt-templates.js` L248), a glob expands over visible
/// paths, then `!`, `+` and `-` filter (`applyPatterns`, L590–633). Sorted by path.
pub fn resolve_prompt_files(paths: &BTreeSet<String>, entries: Option<&[String]>) -> Resolved {
    let tree = Tree::from_paths(paths);
    match entries {
        None => Resolved {
            found: tree.collect_md("prompts").map(str::to_owned).collect(),
            notes: Vec::new(),
        },
        Some(entries) => explicit(&tree, entries, Kind::Prompts),
    }
}

/// Which resource a manifest list names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Skills,
    Prompts,
}

impl Kind {
    fn field(self) -> &'static str {
        match self {
            Self::Skills => "pi.skills",
            Self::Prompts => "pi.prompts",
        }
    }

    fn noun(self) -> &'static str {
        match self {
            Self::Skills => "skill",
            Self::Prompts => "prompt",
        }
    }

    /// The file upstream's patterns see for an item: a skill is its `<root>/SKILL.md`.
    fn file(self, item: &str) -> String {
        match self {
            Self::Skills => format!("{item}/SKILL.md"),
            Self::Prompts => item.to_owned(),
        }
    }
}

/// A package's files and directories, for the scans and the globs. Directories and roots are
/// slices of the file paths, never copies: building the tree allocates no ancestor strings, so
/// its cost is the paths' own length (plan 2f Task 6 fix: [`crate::pi_package`] also bounds
/// the paths it passes).
pub struct Tree<'a> {
    files: BTreeSet<&'a str>,
    dirs: BTreeSet<&'a str>,
    /// The directories holding a `SKILL.md` file.
    roots: BTreeSet<&'a str>,
    /// For each root inside another root: the length of the nearest such ancestor root, so a
    /// scan tells in one lookup whether a root it meets is inside another one.
    inner: HashMap<&'a str, usize>,
}

impl<'a> Tree<'a> {
    /// The tree of `paths` (files, `/`-separated): every proper prefix is a directory.
    pub fn from_paths(paths: &'a BTreeSet<String>) -> Self {
        let mut dirs = BTreeSet::new();
        let mut roots = BTreeSet::new();
        for p in paths {
            if let Some(dir) = p.strip_suffix("/SKILL.md").filter(|d| !d.is_empty()) {
                roots.insert(dir);
            }
            for (i, b) in p.bytes().enumerate() {
                if b == b'/' {
                    dirs.insert(&p[..i]);
                }
            }
        }
        let mut inner = HashMap::new();
        for &r in &roots {
            let mut at = r;
            while let Some((parent, _)) = at.rsplit_once('/') {
                if roots.contains(parent) {
                    inner.insert(r, parent.len());
                    break;
                }
                at = parent;
            }
        }
        Self {
            files: paths.iter().map(String::as_str).collect(),
            dirs,
            roots,
            inner,
        }
    }

    /// The prefix of paths below `dir` (`""` is the package).
    fn below(dir: &str) -> String {
        if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        }
    }

    /// The members of `set` below `dir`, in path order.
    fn under<'s>(
        set: &'s BTreeSet<&'a str>,
        prefix: &'s str,
    ) -> impl Iterator<Item = &'a str> + 's {
        use std::ops::Bound;
        set.range::<str, _>((Bound::Included(prefix), Bound::Unbounded))
            .take_while(move |p| p.starts_with(prefix))
            .copied()
    }

    /// Whether `rel` (a path below a scanned directory) has a segment upstream's walks skip: a
    /// name starting with `.`, or `node_modules`.
    fn skipped(rel: &str) -> bool {
        rel.split('/')
            .any(|s| s.starts_with('.') || s == "node_modules")
    }

    /// `collectSkillEntries` over `dir` (`""` is the package): the skill directories in it, by
    /// path. A directory with `SKILL.md` is one and is not searched further; hidden names and
    /// `node_modules` below `dir` are skipped.
    fn scan(&self, dir: &str) -> Vec<&'a str> {
        if let Some(root) = self.roots.get(dir) {
            return vec![root];
        }
        let prefix = Self::below(dir);
        let mut out = Vec::new();
        for d in Self::under(&self.roots, &prefix) {
            if Self::skipped(&d[prefix.len()..]) {
                continue;
            }
            // Not inside another skill: an ancestor below `dir` that is a root hides it.
            let hidden = self.inner.get(d).is_some_and(|&len| len >= dir.len());
            if !hidden {
                out.push(d);
            }
        }
        out
    }

    /// `collectFiles(dir, /\.md$/)`: the `.md` files below `dir`, recursively, by path, hidden
    /// names and `node_modules` below `dir` skipped.
    fn collect_md<'s>(&'s self, dir: &str) -> impl Iterator<Item = &'a str> + 's {
        let exists = dir.is_empty() || self.dirs.contains(dir);
        let prefix = Self::below(dir);
        let n = prefix.len();
        let files: Vec<&'a str> = if exists {
            Self::under(&self.files, &prefix)
                .filter(|f| !Self::skipped(&f[n..]) && f.ends_with(".md"))
                .collect()
        } else {
            Vec::new()
        };
        files.into_iter()
    }

    /// The items a resolved path names (`collectFilesFromPaths`), added to `out`: a directory
    /// is scanned (skills) or collected (prompts); a skill's `SKILL.md` file names its
    /// directory, a prompt file counts when it ends `.md`; anything else names none. Returns
    /// whether it named any.
    fn resolve(&self, path: &str, kind: Kind, out: &mut BTreeSet<&'a str>) -> bool {
        let mut any = false;
        if path.is_empty() || self.dirs.contains(path) {
            match kind {
                Kind::Skills => {
                    for r in self.scan(path) {
                        any = true;
                        out.insert(r);
                    }
                }
                Kind::Prompts => {
                    for f in self.collect_md(path) {
                        any = true;
                        out.insert(f);
                    }
                }
            }
        } else if let Some(file) = self.files.get(path) {
            match kind {
                Kind::Skills => {
                    if let Some(dir) = file.strip_suffix("/SKILL.md") {
                        if let Some(root) = self.roots.get(dir) {
                            any = true;
                            out.insert(root);
                        }
                    }
                }
                Kind::Prompts => {
                    if file.ends_with(".md") {
                        any = true;
                        out.insert(file);
                    }
                }
            }
        }
        any
    }
}

/// `addManifestEntries`: the items named by the non-pattern entries, then filtered by the `!`,
/// `+` and `-` patterns; returned by path, once each. An entry outside the package or matching
/// nothing gives a note and names nothing.
///
/// Final review Minor 1: hostile entries stay cheap. The globs are matched together, one pass
/// over the paths whatever their number, and each path is resolved (a directory scanned or
/// collected) at most once, its result reused by every entry naming it.
fn explicit(tree: &Tree<'_>, entries: &[String], kind: Kind) -> Resolved {
    let field = kind.field();
    let outside = |e: &str| Note {
        entry: e.to_owned(),
        text: format!("{field}: {e} is outside the package"),
    };
    let none = |e: &str| Note {
        entry: e.to_owned(),
        text: format!("{field}: {e} matches no {}", kind.noun()),
    };
    let listed: Vec<&String> = entries.iter().filter(|e| !is_override(e)).collect();
    let mut all: BTreeSet<&str> = BTreeSet::new();
    // Whether each resolved path named any item.
    let mut resolved: HashMap<String, bool> = HashMap::new();
    let mut resolve = |path: &str, all: &mut BTreeSet<_>| -> bool {
        if let Some(&any) = resolved.get(path) {
            return any;
        }
        let any = tree.resolve(path, kind, all);
        resolved.insert(path.to_owned(), any);
        any
    };
    // Per listed entry: `None` outside the package, else whether it named any item.
    let mut found: Vec<Option<bool>> = vec![Some(false); listed.len()];
    let mut globs: Vec<Glob> = Vec::new();
    // The listed entry each glob is.
    let mut glob_entry: Vec<usize> = Vec::new();
    for (i, e) in listed.iter().enumerate() {
        let Some(path) = inside(e) else {
            found[i] = None;
            continue;
        };
        if e.contains(['*', '?']) {
            if let Ok(glob) = glob(&path) {
                globs.push(glob);
                glob_entry.push(i);
            }
        } else {
            found[i] = Some(resolve(&path, &mut all));
        }
    }
    if !globs.is_empty() {
        let mut set = GlobSetBuilder::new();
        for g in &globs {
            set.add(g.clone());
        }
        // A set too big to compile is matched one glob at a time.
        let set = set.build().ok();
        let one_by_one: Vec<GlobMatcher> = match set {
            Some(_) => Vec::new(),
            None => globs.iter().map(Glob::compile_matcher).collect(),
        };
        let mut hits = Vec::new();
        // Globs see visible paths only (`expandPackageGlob`, L157–164).
        for p in tree.files.iter().chain(tree.dirs.iter()) {
            match &set {
                Some(set) => set.matches_into(p, &mut hits),
                None => {
                    hits.clear();
                    hits.extend((0..one_by_one.len()).filter(|&g| one_by_one[g].is_match(p)));
                }
            }
            if hits.is_empty() || p.split('/').any(|s| s.starts_with('.')) {
                continue;
            }
            if resolve(p, &mut all) {
                for &g in &hits {
                    found[glob_entry[g]] = Some(true);
                }
            }
        }
    }
    let mut notes = Vec::new();
    for (e, f) in listed.iter().zip(&found) {
        match f {
            None => notes.push(outside(e)),
            Some(false) => notes.push(none(e)),
            Some(true) => {}
        }
    }
    let patterns: Vec<&str> = entries
        .iter()
        .map(String::as_str)
        .filter(|e| is_override(e))
        .collect();
    let all: Vec<String> = all.into_iter().map(str::to_owned).collect();
    let mut found = apply_patterns(&all, &patterns, kind, &mut notes);
    found.sort();
    found.dedup();
    Resolved { found, notes }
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
fn glob(pattern: &str) -> Result<Glob, globset::Error> {
    GlobBuilder::new(pattern).literal_separator(true).build()
}

/// [`glob`], compiled to match alone.
fn matcher(pattern: &str) -> Result<GlobMatcher, globset::Error> {
    Ok(glob(pattern)?.compile_matcher())
}

/// `applyPatterns` over `items` (skill roots, each the file `<root>/SKILL.md` upstream, or
/// prompt files): excludes (`!`), then force-includes (`+`, exact), then force-excludes (`-`,
/// exact). A pattern outside the package, or an exclusion that is no glob, gives a note and
/// is left out (upstream's would match nothing).
fn apply_patterns(
    items: &[String],
    patterns: &[&str],
    kind: Kind,
    notes: &mut Vec<Note>,
) -> Vec<String> {
    let field = kind.field();
    let mut excludes = Vec::new();
    let mut force_in = Vec::new();
    let mut force_out = Vec::new();
    for p in patterns {
        let (sign, rest) = p.split_at(1);
        let Some(normalized) = inside(rest) else {
            notes.push(Note {
                entry: (*p).to_owned(),
                text: format!("{field}: {p} is outside the package"),
            });
            continue;
        };
        match sign {
            "!" => match matcher(&normalized) {
                Ok(g) => excludes.push(g),
                Err(e) => notes.push(Note {
                    entry: (*p).to_owned(),
                    text: format!("{field}: {p}: {e}"),
                }),
            },
            "+" => force_in.push(normalized),
            _ => force_out.push(normalized),
        }
    }
    // `matchesAnyPattern` (L515–537): the file's relative path or name; for a `SKILL.md`, also
    // its directory's path or name.
    let matches_any = |item: &str| {
        let file = kind.file(item);
        let name = file.rsplit('/').next().unwrap_or(&file);
        excludes.iter().any(|g| {
            g.is_match(&file)
                || g.is_match(name)
                || (kind == Kind::Skills
                    && (g.is_match(item) || g.is_match(item.rsplit('/').next().unwrap_or(item))))
        })
    };
    // `matchesAnyExactPattern` (L542–561): the file's relative path; for a `SKILL.md`, also
    // its directory's.
    let exact = |item: &str, list: &[String]| {
        let file = kind.file(item);
        list.iter()
            .any(|p| *p == file || (kind == Kind::Skills && p == item))
    };
    let mut out: BTreeSet<&String> = items.iter().filter(|r| !matches_any(r)).collect();
    for r in items {
        if !out.contains(r) && exact(r, &force_in) {
            out.insert(r);
        }
    }
    out.into_iter()
        .filter(|r| !exact(r, &force_out))
        .cloned()
        .collect()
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
