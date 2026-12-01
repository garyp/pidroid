//! An extension's files as one immutable value (spec §7.10; plan 2a Task 5): read from a draft
//! with the snapshot caps, hashed for the card and the pin, and written into place.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::manifest::{parse_manifest, Manifest};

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
/// `[A-Za-z0-9._-]{1,64}` (not `.` or `..`), at most [`MAX_DEPTH`] deep; types in
/// [`FILE_TYPES`]; UTF-8 text. Empty directories are skipped. The first file that breaks a
/// cap, in path order, is named in the error with the cap.
pub fn read_draft(dir: &Path) -> Result<Snapshot, String> {
    read(dir).map_err(|e| e.to_string())
}

/// Reads an installed version's directory (`<data>/vfs/extensions/<name>/<version>`), with the
/// same rules as [`read_draft`]: it was written from a snapshot that met them, and anything
/// else in it is a change since the install.
pub fn read_installed(dir: &Path) -> Result<Snapshot, ReadError> {
    read(dir)
}

fn read(dir: &Path) -> Result<Snapshot, ReadError> {
    let rules = ReadError::Rules;
    let meta = fs::symlink_metadata(dir).map_err(|e| read_error(dir.display(), &e))?;
    if !meta.is_dir() {
        return Err(rules(format!("{} is not a directory", dir.display())));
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
            None => rules(format!("{}: {e}", dir.display())),
        })?;
        let rel = entry
            .path()
            .strip_prefix(dir)
            .map_err(|e| rules(e.to_string()))?
            .to_str()
            .ok_or_else(|| rules(format!("{}: the name is not UTF-8", entry.path().display())))?
            .replace(std::path::MAIN_SEPARATOR, "/");
        check_path(&rel).map_err(rules)?;
        let ft = entry.file_type();
        if ft.is_dir() {
            continue;
        }
        if !ft.is_file() {
            return Err(rules(format!("{rel}: only regular files are allowed (no symlinks)")));
        }
        if !FILE_TYPES.iter().any(|t| rel.ends_with(t)) {
            return Err(rules(format!(
                "{rel}: file type not allowed (only {})",
                FILE_TYPES.join(" ")
            )));
        }
        if files.len() == MAX_FILES {
            return Err(rules(format!("{rel}: more than {MAX_FILES} files")));
        }
        let len = entry
            .metadata()
            .map_err(|e| match e.io_error() {
                Some(io) => read_error(&rel, io),
                None => rules(format!("{rel}: {e}")),
            })?
            .len();
        if len > MAX_FILE_BYTES {
            return Err(rules(format!(
                "{rel}: {len} bytes; a file may have at most {MAX_FILE_BYTES}"
            )));
        }
        let file = open_regular(entry.path()).map_err(|e| read_error(&rel, &e))?;
        // Read at most one byte past the cap, so a file that grew since the stat is caught.
        let mut bytes = Vec::with_capacity(len as usize);
        std::io::Read::read_to_end(
            &mut std::io::Read::take(file, MAX_FILE_BYTES + 1),
            &mut bytes,
        )
        .map_err(|e| read_error(&rel, &e))?;
        let len = bytes.len() as u64;
        if len > MAX_FILE_BYTES {
            return Err(rules(format!(
                "{rel}: {len} bytes; a file may have at most {MAX_FILE_BYTES}"
            )));
        }
        total += len;
        if total > MAX_TOTAL_BYTES {
            return Err(rules(format!(
                "{rel}: the files reach {total} bytes; at most {MAX_TOTAL_BYTES} in total"
            )));
        }
        if std::str::from_utf8(&bytes).is_err() {
            return Err(rules(format!("{rel}: not UTF-8 text")));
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
/// [`MAX_DEPTH`] of them.
pub(crate) fn check_path(rel: &str) -> Result<(), String> {
    let segments: Vec<&str> = rel.split('/').collect();
    for s in &segments {
        let ok = (1..=64).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            && *s != "."
            && *s != "..";
        if !ok {
            return Err(format!(
                "{rel}: path segment {s:?} is not 1-64 characters of [A-Za-z0-9._-]"
            ));
        }
    }
    if segments.len() > MAX_DEPTH {
        return Err(format!(
            "{rel}: {} levels deep; at most {MAX_DEPTH}",
            segments.len()
        ));
    }
    Ok(())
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

    /// `package.json`, parsed ([`parse_manifest`]), whose entries and test are files of this
    /// snapshot (a leading `./` stripped).
    pub fn manifest(&self) -> Result<Manifest, String> {
        let json = self
            .files
            .get(PACKAGE_JSON)
            .ok_or_else(|| format!("{PACKAGE_JSON}: missing"))?;
        let m = parse_manifest(json)?;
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
    /// the path rules first ([`Snapshot::files`] is public), so none leaves `dir`.
    pub fn write_to(&self, dir: &Path) -> std::io::Result<()> {
        for rel in self.files.keys() {
            check_path(rel)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        }
        let mut tmp = dir.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = Path::new(&tmp);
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
        // Every file and directory of the tree, before the rename publishes it.
        crate::export::sync_tree(tmp)?;
        fs::rename(tmp, dir)?;
        if let Some(parent) = dir.parent() {
            fs::File::open(parent)?.sync_all()?;
        }
        Ok(())
    }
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
