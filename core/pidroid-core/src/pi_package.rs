//! Reading a Pi package for import (plan 2f Task 6; spec "Pi package import", controller calls
//! C1, C2 and plan Decisions 14–15): an `npm pack` `.tgz` or a `.zip`, in memory, as untrusted
//! input. Pure: nothing is written; Task 7 stages and writes what [`read_import`] returns.
//!
//! - **Recognizing** ([`read_import`]): gzip (`1f 8b`) is a tar whose entries all sit under
//!   `package/` (`npm pack`'s layout); a zip with `SKILL.md` at its root or in its one top folder
//!   is 2d's single skill ([`read_archive`], unchanged, refusals `Not a skill: <reason>`); a zip
//!   with `package.json` there is a package; anything else is [`ImportRefusal::NotImportable`].
//! - **Whole-archive caps (C1)**, refusing the package: [`MAX_IMPORT_PACKAGE_BYTES`] compressed,
//!   [`MAX_PACKAGE_ENTRIES`] entries, [`MAX_PACKAGE_CONTENT_BYTES`] of content (a tar counts the
//!   bytes out of the gzip stream as they are read, so a bomb stops there; a zip counts the
//!   declared sizes first, then the bytes read), and a `package.json` of at most
//!   [`MAX_PACKAGE_JSON_BYTES`].
//! - **Two passes** (spec "Reading"). Pass 1 reads `package.json` and every entry's raw path,
//!   type and size. Resolution runs on the UTF-8 paths, as upstream resolves a package
//!   directory (pi-coding-agent 1.8.0 `dist/core/package-manager.js` `collectPackageResources`,
//!   L2016–2061: the `pi` manifest's `skills`/`prompts` when it lists any resource, else the
//!   conventional `skills/` and `prompts/` directories; [`resolve_skill_roots`],
//!   [`resolve_prompt_files`]). Pass 2 reads only the entries under a resolved skill root or
//!   equal to a resolved prompt file. Every other entry is never read, and no path, link or
//!   type rule applies to it (C1): a package may hold anything in `dist/` or `node_modules/`.
//! - **Per item (C2, Decision 15)**: inside a root, 2d's archive rules apply
//!   ([`check_path_within`] on the path below the root, no link, device or encrypted entry,
//!   [`EntryReader`]'s sizes as declared and as read); the first broken entry skips its whole
//!   item with a reason naming the file. Then each skill's `SKILL.md` (UTF-8, at most
//!   [`MAX_REVIEW_TEXT_BYTES`], [`validate_name`], a description) and each prompt (a template
//!   name, UTF-8, at most [`MAX_TEMPLATE_BYTES`]). The first skill or prompt of a name, by
//!   path, wins; later ones are skipped (upstream keeps the first too and reports a collision,
//!   `skills.js` L321–358).
//! - **Identity (C1, Decision 14)**: `name` and `version` must be strings; they are display
//!   only, cleaned ([`clean`]) and cut to [`MAX_DISPLAY_NAME_CHARS`] and
//!   [`MAX_DISPLAY_VERSION_CHARS`], never a path.
//!
//! Where PiDroid differs from upstream (which installs a package directory it trusts): it reads
//! an archive; only skills and prompts are imported, and `pi.extensions`, `pi.themes`, or an
//! `extensions/` or `themes/` directory sets [`PackageRead::ignored_parts`]; a manifest entry
//! outside the package or matching nothing is a skipped item, not a silent skip; a later item
//! with a taken name is skipped, not loaded with a diagnostic; no `.gitignore`/`.ignore` files.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};

use serde_json::Value;

use crate::ext::manifest::{pi_resources, PiResources};
use crate::ext::skills::{resolve_prompt_files, resolve_skill_roots, Resolved};
use crate::ext::snapshot::check_path_within;
use crate::ext::Snapshot;
use crate::skills::{
    clean, frontmatter, read_archive, validate_name, EntryReader, MAX_REVIEW_TEXT_BYTES,
    SKILL_RULES,
};
use crate::templates::{is_template_name, MAX_TEMPLATE_BYTES};

/// The largest package archive, compressed (single skills keep 8 MiB,
/// [`crate::skills::MAX_IMPORT_ARCHIVE_BYTES`]).
pub const MAX_IMPORT_PACKAGE_BYTES: u64 = 16 << 20;
/// The most entries in a package archive.
pub const MAX_PACKAGE_ENTRIES: usize = 4096;
/// The most content in a package archive, counted as read.
pub const MAX_PACKAGE_CONTENT_BYTES: u64 = 64 << 20;
/// The largest `package.json`.
pub const MAX_PACKAGE_JSON_BYTES: u64 = 1 << 20;
/// The most characters of a package's shown name (npm's own limit is 214).
pub const MAX_DISPLAY_NAME_CHARS: usize = 214;
/// The most characters of a package's shown version.
pub const MAX_DISPLAY_VERSION_CHARS: usize = 64;

/// The longest path resolution sees, in bytes, and the most segments (plan 2f Task 6 fix):
/// far above `npm pack`'s real paths (a few hundred bytes, under 20 levels), and small enough
/// that resolving 4096 of them is cheap. A longer path is counted but never resolved.
pub const MAX_RESOLVED_PATH_BYTES: usize = 1024;
pub const MAX_RESOLVED_PATH_SEGMENTS: usize = 32;
/// The longest skip reason kept, in bytes.
const MAX_REASON_BYTES: usize = 1024;

/// The plan's Copy, "Refusals".
const NOTHING: &str = "This package has no skills or prompts PiDroid can import.";
const OVER_COMPRESSED: &str = "The package is over 16 MiB compressed";
const OVER_ENTRIES: &str = "The package is over 4096 entries";
const OVER_CONTENT: &str = "The package is over 64 MiB uncompressed";
const OVER_JSON: &str = "The package's package.json is over 1 MiB";

const _: () = assert!(MAX_IMPORT_PACKAGE_BYTES == 16 << 20 && MAX_PACKAGE_ENTRIES == 4096);
const _: () = assert!(MAX_PACKAGE_CONTENT_BYTES == 64 << 20 && MAX_PACKAGE_JSON_BYTES == 1 << 20);

/// What an imported archive is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Import {
    /// One skill (2d): the files of its folder, read by [`read_archive`].
    Skill(Snapshot),
    /// A Pi package.
    Package(PackageRead),
}

/// Why an archive is not imported. The text is the user's.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImportRefusal {
    /// Neither a skill nor a package, or a package whose `package.json` is unusable.
    #[error("Not a skill or Pi package: {0}")]
    NotImportable(String),
    /// The whole text: a package past a whole-archive cap, one with nothing to import, or a
    /// single skill's 2d refusal (`Not a skill: <reason>`).
    #[error("{0}")]
    Refused(String),
}

/// A package as read: what can be imported and what was left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageRead {
    /// `package.json`'s `name`, cleaned and cut. Display only.
    pub name: String,
    /// `package.json`'s `version`, cleaned and cut. Display only.
    pub version: String,
    /// The package also has extensions or themes, which PiDroid does not import.
    pub ignored_parts: bool,
    /// By root path.
    pub skills: Vec<PackageSkill>,
    /// By path.
    pub prompts: Vec<PackagePrompt>,
    /// Manifest notes, then skills by root, then prompts by path.
    pub skipped: Vec<Skipped>,
}

/// One importable skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageSkill {
    /// The skill's directory in the package (`skills/trip-notes`). Not cleaned.
    pub root: String,
    /// The frontmatter `name`, else the root's last segment; valid ([`validate_name`]).
    pub name: String,
    /// The frontmatter `description`, trimmed, not empty. Not cleaned.
    pub description: String,
    /// The root's files, paths relative to it, within [`SKILL_RULES`].
    pub snapshot: Snapshot,
}

/// One importable prompt template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackagePrompt {
    /// The file in the package (`prompts/review.md`). Not cleaned.
    pub path: String,
    /// The file name without `.md` ([`is_template_name`]).
    pub name: String,
    /// The file, UTF-8, at most [`MAX_TEMPLATE_BYTES`]. Not cleaned.
    pub text: String,
}

/// An item left out, with the reason the review screen shows (plan Copy, "Other skip
/// reasons"). Neither is cleaned: they quote archive paths and manifest entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// A skill root, a prompt path or a manifest entry.
    pub item: String,
    pub reason: String,
}

/// Reads `archive` (module docs).
pub fn read_import(archive: &[u8]) -> Result<Import, ImportRefusal> {
    if archive.len() as u64 > MAX_IMPORT_PACKAGE_BYTES {
        return Err(ImportRefusal::Refused(OVER_COMPRESSED.into()));
    }
    if archive.starts_with(&[0x1f, 0x8b]) {
        return read_package(&mut Tgz { archive }).map(Import::Package);
    }
    // Before the zip crate parses the central directory, which it does in full.
    if zip_declared_entries(archive) > MAX_PACKAGE_ENTRIES as u64 {
        return Err(ImportRefusal::Refused(OVER_ENTRIES.into()));
    }
    let zip = zip::ZipArchive::new(Cursor::new(archive)).map_err(|e| {
        ImportRefusal::NotImportable(format!("not a zip or gzip tar archive ({e})"))
    })?;
    // The raw names (metadata only) decide the layout.
    let names: Vec<Vec<u8>> = (0..zip.len())
        .filter_map(|i| zip.by_index_data(i).ok().map(|d| d.name_raw().to_vec()))
        .collect();
    if layout(&names, b"SKILL.md").is_some() {
        return single_skill(archive);
    }
    let Some(prefix) = layout(&names, b"package.json") else {
        // A `<folder>/SKILL.md` beside other top-level entries: 2d's reader says what is wrong
        // with it (`the archive holds more than one folder`, `… is outside the archive's
        // folder`), as it did before packages.
        if names.iter().any(|n| {
            n.strip_suffix(b"/SKILL.md")
                .is_some_and(|top| !top.is_empty() && !top.contains(&b'/'))
        }) {
            return single_skill(archive);
        }
        return Err(ImportRefusal::NotImportable(
            "the archive has no SKILL.md or package.json".into(),
        ));
    };
    read_package(&mut Zip {
        zip,
        prefix,
        read: 0,
    })
    .map(Import::Package)
}

/// The most entries any end-of-central-directory record in `archive` declares: every EOCD
/// signature in the last 64 KiB + 22 bytes, where zip 9.9.0 looks for one and from which it
/// tries each candidate (`read/zip_archive.rs` L242–318: it then reads exactly the declared
/// number of headers, L366); when a candidate may be zip64, also every zip64 EOCD record's
/// counts anywhere in the archive (the crate searches for those too). The largest is taken,
/// so no candidate the crate might use declares more. Linear in the archive's size.
fn zip_declared_entries(archive: &[u8]) -> u64 {
    const EOCD: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
    const EOCD64: [u8; 4] = [0x50, 0x4b, 0x06, 0x06];
    let u16_at = |i: usize| {
        archive
            .get(i..i + 2)
            .map_or(0, |b| u64::from(u16::from_le_bytes([b[0], b[1]])))
    };
    let u64_at = |i: usize| {
        archive
            .get(i..i + 8)
            .map_or(0, |b| u64::from_le_bytes(b.try_into().expect("8 bytes")))
    };
    let start = archive.len().saturating_sub(22 + 4 + (1 << 16));
    let mut most = 0u64;
    let mut zip64 = false;
    for i in start..archive.len().saturating_sub(3) {
        if archive[i..i + 4] == EOCD {
            let (on_disk, total) = (u16_at(i + 8), u16_at(i + 10));
            most = most.max(on_disk).max(total);
            zip64 |= on_disk == 0xFFFF || total == 0xFFFF;
            // Any other saturated field also sends the crate to zip64 (`may_be_zip64`).
            zip64 |= archive
                .get(i + 4..i + 20)
                .is_some_and(|b| b.chunks(2).any(|c| c == [0xFF, 0xFF]));
        }
    }
    if zip64 {
        for i in 0..archive.len().saturating_sub(3) {
            if archive[i..i + 4] == EOCD64 {
                most = most.max(u64_at(i + 24)).max(u64_at(i + 32));
            }
        }
    }
    most
}

/// 2d's single skill ([`read_archive`]), with its refusal text.
fn single_skill(archive: &[u8]) -> Result<Import, ImportRefusal> {
    read_archive(archive)
        .map(Import::Skill)
        .map_err(|e| ImportRefusal::Refused(format!("Not a skill: {e}")))
}

/// The prefix under which `marker` sits: `""` when it is at the root, `<top>/` when every
/// entry is in one top folder that holds it; `None` otherwise.
fn layout(names: &[Vec<u8>], marker: &[u8]) -> Option<Vec<u8>> {
    if names.iter().any(|n| n == marker) {
        return Some(Vec::new());
    }
    let tops: BTreeSet<&[u8]> = names
        .iter()
        .map(|n| n.split(|b| *b == b'/').next().unwrap_or(n))
        .collect();
    let [top] = tops.into_iter().collect::<Vec<_>>()[..] else {
        return None;
    };
    let mut prefix = top.to_vec();
    prefix.push(b'/');
    let mut path = prefix.clone();
    path.extend_from_slice(marker);
    names.contains(&path).then_some(prefix)
}

/// An entry's type, as the per-item rules see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryKind {
    File,
    Dir,
    Symlink,
    HardLink,
    Encrypted,
    /// A device, FIFO, sparse file or any other special entry.
    Other,
}

/// One entry, from pass 1.
#[derive(Debug)]
struct Meta {
    /// The path inside the package (prefix and a trailing `/` removed); `None` when it is
    /// outside the prefix or not UTF-8 (counted only).
    path: Option<String>,
    kind: EntryKind,
    /// The declared size.
    size: u64,
}

impl Meta {
    /// Whether resolution sees this entry: a path of at most [`MAX_RESOLVED_PATH_BYTES`] and
    /// [`MAX_RESOLVED_PATH_SEGMENTS`] segments. A longer one is counted, and pass 2 still holds
    /// it to the path rules when it lies under a resolved root.
    fn resolvable(&self) -> bool {
        self.path.as_deref().is_some_and(|p| {
            p.len() <= MAX_RESOLVED_PATH_BYTES
                && p.bytes().filter(|b| *b == b'/').count() < MAX_RESOLVED_PATH_SEGMENTS
        })
    }
}

/// Pass 1's result.
struct Listing {
    entries: Vec<Meta>,
    package_json: Vec<u8>,
}

/// The two archive formats behind the two passes.
trait Source {
    /// Pass 1: every entry's metadata and `package.json`, within the whole-archive caps.
    fn list(&mut self) -> Result<Listing, ImportRefusal>;
    /// Pass 2: calls `f` with each entry in `wanted` (indexes into the listing, ascending),
    /// in archive order, and a reader of its content.
    fn read_wanted(
        &mut self,
        wanted: &BTreeSet<usize>,
        f: &mut dyn FnMut(usize, &mut dyn Read) -> Result<(), ImportRefusal>,
    ) -> Result<(), ImportRefusal>;
}

/// The package found under the prefix (`package/` for a tar): passes, resolution and the
/// per-item rules.
fn read_package(source: &mut dyn Source) -> Result<PackageRead, ImportRefusal> {
    let listing = source.list()?;
    let not = ImportRefusal::NotImportable;
    let v: Value = serde_json::from_slice(&listing.package_json)
        .map_err(|e| not(format!("package.json: {e}")))?;
    let Value::Object(top) = v else {
        return Err(not("package.json: not a JSON object".into()));
    };
    let field = |key: &str| {
        top.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| not(format!("package.json has no {key}")))
    };
    let name = clean(&field("name")?, MAX_DISPLAY_NAME_CHARS);
    let version = clean(&field("version")?, MAX_DISPLAY_VERSION_CHARS);
    let pi: PiResources = pi_resources(top.get("pi")).map_err(not)?;

    // Resolution, on the UTF-8 paths of everything but directories.
    let paths: BTreeSet<String> = listing
        .entries
        .iter()
        .filter(|m| m.kind != EntryKind::Dir)
        .filter(|m| m.resolvable())
        .filter_map(|m| m.path.clone())
        .collect();
    let roots = resolve_skill_roots(&paths, pi.skills.as_deref());
    let prompt_files = resolve_prompt_files(&paths, pi.prompts.as_deref());
    let ignored_parts = pi.extensions
        || pi.themes
        || listing.entries.iter().any(|m| {
            m.path.as_deref().is_some_and(|p| {
                ["extensions", "themes"].iter().any(|d| {
                    p.strip_prefix(d).is_some_and(|r| {
                        r.starts_with('/') || (r.is_empty() && m.kind == EntryKind::Dir)
                    })
                })
            })
        });
    let mut skipped: Vec<Skipped> = Vec::new();
    for Resolved { notes, .. } in [&roots, &prompt_files] {
        skipped.extend(notes.iter().map(|n| Skipped {
            item: n.entry.clone(),
            reason: n.text.clone(),
        }));
    }

    // Pass 2: only the entries under a root or equal to a prompt file. A root inside another
    // found root is skipped (its files are the outer skill's), so every entry belongs to at
    // most one skill and is copied at most once per kind.
    let root_set: BTreeSet<&str> = roots.found.iter().map(String::as_str).collect();
    let mut skills: Vec<SkillItem> = roots
        .found
        .iter()
        .map(|r| {
            let mut item = SkillItem::new(r);
            if let Some(outer) = outer_root(&root_set, r) {
                item.error = Some(format!("Inside another skill: {outer}"));
            }
            item
        })
        .collect();
    let mut prompts: Vec<PromptItem> = prompt_files
        .found
        .iter()
        .map(|p| PromptItem::new(p))
        .collect();
    let skill_at: BTreeMap<&str, usize> = roots
        .found
        .iter()
        .enumerate()
        .map(|(i, r)| (r.as_str(), i))
        .collect();
    let prompt_at: BTreeMap<&str, usize> = prompt_files
        .found
        .iter()
        .enumerate()
        .map(|(i, p)| (p.as_str(), i))
        .collect();
    // Entry index → (its skill, its prompt), found by bounded prefix lookups.
    let mut owners: BTreeMap<usize, (Option<usize>, Option<usize>)> = BTreeMap::new();
    for (i, m) in listing.entries.iter().enumerate() {
        let Some(p) = m.path.as_deref() else {
            continue;
        };
        let skill = outer_root(&root_set, p).map(|r| skill_at[r]);
        let prompt = prompt_at.get(p).copied();
        if skill.is_some() || prompt.is_some() {
            owners.insert(i, (skill, prompt));
        }
    }
    let wanted: BTreeSet<usize> = owners.keys().copied().collect();
    source.read_wanted(&wanted, &mut |i, r| {
        let m = &listing.entries[i];
        let path = m.path.as_deref().expect("wanted entries have a path");
        let (skill, prompt) = owners[&i];
        let mut live_skill = skill.map(|k| &mut skills[k]).filter(|s| s.error.is_none());
        let mut live_prompt = prompt
            .map(|k| &mut prompts[k])
            .filter(|q| q.error.is_none());
        if live_skill.is_none() && live_prompt.is_none() {
            return Ok(());
        }
        // Read once, to one byte past the declared size, when some item may take it.
        let cap = if live_skill.is_none() {
            MAX_TEMPLATE_BYTES as u64
        } else {
            SKILL_RULES.max_file_bytes.max(MAX_TEMPLATE_BYTES as u64)
        };
        let content: Content = if m.kind == EntryKind::File && m.size <= cap {
            let mut buf = Vec::with_capacity(m.size as usize);
            match r.take(m.size + 1).read_to_end(&mut buf) {
                Ok(_) => Some(Ok(buf)),
                Err(e) => Some(Err(e.to_string())),
            }
        } else {
            None
        };
        if let Some(s) = live_skill.as_mut() {
            s.add(path, m, content.as_ref());
        }
        if let Some(q) = live_prompt.as_mut() {
            q.add(m, content.as_ref());
        }
        Ok(())
    })?;

    // The per-item rules on the items read; the first of a name wins.
    let mut out_skills: Vec<PackageSkill> = Vec::new();
    let mut names: BTreeSet<String> = BTreeSet::new();
    for s in skills {
        match s.finish() {
            Ok(skill) if names.contains(&skill.name) => skipped.push(Skipped {
                reason: format!("Another skill in this package is named {}", skill.name),
                item: skill.root,
            }),
            Ok(skill) => {
                names.insert(skill.name.clone());
                out_skills.push(skill);
            }
            Err((item, reason)) => skipped.push(Skipped {
                item,
                reason: cut_reason(reason),
            }),
        }
    }
    let mut out_prompts: Vec<PackagePrompt> = Vec::new();
    let mut names: BTreeSet<String> = BTreeSet::new();
    for q in prompts {
        match q.finish() {
            Ok(p) if names.contains(&p.name) => skipped.push(Skipped {
                reason: format!("Another prompt in this package is named {}", p.name),
                item: p.path,
            }),
            Ok(p) => {
                names.insert(p.name.clone());
                out_prompts.push(p);
            }
            Err((item, reason)) => skipped.push(Skipped {
                item,
                reason: cut_reason(reason),
            }),
        }
    }
    if out_skills.is_empty() && out_prompts.is_empty() && skipped.is_empty() {
        return Err(ImportRefusal::Refused(NOTHING.into()));
    }
    Ok(PackageRead {
        name,
        version,
        ignored_parts,
        skills: out_skills,
        prompts: out_prompts,
        skipped,
    })
}

/// The outermost of `roots` that `path` lies strictly below, by prefix lookups at its first
/// [`MAX_RESOLVED_PATH_SEGMENTS`] separators within [`MAX_RESOLVED_PATH_BYTES`] (a root is a
/// resolvable path's directory, so it is never longer).
fn outer_root<'r>(roots: &BTreeSet<&'r str>, path: &str) -> Option<&'r str> {
    path.bytes()
        .enumerate()
        .take(MAX_RESOLVED_PATH_BYTES + 1)
        .filter(|(_, b)| *b == b'/')
        .take(MAX_RESOLVED_PATH_SEGMENTS)
        .find_map(|(i, _)| roots.get(&path[..i]).copied())
}

/// An item's reason, at most [`MAX_REASON_BYTES`] (it may quote a long archive path).
fn cut_reason(s: String) -> String {
    if s.len() <= MAX_REASON_BYTES {
        return s;
    }
    let mut end = MAX_REASON_BYTES;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

/// The bytes pass 2 read of one entry (to one byte past its declared size), or the read's
/// error; `None` when it was not read (not a file, or larger than every interested item takes).
type Content = Option<Result<Vec<u8>, String>>;

/// A skill root while pass 2 reads its entries.
struct SkillItem {
    root: String,
    prefix: String,
    reader: EntryReader,
    files: BTreeMap<String, Vec<u8>>,
    /// The first broken entry's reason: the whole item is skipped (Decision 15).
    error: Option<String>,
}

impl SkillItem {
    fn new(root: &str) -> Self {
        Self {
            root: root.to_owned(),
            prefix: format!("{root}/"),
            reader: EntryReader::new(SKILL_RULES),
            files: BTreeMap::new(),
            error: None,
        }
    }

    /// `path` below the root, if it is.
    fn below<'p>(&self, path: &'p str) -> Option<&'p str> {
        path.strip_prefix(&self.prefix)
    }

    /// One entry under the root: 2d's rules (`read_archive`), the first failure kept.
    fn add(&mut self, path: &str, m: &Meta, content: Option<&Result<Vec<u8>, String>>) {
        let rel = self.below(path).expect("an entry under the root");
        if let Err(e) = self.check(rel, m, content) {
            self.error = Some(e);
        }
    }

    fn check(
        &mut self,
        rel: &str,
        m: &Meta,
        content: Option<&Result<Vec<u8>, String>>,
    ) -> Result<(), String> {
        check_path_within(rel, SKILL_RULES.max_depth)?;
        match m.kind {
            EntryKind::Dir => return Ok(()),
            EntryKind::File => {}
            EntryKind::Symlink => return Err(format!("{rel}: symbolic link")),
            EntryKind::HardLink => return Err(format!("{rel}: hard link")),
            EntryKind::Encrypted => return Err(format!("{rel}: encrypted")),
            EntryKind::Other => return Err(format!("{rel}: not a regular file")),
        }
        if self.files.contains_key(rel) {
            return Err(format!("{rel} appears twice"));
        }
        let bytes = match content {
            // Larger than the per-file cap: the reader refuses it on the declared size.
            None => self.reader.read(rel, m.size, &mut std::io::empty())?,
            Some(Err(e)) => return Err(format!("{rel}: {e}")),
            Some(Ok(b)) => self.reader.read(rel, m.size, &mut &b[..])?,
        };
        self.files.insert(rel.to_owned(), bytes);
        Ok(())
    }

    /// The skill, or `(root, reason)`.
    fn finish(self) -> Result<PackageSkill, (String, String)> {
        let root = self.root;
        let fail = |reason: String| Err((root.clone(), reason));
        if let Some(e) = self.error {
            return fail(e);
        }
        let Some(md) = self.files.get("SKILL.md") else {
            // Resolution found `SKILL.md` among the paths; only a directory entry of that
            // name gets here.
            return fail("SKILL.md: not a regular file".into());
        };
        if md.len() > MAX_REVIEW_TEXT_BYTES {
            return fail("Over 256 KiB: SKILL.md".into());
        }
        let Ok(md) = std::str::from_utf8(md) else {
            return fail("Not UTF-8: SKILL.md".into());
        };
        let fm = frontmatter(md);
        let last = root.rsplit('/').next().unwrap_or(&root).to_owned();
        let name = fm
            .name
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or(last);
        let errors = validate_name(&name);
        if !errors.is_empty() {
            return fail(errors.join("; "));
        }
        let description = fm.description.unwrap_or_default().trim().to_owned();
        if description.is_empty() {
            return fail("No description".into());
        }
        Ok(PackageSkill {
            root,
            name,
            description,
            snapshot: Snapshot { files: self.files },
        })
    }
}

const _: () = assert!(MAX_REVIEW_TEXT_BYTES == 256 * 1024 && MAX_TEMPLATE_BYTES == 64 * 1024);

/// A prompt file while pass 2 reads it.
struct PromptItem {
    path: String,
    bytes: Option<Vec<u8>>,
    error: Option<String>,
}

impl PromptItem {
    fn new(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            bytes: None,
            error: None,
        }
    }

    fn add(&mut self, m: &Meta, content: Option<&Result<Vec<u8>, String>>) {
        if let Err(e) = self.check(m, content) {
            self.error = Some(e);
        }
    }

    fn check(&mut self, m: &Meta, content: Option<&Result<Vec<u8>, String>>) -> Result<(), String> {
        let path = &self.path;
        // The segment rule only: a prompt's path is shown, never written (its name is).
        check_path_within(path, usize::MAX)?;
        match m.kind {
            EntryKind::File => {}
            EntryKind::Dir => return Ok(()),
            EntryKind::Symlink => return Err(format!("{path}: symbolic link")),
            EntryKind::HardLink => return Err(format!("{path}: hard link")),
            EntryKind::Encrypted => return Err(format!("{path}: encrypted")),
            EntryKind::Other => return Err(format!("{path}: not a regular file")),
        }
        if self.bytes.is_some() {
            return Err(format!("{path} appears twice"));
        }
        let declared = m.size;
        if declared > MAX_TEMPLATE_BYTES as u64 {
            return Err(format!("Over 64 KiB: {path}"));
        }
        let bytes = match content {
            None => return Err(format!("Over 64 KiB: {path}")),
            Some(Err(e)) => return Err(format!("{path}: {e}")),
            Some(Ok(b)) => b,
        };
        let len = bytes.len() as u64;
        if len > declared {
            return Err(format!(
                "{path} holds more than the {declared} bytes it declares"
            ));
        }
        if len < declared {
            return Err(format!(
                "{path} holds fewer than the {declared} bytes it declares"
            ));
        }
        self.bytes = Some(bytes.clone());
        Ok(())
    }

    /// The prompt, or `(path, reason)`.
    fn finish(self) -> Result<PackagePrompt, (String, String)> {
        let path = self.path;
        let fail = |reason: String| Err((path.clone(), reason));
        if let Some(e) = self.error {
            return fail(e);
        }
        let Some(bytes) = self.bytes else {
            return fail(format!("{path}: not a regular file"));
        };
        let file = path.rsplit('/').next().unwrap_or(&path);
        let name = file.strip_suffix(".md").unwrap_or(file).to_owned();
        if !is_template_name(&name) {
            return fail(format!("Not a prompt name: {name}"));
        }
        let Ok(text) = String::from_utf8(bytes) else {
            return fail(format!("Not UTF-8: {path}"));
        };
        Ok(PackagePrompt { path, name, text })
    }
}

// ---------------------------------------------------------------- tar (npm pack)

/// `npm pack`'s gzip tar: every entry under `package/`.
struct Tgz<'a> {
    archive: &'a [u8],
}

/// Counts the bytes out of the gzip stream and fails past [`MAX_PACKAGE_CONTENT_BYTES`], so a
/// bomb stops there (tar headers count too: "counted as read").
struct Counting<'a, R> {
    inner: R,
    read: &'a Cell<u64>,
    over: &'a Cell<bool>,
}

impl<R: Read> Read for Counting<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        let total = self.read.get() + n as u64;
        self.read.set(total);
        if total > MAX_PACKAGE_CONTENT_BYTES {
            self.over.set(true);
            return Err(std::io::Error::other(OVER_CONTENT));
        }
        Ok(n)
    }
}

/// The entry kind of a tar header (tar 0.4.46 `src/entry_type.rs` L128–153).
fn tar_kind(t: tar::EntryType) -> EntryKind {
    use tar::EntryType as T;
    match t {
        T::Regular | T::Continuous => EntryKind::File,
        T::Directory => EntryKind::Dir,
        T::Symlink => EntryKind::Symlink,
        T::Link => EntryKind::HardLink,
        _ => EntryKind::Other,
    }
}

const TAR_PREFIX: &[u8] = b"package/";

impl Tgz<'_> {
    /// Runs `f` over the entries, with the counting reader's refusal for any error past the cap.
    fn each(
        &self,
        mut f: impl FnMut(
            usize,
            &mut tar::Entry<'_, Counting<'_, flate2::read::GzDecoder<&[u8]>>>,
        ) -> Result<(), ImportRefusal>,
    ) -> Result<(), ImportRefusal> {
        let read = Cell::new(0);
        let over = Cell::new(false);
        let mut ar = tar::Archive::new(Counting {
            inner: flate2::read::GzDecoder::new(self.archive),
            read: &read,
            over: &over,
        });
        let fail = |e: std::io::Error| {
            if over.get() {
                ImportRefusal::Refused(OVER_CONTENT.into())
            } else {
                ImportRefusal::NotImportable(format!("not a gzip tar archive ({e})"))
            }
        };
        let entries = ar.entries().map_err(fail)?;
        for (i, entry) in entries.enumerate() {
            let mut entry = entry.map_err(fail)?;
            // A cap crossed inside `f`'s own read (`package.json`, an item) is the cap's refusal.
            f(i, &mut entry).map_err(|e| {
                if over.get() {
                    ImportRefusal::Refused(OVER_CONTENT.into())
                } else {
                    e
                }
            })?;
            if over.get() {
                return Err(ImportRefusal::Refused(OVER_CONTENT.into()));
            }
        }
        if over.get() {
            return Err(ImportRefusal::Refused(OVER_CONTENT.into()));
        }
        Ok(())
    }
}

impl Source for Tgz<'_> {
    fn list(&mut self) -> Result<Listing, ImportRefusal> {
        let mut entries = Vec::new();
        let mut package_json: Option<Vec<u8>> = None;
        self.each(|i, entry| {
            if i >= MAX_PACKAGE_ENTRIES {
                return Err(ImportRefusal::Refused(OVER_ENTRIES.into()));
            }
            let t = entry.header().entry_type();
            let size = entry.size();
            if t.is_pax_global_extensions() {
                entries.push(Meta {
                    path: None,
                    kind: EntryKind::Other,
                    size,
                });
                return Ok(());
            }
            let raw = entry.path_bytes().into_owned();
            let kind = tar_kind(t);
            let rel = match raw.strip_prefix(TAR_PREFIX) {
                Some(rel) => rel,
                None if raw == b"package" => b"",
                None => {
                    return Err(ImportRefusal::NotImportable(format!(
                        "{} is not in the package/ folder",
                        clean(&String::from_utf8_lossy(&raw), 200)
                    )))
                }
            };
            let rel = rel.strip_suffix(b"/").unwrap_or(rel);
            let path = std::str::from_utf8(rel)
                .ok()
                .filter(|p| !p.is_empty())
                .map(str::to_owned);
            if path.as_deref() == Some("package.json") && kind == EntryKind::File {
                if package_json.is_some() {
                    return Err(ImportRefusal::NotImportable(
                        "package.json appears twice".into(),
                    ));
                }
                package_json = Some(read_package_json(size, entry)?);
            }
            entries.push(Meta { path, kind, size });
            Ok(())
        })?;
        let package_json = package_json.ok_or_else(|| {
            ImportRefusal::NotImportable("the archive has no package.json".into())
        })?;
        Ok(Listing {
            entries,
            package_json,
        })
    }

    fn read_wanted(
        &mut self,
        wanted: &BTreeSet<usize>,
        f: &mut dyn FnMut(usize, &mut dyn Read) -> Result<(), ImportRefusal>,
    ) -> Result<(), ImportRefusal> {
        self.each(|i, entry| {
            if wanted.contains(&i) {
                f(i, entry)?;
            }
            Ok(())
        })
    }
}

/// `package.json`, declaring `size` bytes, read from `r`: at most [`MAX_PACKAGE_JSON_BYTES`].
fn read_package_json(size: u64, r: &mut impl Read) -> Result<Vec<u8>, ImportRefusal> {
    if size > MAX_PACKAGE_JSON_BYTES {
        return Err(ImportRefusal::Refused(OVER_JSON.into()));
    }
    let mut buf = Vec::with_capacity(size as usize);
    r.take(MAX_PACKAGE_JSON_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| ImportRefusal::NotImportable(format!("package.json: {e}")))?;
    if buf.len() as u64 > MAX_PACKAGE_JSON_BYTES {
        return Err(ImportRefusal::Refused(OVER_JSON.into()));
    }
    Ok(buf)
}

// ---------------------------------------------------------------- zip

/// A zip package: `package.json` at the root or in the one top folder (`prefix`).
struct Zip<'a> {
    zip: zip::ZipArchive<Cursor<&'a [u8]>>,
    prefix: Vec<u8>,
    /// Bytes read so far (`package.json` and pass 2), against [`MAX_PACKAGE_CONTENT_BYTES`].
    read: u64,
}

impl Zip<'_> {
    fn count(&mut self, n: u64) -> Result<(), ImportRefusal> {
        self.read += n;
        if self.read > MAX_PACKAGE_CONTENT_BYTES {
            return Err(ImportRefusal::Refused(OVER_CONTENT.into()));
        }
        Ok(())
    }
}

impl Source for Zip<'_> {
    fn list(&mut self) -> Result<Listing, ImportRefusal> {
        if self.zip.len() > MAX_PACKAGE_ENTRIES {
            return Err(ImportRefusal::Refused(OVER_ENTRIES.into()));
        }
        let mut entries = Vec::with_capacity(self.zip.len());
        let mut declared = 0u64;
        for i in 0..self.zip.len() {
            // Metadata only: nothing is decompressed (zip 9.9.0 `by_index_data`).
            let d = self
                .zip
                .by_index_data(i)
                .map_err(|e| ImportRefusal::NotImportable(format!("entry {i}: {e}")))?;
            let size = d.size();
            declared = declared.saturating_add(size);
            let kind = if d.is_dir() {
                EntryKind::Dir
            } else if d.is_symlink() {
                EntryKind::Symlink
            } else if d.encrypted() {
                EntryKind::Encrypted
            } else {
                EntryKind::File
            };
            let path = d
                .name_raw()
                .strip_prefix(&self.prefix[..])
                .map(|r| r.strip_suffix(b"/").unwrap_or(r))
                .and_then(|r| std::str::from_utf8(r).ok())
                .filter(|p| !p.is_empty())
                .map(str::to_owned);
            entries.push(Meta { path, kind, size });
        }
        if declared > MAX_PACKAGE_CONTENT_BYTES {
            return Err(ImportRefusal::Refused(OVER_CONTENT.into()));
        }
        let at = entries
            .iter()
            .position(|m| m.path.as_deref() == Some("package.json") && m.kind == EntryKind::File)
            .ok_or_else(|| {
                ImportRefusal::NotImportable("the archive has no package.json".into())
            })?;
        let size = entries[at].size;
        let mut f = self
            .zip
            .by_index(at)
            .map_err(|e| ImportRefusal::NotImportable(format!("package.json: {e}")))?;
        let package_json = read_package_json(size, &mut f)?;
        drop(f);
        self.count(package_json.len() as u64)?;
        Ok(Listing {
            entries,
            package_json,
        })
    }

    fn read_wanted(
        &mut self,
        wanted: &BTreeSet<usize>,
        f: &mut dyn FnMut(usize, &mut dyn Read) -> Result<(), ImportRefusal>,
    ) -> Result<(), ImportRefusal> {
        for &i in wanted {
            let encrypted = self.zip.by_index_data(i).is_ok_and(|d| d.encrypted());
            let mut n = 0u64;
            if encrypted {
                // Never opened: its kind skips the item.
                f(i, &mut std::io::empty())?;
                continue;
            }
            match self.zip.by_index(i) {
                Ok(mut entry) => {
                    let mut counted = Counted {
                        inner: &mut entry,
                        n: &mut n,
                    };
                    f(i, &mut counted)?;
                }
                Err(e) => {
                    let mut failing = Failing(e.to_string());
                    f(i, &mut failing)?;
                }
            }
            self.count(n)?;
        }
        Ok(())
    }
}

/// Counts the bytes read through it into `n`.
struct Counted<'a, R> {
    inner: R,
    n: &'a mut u64,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        *self.n += n as u64;
        Ok(n)
    }
}

/// A reader that fails with the zip crate's error for an entry it could not open.
struct Failing(String);

impl Read for Failing {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other(self.0.clone()))
    }
}
