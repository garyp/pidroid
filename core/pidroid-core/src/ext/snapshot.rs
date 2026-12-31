//! An extension's files as one immutable value (spec §7.10; plan 2a Task 5): read from a draft
//! with the snapshot caps, hashed for the card and the pin, and written into place.

use crate::rename::rename_no_replace;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::manifest::{parse_installed_manifest, parse_manifest, Manifest};
use crate::jsbuild::packages::LOCK_FILE;

/// Most files in a snapshot.
pub const MAX_FILES: usize = 128;
/// Largest file, in bytes.
pub const MAX_FILE_BYTES: u64 = 512 * 1024;
// Every file of a snapshot can be transpiled.
const _: () = assert!(MAX_FILE_BYTES as usize == pidroid_convert_wire::MAX_TRANSPILE_SOURCE);
/// Largest snapshot, all files together, in bytes.
pub const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024;
/// Most path segments in a file's relative path, its name included (`a/b/c/d/e/f.ts`).
pub const MAX_DEPTH: usize = 6;
/// The file types a snapshot may hold.
pub const FILE_TYPES: [&str; 6] = [".ts", ".js", ".mjs", ".json", ".md", ".txt"];
/// The manifest's file.
pub const PACKAGE_JSON: &str = "package.json";

/// What a directory read as a [`Snapshot`] may hold ([`read_with`]). Every rule set also keeps
/// the path rules ([`check_path`]: segments of `[A-Za-z0-9._-]{1,64}`, never `.` or `..`) and
/// takes regular files only (no symlinks or other special files); empty directories are skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    /// Most files.
    pub max_files: usize,
    /// Largest file, in bytes.
    pub max_file_bytes: u64,
    /// All files together, in bytes.
    pub max_total_bytes: u64,
    /// Most path segments in a file's relative path, its name included.
    pub max_depth: usize,
    /// The file name endings allowed; `None` allows any.
    pub file_types: Option<&'static [&'static str]>,
    /// Whether every file must be UTF-8 text.
    pub utf8_only: bool,
    /// A file, by path, held to the total alone and not to the cap on one file.
    pub whole_only: Option<&'static str>,
}

/// An extension's snapshot ([`read_draft`], [`read_installed`]): the caps above, the types in
/// [`FILE_TYPES`], UTF-8 text.
pub const EXTENSION_RULES: Rules = Rules {
    max_files: MAX_FILES,
    max_file_bytes: MAX_FILE_BYTES,
    max_total_bytes: MAX_TOTAL_BYTES,
    max_depth: MAX_DEPTH,
    file_types: Some(&FILE_TYPES),
    utf8_only: true,
    // Never transpiled, which is what the cap on a file is for, and as long as its packages are many.
    whole_only: Some(LOCK_FILE),
};

/// The walk of an extension's directory ([`read_draft`], [`read_installed`]): the caps of
/// [`EXTENSION_RULES`] but any type and any bytes; [`Snapshot::check_types`] then holds every
/// file outside the extension's skill directories to [`FILE_TYPES`] and UTF-8 (plan 2d Task 7,
/// owner answer 12: a skill directory may hold files of any type).
pub const EXTENSION_WALK_RULES: Rules = Rules {
    file_types: None,
    utf8_only: false,
    ..EXTENSION_RULES
};

/// An extension's files: relative path (`/`-separated) → bytes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Snapshot {
    pub files: BTreeMap<String, Vec<u8>>,
}

/// Why a directory could not be read as a [`Snapshot`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    /// It is not a snapshot: missing, or a file breaks the rules (named, with the cap).
    #[error("{0}")]
    Rules(String),
    /// Reading failed (out of file descriptors, an I/O error, no permission): the same files
    /// may read when tried again (fix wave item 1).
    #[error("{0}")]
    Io(String),
}

/// `what: e`, as [`ReadError::Io`] unless `e` says the file is missing, a symlink or not
/// regular, which is what the files are, not a failure to read them.
fn read_error(what: impl std::fmt::Display, e: &std::io::Error) -> ReadError {
    let msg = format!("{what}: {e}");
    match e.raw_os_error() {
        Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP | libc::ENXIO) | None => {
            ReadError::Rules(msg)
        }
        Some(_) => ReadError::Io(msg),
    }
}

/// Reads the draft at `dir` (the agent's `/workspace/ext-drafts/<name>`) within the caps:
/// at most [`MAX_FILES`] regular files (symlinks and other special files refused) of at most
/// [`MAX_FILE_BYTES`] each and [`MAX_TOTAL_BYTES`] together; path segments of
/// `[A-Za-z0-9._-]{1,64}` (not `.` or `..`), at most [`MAX_DEPTH`] deep. Empty directories are
/// skipped. The first file that breaks a cap, in path order, is named in the error with the
/// cap. Then [`Snapshot::check_extension_types`]: types in [`FILE_TYPES`] and UTF-8 text,
/// except inside the extension's skill directories.
pub fn read_draft(dir: &Path) -> Result<Snapshot, String> {
    let snap = read_with(dir, &EXTENSION_WALK_RULES).map_err(|e| e.to_string())?;
    snap.check_extension_types()?;
    Ok(snap)
}

/// Reads an installed version's directory (`<data>/vfs/extensions/<name>/<version>`), with the
/// same rules as [`read_draft`]: it was written from a snapshot that met them, and anything
/// else in it is a change since the install. A pinned version re-reads the same way.
pub fn read_installed(dir: &Path) -> Result<Snapshot, ReadError> {
    let snap = read_with(dir, &EXTENSION_WALK_RULES)?;
    snap.check_extension_types().map_err(ReadError::Rules)?;
    Ok(snap)
}

/// Reads `dir` as a [`Snapshot`] under `rules` (see [`read_draft`] for how the caps apply):
/// the first file that breaks one, in path order, is named in the error with the cap.
pub fn read_with(dir: &Path, rules: &Rules) -> Result<Snapshot, ReadError> {
    let Rules {
        max_files,
        max_file_bytes,
        max_total_bytes,
        max_depth,
        file_types,
        utf8_only,
        whole_only,
    } = *rules;
    let rule = ReadError::Rules;
    let meta = fs::symlink_metadata(dir).map_err(|e| read_error(dir.display(), &e))?;
    if !meta.is_dir() {
        return Err(rule(format!("{} is not a directory", dir.display())));
    }
    let mut files = BTreeMap::new();
    let mut total = 0u64;
    let walk = walkdir::WalkDir::new(dir)
        .min_depth(1)
        .follow_links(false)
        .sort_by_file_name();
    for entry in walk {
        let entry = entry.map_err(|e| match e.io_error() {
            Some(io) => read_error(dir.display(), io),
            None => rule(format!("{}: {e}", dir.display())),
        })?;
        let rel = entry
            .path()
            .strip_prefix(dir)
            .map_err(|e| rule(e.to_string()))?
            .to_str()
            .ok_or_else(|| rule(format!("{}: the name is not UTF-8", entry.path().display())))?
            .replace(std::path::MAIN_SEPARATOR, "/");
        check_path_within(&rel, max_depth).map_err(rule)?;
        let ft = entry.file_type();
        if ft.is_dir() {
            continue;
        }
        if !ft.is_file() {
            return Err(rule(format!(
                "{rel}: only regular files are allowed (no symlinks)"
            )));
        }
        if let Some(types) = file_types {
            if !types.iter().any(|t| rel.ends_with(t)) {
                return Err(rule(format!(
                    "{rel}: file type not allowed (only {})",
                    types.join(" ")
                )));
            }
        }
        if files.len() == max_files {
            return Err(rule(format!("{rel}: more than {max_files} files")));
        }
        let len = entry
            .metadata()
            .map_err(|e| match e.io_error() {
                Some(io) => read_error(&rel, io),
                None => rule(format!("{rel}: {e}")),
            })?
            .len();
        let max_file_bytes = if whole_only == Some(rel.as_str()) {
            max_total_bytes
        } else {
            max_file_bytes
        };
        if len > max_file_bytes {
            return Err(rule(format!(
                "{rel}: {len} bytes; a file may have at most {max_file_bytes}"
            )));
        }
        let file = open_regular(entry.path()).map_err(|e| read_error(&rel, &e))?;
        // Read at most one byte past the cap, so a file that grew since the stat is caught.
        let mut bytes = Vec::with_capacity(len as usize);
        std::io::Read::read_to_end(
            &mut std::io::Read::take(file, max_file_bytes + 1),
            &mut bytes,
        )
        .map_err(|e| read_error(&rel, &e))?;
        let len = bytes.len() as u64;
        if len > max_file_bytes {
            return Err(rule(format!(
                "{rel}: {len} bytes; a file may have at most {max_file_bytes}"
            )));
        }
        total += len;
        if total > max_total_bytes {
            return Err(rule(format!(
                "{rel}: the files reach {total} bytes; at most {max_total_bytes} in total"
            )));
        }
        if utf8_only && std::str::from_utf8(&bytes).is_err() {
            return Err(rule(format!("{rel}: not UTF-8 text")));
        }
        files.insert(rel, bytes);
    }
    Ok(Snapshot { files })
}

/// Opens a file the walk saw as regular, as `ui/attachments.rs` opens staged files:
/// `O_NOFOLLOW` (a file swapped for a symlink since fails to open), `O_NONBLOCK` (one swapped
/// for a FIFO never blocks the open), and the opened file must be regular (fstat).
fn open_regular(path: &Path) -> std::io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other(
            "only regular files are allowed (no symlinks)",
        ));
    }
    Ok(file)
}

/// The path rules: `/`-separated segments of `[A-Za-z0-9._-]{1,64}`, none `.` or `..`, at most
/// [`MAX_DEPTH`] of them (an extension's; [`check_path_within`] takes another depth).
pub(crate) fn check_path(rel: &str) -> Result<(), String> {
    check_path_within(rel, MAX_DEPTH)
}

/// [`check_path`] with at most `max_depth` segments.
pub(crate) fn check_path_within(rel: &str, max_depth: usize) -> Result<(), String> {
    let segments: Vec<&str> = rel.split('/').collect();
    for s in &segments {
        if !is_segment(s) {
            return Err(format!(
                "{rel}: path segment {s:?} is not 1-64 characters of [A-Za-z0-9._-]"
            ));
        }
    }
    if segments.len() > max_depth {
        return Err(format!(
            "{rel}: {} levels deep; at most {max_depth}",
            segments.len()
        ));
    }
    Ok(())
}

/// One path segment: 1-64 characters of `[A-Za-z0-9._-]`, not `.` or `..`.
pub(crate) fn is_segment(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && s != "."
        && s != ".."
}

impl Snapshot {
    /// SHA-256 over the files in path order, each as `path \0 len(u64 BE) bytes`.
    pub fn digest(&self) -> [u8; 32] {
        let mut h = Sha256::new();
        for (path, bytes) in &self.files {
            h.update(path.as_bytes());
            h.update([0]);
            h.update((bytes.len() as u64).to_be_bytes());
            h.update(bytes);
        }
        h.finalize().into()
    }

    /// Refuses a file outside every directory of `roots` (skill directories, `/`-separated
    /// paths of this snapshot) whose type is not in [`FILE_TYPES`] or that is not UTF-8 text,
    /// naming the first in path order with the read's own messages.
    pub fn check_types(&self, roots: &[String]) -> Result<(), String> {
        for (rel, bytes) in &self.files {
            if roots.iter().any(|r| {
                rel.strip_prefix(r.as_str())
                    .is_some_and(|t| t.starts_with('/'))
            }) {
                continue;
            }
            if !FILE_TYPES.iter().any(|t| rel.ends_with(t)) {
                return Err(format!(
                    "{rel}: file type not allowed (only {})",
                    FILE_TYPES.join(" ")
                ));
            }
            if std::str::from_utf8(bytes).is_err() {
                return Err(format!("{rel}: not UTF-8 text"));
            }
        }
        Ok(())
    }

    /// [`Snapshot::check_types`] with the skill directories of this extension
    /// ([`super::skills::extension_skills`]), whose error it returns. A snapshot whose manifest
    /// does not parse has none: its manifest error comes when it is used.
    pub fn check_extension_types(&self) -> Result<(), String> {
        let roots = match self.installed_manifest() {
            Ok(m) => super::skills::extension_skills(self, &m)?.roots(),
            Err(_) => Vec::new(),
        };
        self.check_types(&roots)
    }

    /// `package.json`, parsed ([`parse_manifest`]), whose entries and test are files of this
    /// snapshot (a leading `./` stripped).
    pub fn manifest(&self) -> Result<Manifest, String> {
        self.manifest_by(parse_manifest)
    }

    /// [`Snapshot::manifest`] of an installed version's files ([`parse_installed_manifest`]).
    pub(crate) fn installed_manifest(&self) -> Result<Manifest, String> {
        self.manifest_by(parse_installed_manifest)
    }

    fn manifest_by(
        &self,
        parse: fn(&[u8]) -> Result<Manifest, String>,
    ) -> Result<Manifest, String> {
        let json = self
            .files
            .get(PACKAGE_JSON)
            .ok_or_else(|| format!("{PACKAGE_JSON}: missing"))?;
        let m = parse(json)?;
        for (field, path) in m
            .entries
            .iter()
            .map(|p| ("pidroid.extensions", p))
            .chain([("pidroid.test", &m.test)])
        {
            if !self.files.contains_key(snapshot_key(path)) {
                return Err(format!("{field}: {path:?} is not a file of the extension"));
            }
        }
        Ok(m)
    }

    /// Writes the files under `dir`, which must not exist: into `<dir>.tmp` (removed first if a
    /// crash left one), the whole tree synced, then renamed to `dir`. Every path is checked against
    /// the path rules with `rules`' depth first ([`Snapshot::files`] is public), so none leaves
    /// `dir`.
    pub fn write_to(&self, dir: &Path, rules: &Rules) -> std::io::Result<()> {
        let mut tmp = dir.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        self.write_tree(&tmp, rules)?;
        fs::rename(&tmp, dir)?;
        sync_parent(dir)
    }

    /// [`Snapshot::write_to`], replacing `dir` when it exists (plan 2d F2: a skill imported or
    /// added over an existing one), with the same checks. The new tree is written beside it to
    /// the hidden `.pidroid-new-<name>` and synced; then the old `dir` is renamed to the hidden
    /// `.pidroid-old-<name>`, the new one renamed in, and the old one removed. (Hidden, so no
    /// skill discovery lists them, and never a name a user's directory has.) `rename(2)` cannot
    /// replace a non-empty directory in one step, so between the two renames `dir` is absent:
    /// a crash there leaves `.pidroid-old-<name>`, which the next call puts back before it
    /// starts (or removes, when `dir` exists again).
    pub fn replace_at(&self, dir: &Path, rules: &Rules) -> std::io::Result<()> {
        let (new, old) = (hidden(dir, "new")?, hidden(dir, "old")?);
        if fs::symlink_metadata(&old).is_ok() {
            if fs::symlink_metadata(dir).is_ok() {
                fs::remove_dir_all(&old)?;
            } else {
                fs::rename(&old, dir)?;
            }
        }
        self.write_tree(&new, rules)?;
        match fs::symlink_metadata(dir) {
            Ok(_) => {
                fs::rename(dir, &old)?;
                fs::rename(&new, dir)?;
                sync_parent(dir)?;
                fs::remove_dir_all(&old)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => fs::rename(&new, dir)?,
            Err(e) => return Err(e),
        }
        sync_parent(dir)
    }

    /// [`Snapshot::write_to`] for a target that must stay the user's if it appears (plan 2f
    /// Decision 2, controller call C0: a package import never replaces anything). The tree is
    /// written and synced into the hidden `.pidroid-new-<name>.<random>` beside `dir`, then
    /// renamed to `dir` only if `dir` is absent:
    /// [`std::io::ErrorKind::AlreadyExists`] otherwise, and the temporary tree is removed. The
    /// absence is checked first and then again by the rename itself ([`rename_no_replace`]), so
    /// a folder that appears in between, even an empty one, which a plain `rename(2)` would
    /// replace, is never replaced.
    pub fn create_at(&self, dir: &Path, rules: &Rules) -> std::io::Result<()> {
        let exists = || std::io::Error::new(std::io::ErrorKind::AlreadyExists, "already exists");
        if fs::symlink_metadata(dir).is_ok() {
            return Err(exists());
        }
        // A random suffix, so the temporary tree is never a folder the user named (write_tree
        // removes what is at its path first).
        let mut suffix = [0u8; 8];
        getrandom::fill(&mut suffix).map_err(std::io::Error::other)?;
        let mut new = hidden(dir, "new")?.into_os_string();
        new.push(format!(".{}", crate::skills::hex(&suffix)));
        let new = PathBuf::from(new);
        let written = self.write_tree(&new, rules).and_then(|()| {
            match rename_no_replace(&new, dir) {
                // No no-replace rename on this file system: check, then rename. A folder that
                // appears in the instant between the two is replaced only if it is empty
                // (`rename(2)` refuses a non-empty one); app storage (ext4, f2fs) has the flag.
                Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {
                    if fs::symlink_metadata(dir).is_ok() {
                        return Err(exists());
                    }
                    match fs::rename(&new, dir) {
                        Err(e)
                            if matches!(e.raw_os_error(), Some(libc::EEXIST | libc::ENOTEMPTY)) =>
                        {
                            Err(exists())
                        }
                        r => r,
                    }
                }
                r => r,
            }
        });
        if let Err(e) = written {
            let _ = fs::remove_dir_all(&new);
            return Err(e);
        }
        sync_parent(dir)
    }

    /// Writes the files, synced, into `dir`, which the caller named uniquely (removed first if
    /// it exists), with [`Snapshot::write_to`]'s path checks; nothing is renamed.
    pub fn write_tree_at(&self, dir: &Path, rules: &Rules) -> std::io::Result<()> {
        self.write_tree(dir, rules)
    }

    /// Checks every path, then writes the tree, synced, into `tmp` (removed first if a crash
    /// left one).
    fn write_tree(&self, tmp: &Path, rules: &Rules) -> std::io::Result<()> {
        for rel in self.files.keys() {
            check_path_within(rel, rules.max_depth)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        }
        match fs::remove_dir_all(tmp) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        fs::create_dir_all(tmp)?;
        for (rel, bytes) in &self.files {
            let path = tmp.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::File::create(&path)?.write_all(bytes)?;
        }
        // Every file and directory of the tree, before a rename publishes it.
        crate::export::sync_tree(tmp)
    }
}

/// `.pidroid-<what>-<name>` beside `dir` (`<parent>/<name>`).
fn hidden(dir: &Path, what: &str) -> std::io::Result<PathBuf> {
    let name = dir
        .file_name()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no file name"))?;
    let mut hidden = std::ffi::OsString::from(format!(".pidroid-{what}-"));
    hidden.push(name);
    Ok(dir.with_file_name(hidden))
}

/// Flushes the renames in `dir`'s parent.
fn sync_parent(dir: &Path) -> std::io::Result<()> {
    if let Some(parent) = dir.parent() {
        fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

/// The snapshot key of a manifest path: `./index.ts` → `index.ts`.
pub(crate) fn snapshot_key(path: &str) -> &str {
    path.strip_prefix("./").unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A failure to read (no descriptors, I/O, permission) is not a mismatch; missing files,
    /// symlinks and special files are (fix wave item 1).
    #[test]
    fn read_errors_are_classified() {
        let err = |code| read_error("f", &std::io::Error::from_raw_os_error(code));
        for code in [libc::EMFILE, libc::ENFILE, libc::EIO, libc::EACCES] {
            assert!(matches!(err(code), ReadError::Io(_)), "{code}");
        }
        for code in [libc::ENOENT, libc::ENOTDIR, libc::ELOOP, libc::ENXIO] {
            assert!(matches!(err(code), ReadError::Rules(_)), "{code}");
        }
        let custom = std::io::Error::other("only regular files are allowed (no symlinks)");
        assert!(matches!(read_error("f", &custom), ReadError::Rules(_)));
    }
}

#[cfg(test)]
mod lock_cap_tests {
    use super::*;

    #[test]
    fn the_lock_alone_may_be_larger_than_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let large = vec![b' '; MAX_FILE_BYTES as usize + 1];
        fs::write(dir.path().join(LOCK_FILE), &large).unwrap();
        let read = read_with(dir.path(), &EXTENSION_WALK_RULES).unwrap();
        assert_eq!(read.files[LOCK_FILE], large);
        fs::write(
            dir.path().join(LOCK_FILE),
            vec![b' '; MAX_TOTAL_BYTES as usize + 1],
        )
        .unwrap();
        assert!(read_with(dir.path(), &EXTENSION_WALK_RULES).is_err());
        fs::remove_file(dir.path().join(LOCK_FILE)).unwrap();
        fs::write(dir.path().join("a.json"), &large).unwrap();
        assert!(read_with(dir.path(), &EXTENSION_WALK_RULES).is_err());
    }
}
