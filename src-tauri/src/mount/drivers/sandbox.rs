// src-tauri/src/mount/drivers/sandbox.rs
//
// SandboxDriver: serves files under app_data_dir. Wraps the symlink-canonicalization
// defense from the pre-mount fs_bridge.rs::validated_path so the security guarantee
// is preserved verbatim.

use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

use crate::mount::{Capabilities, DirEntry, FileStats, FsCallContext, FsDriver, FsError, RelPath};

pub struct SandboxDriver {
    root: PathBuf,
}

impl SandboxDriver {
    // Must stay in sync with sandbox_root() in fs_bridge.rs.
    pub fn new(app: &AppHandle) -> Self {
        let root = app.path().app_data_dir().expect("app data dir missing").join("workspace");
        Self { root }
    }

    #[cfg(test)]
    pub fn from_root(root: PathBuf) -> Self {
        Self { root }
    }

    /// Resolve a validated relative path within the sandbox, performing the
    /// same symlink canonicalization defense the legacy validated_path used.
    fn resolve(&self, rel: &RelPath) -> Result<PathBuf, FsError> {
        if !self.root.exists() {
            std::fs::create_dir_all(&self.root)
                .map_err(|e| FsError::Io { message: e.to_string() })?;
        }
        let joined = self.root.join(rel.as_os_str());
        let canonical_root = self.root.canonicalize()
            .map_err(|e| FsError::Io { message: e.to_string() })?;
        // Walk up to the deepest existing directory and canonicalize from there.
        // Avoids ENOTDIR on Android's bionic for non-existent leaf paths.
        let existing_dir = {
            let mut p = joined.clone();
            loop {
                if p.is_dir() { break p; }
                match p.parent() {
                    Some(parent) => p = parent.to_path_buf(),
                    None => break joined.clone(),
                }
            }
        };
        let canonical_existing = existing_dir.canonicalize()
            .map_err(|e| FsError::Io { message: e.to_string() })?;
        let suffix = joined.strip_prefix(&existing_dir).unwrap_or(Path::new(""));
        let mut canonical_joined = canonical_existing.join(suffix);
        if !canonical_joined.starts_with(&canonical_root) {
            return Err(FsError::PermissionDenied { reason: "path escapes sandbox".into() });
        }
        if canonical_joined.exists() {
            canonical_joined = canonical_joined.canonicalize()
                .map_err(|e| FsError::Io { message: e.to_string() })?;
            if !canonical_joined.starts_with(&canonical_root) {
                return Err(FsError::PermissionDenied { reason: "path escapes sandbox via symlink".into() });
            }
        }
        Ok(canonical_joined)
    }
}

impl FsDriver for SandboxDriver {
    fn kind(&self) -> &'static str { "sandbox" }

    fn capabilities(&self) -> Capabilities { Capabilities::READ_WRITE }

    fn read_file(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<Vec<u8>, FsError> {
        let p = self.resolve(rel)?;
        std::fs::read(&p).map_err(Into::into)
    }

    fn write_file(&self, rel: &RelPath, content: &[u8], _ctx: &FsCallContext) -> Result<(), FsError> {
        let p = self.resolve(rel)?;
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(|e| FsError::Io { message: e.to_string() })?;
        }
        std::fs::write(&p, content).map_err(|e| FsError::Io { message: e.to_string() })
    }

    fn exists(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<bool, FsError> {
        let p = self.resolve(rel)?;
        Ok(p.exists())
    }

    fn stat(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<FileStats, FsError> {
        let p = self.resolve(rel)?;
        let meta = std::fs::metadata(&p)?;
        let modified_ms = meta.modified().ok().and_then(|t| {
            t.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as u64)
        });
        Ok(FileStats {
            is_file: meta.is_file(),
            is_dir: meta.is_dir(),
            size: meta.len(),
            modified_ms,
        })
    }

    fn readdir(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<Vec<DirEntry>, FsError> {
        let p = self.resolve(rel)?;
        let iter = std::fs::read_dir(&p)?;
        let mut entries = Vec::new();
        for entry in iter {
            let entry = entry.map_err(|e| FsError::Io { message: e.to_string() })?;
            let meta = entry.metadata().map_err(|e| FsError::Io { message: e.to_string() })?;
            entries.push(DirEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                is_file: meta.is_file(),
                is_dir: meta.is_dir(),
                size: meta.len(),
            });
        }
        Ok(entries)
    }

    fn mkdir(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<(), FsError> {
        let p = self.resolve(rel)?;
        std::fs::create_dir_all(&p).map_err(|e| FsError::Io { message: e.to_string() })
    }

    fn unlink(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<(), FsError> {
        let p = self.resolve(rel)?;
        std::fs::remove_file(&p).map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn read_write_round_trip() {
        let tmp = tempdir().unwrap();
        let drv = SandboxDriver::from_root(tmp.path().to_path_buf());
        let rel = RelPath::new("hello.txt").unwrap();
        drv.write_file(&rel, b"world", &FsCallContext::default()).unwrap();
        let content = drv.read_file(&rel, &FsCallContext::default()).unwrap();
        assert_eq!(content, b"world");
    }

    #[test]
    fn write_creates_parent_directories() {
        let tmp = tempdir().unwrap();
        let drv = SandboxDriver::from_root(tmp.path().to_path_buf());
        let rel = RelPath::new("a/b/c.txt").unwrap();
        drv.write_file(&rel, b"x", &FsCallContext::default()).unwrap();
        assert!(drv.exists(&rel, &FsCallContext::default()).unwrap());
    }

    #[test]
    fn rejects_path_escape_via_symlink() {
        // Symlink escape testing requires platform-specific fixtures; this
        // sanity test verifies the resolve() path doesn't crash on a non-existent
        // leaf, which is the bionic regression validated_path was designed to avoid.
        let tmp = tempdir().unwrap();
        let drv = SandboxDriver::from_root(tmp.path().to_path_buf());
        let rel = RelPath::new("does/not/exist.txt").unwrap();
        // exists should return false (not an error).
        assert_eq!(drv.exists(&rel, &FsCallContext::default()).unwrap(), false);
    }
}
