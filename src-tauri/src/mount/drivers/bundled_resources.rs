// src-tauri/src/mount/drivers/bundled_resources.rs
//
// Read-only driver serving files embedded in the Rust binary via include_bytes!.
// Used for /assets/pi-coding-agent (pi-coding-agent's docs/examples/README).
//
// Why not Tauri's resource_dir? Because app.path().resource_dir() returns an
// asset://localhost/... URL on Android which std::fs::read cannot open.
// include_bytes! is the established cross-platform pattern in this codebase
// (see src-tauri/src/asset_serving.rs).

use std::collections::BTreeSet;

use crate::mount::{Capabilities, DirEntry, FileStats, FsCallContext, FsDriver, FsError, RelPath};

// The build.rs-generated table.
mod generated {
    include!(concat!(env!("OUT_DIR"), "/bundled_resources.rs"));
}

pub struct BundledResourcesDriver {
    table: &'static [(&'static str, &'static [u8])],
}

impl BundledResourcesDriver {
    pub fn pi_coding_agent() -> Self {
        Self { table: generated::PI_CODING_AGENT }
    }

    fn lookup_file(&self, rel: &RelPath) -> Option<&'static [u8]> {
        let needle = rel.as_str();
        self.table.binary_search_by_key(&needle, |&(p, _)| p)
            .ok()
            .map(|i| self.table[i].1)
    }

    fn dir_entries_at(&self, rel: &RelPath) -> Vec<DirEntry> {
        let prefix = if rel.is_empty() {
            "".to_string()
        } else {
            format!("{}/", rel.as_str())
        };
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut out = Vec::new();
        for &(path, bytes) in self.table {
            let suffix = match path.strip_prefix(&prefix) {
                Some(s) => s,
                None => continue,
            };
            if let Some((segment, _rest)) = suffix.split_once('/') {
                // It's a subdirectory.
                if seen.insert(segment.to_string()) {
                    out.push(DirEntry {
                        name: segment.to_string(),
                        is_file: false,
                        is_dir: true,
                        size: 0,
                    });
                }
            } else if !suffix.is_empty() {
                // It's a file directly in this directory.
                if seen.insert(suffix.to_string()) {
                    out.push(DirEntry {
                        name: suffix.to_string(),
                        is_file: true,
                        is_dir: false,
                        size: bytes.len() as u64,
                    });
                }
            }
        }
        out
    }

    fn is_dir_path(&self, rel: &RelPath) -> bool {
        if rel.is_empty() { return true; }
        let prefix = format!("{}/", rel.as_str());
        self.table.iter().any(|&(p, _)| p.starts_with(&prefix))
    }
}

impl FsDriver for BundledResourcesDriver {
    fn kind(&self) -> &'static str { "bundled_resources" }
    fn capabilities(&self) -> Capabilities { Capabilities::READ_ONLY }

    fn read_file(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<Vec<u8>, FsError> {
        match self.lookup_file(rel) {
            Some(bytes) => Ok(bytes.to_vec()),
            None => {
                if self.is_dir_path(rel) {
                    Err(FsError::IsDirectory)
                } else {
                    Err(FsError::NotFound)
                }
            }
        }
    }

    fn write_file(&self, _: &RelPath, _: &[u8], _: &FsCallContext) -> Result<(), FsError> { Err(FsError::ReadOnly) }
    fn mkdir(&self, _: &RelPath, _: &FsCallContext) -> Result<(), FsError> { Err(FsError::ReadOnly) }
    fn unlink(&self, _: &RelPath, _: &FsCallContext) -> Result<(), FsError> { Err(FsError::ReadOnly) }

    fn exists(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<bool, FsError> {
        Ok(self.lookup_file(rel).is_some() || self.is_dir_path(rel))
    }

    fn stat(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<FileStats, FsError> {
        if let Some(bytes) = self.lookup_file(rel) {
            Ok(FileStats { is_file: true, is_dir: false, size: bytes.len() as u64, modified_ms: None })
        } else if self.is_dir_path(rel) {
            Ok(FileStats { is_file: false, is_dir: true, size: 0, modified_ms: None })
        } else {
            Err(FsError::NotFound)
        }
    }

    fn readdir(&self, rel: &RelPath, _ctx: &FsCallContext) -> Result<Vec<DirEntry>, FsError> {
        if !self.is_dir_path(rel) && !rel.is_empty() {
            return Err(FsError::NotADirectory);
        }
        Ok(self.dir_entries_at(rel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pi_coding_agent_table_is_nonempty() {
        let drv = BundledResourcesDriver::pi_coding_agent();
        assert!(!drv.table.is_empty(), "build.rs failed to enumerate pi-coding-agent resources");
    }

    #[test]
    fn pi_coding_agent_has_readme() {
        let drv = BundledResourcesDriver::pi_coding_agent();
        let rel = RelPath::new("README.md").unwrap();
        assert!(drv.exists(&rel, &FsCallContext::default()).unwrap());
        let content = drv.read_file(&rel, &FsCallContext::default()).unwrap();
        assert!(!content.is_empty());
    }

    #[test]
    fn readdir_lists_docs_subdirectory_entries() {
        let drv = BundledResourcesDriver::pi_coding_agent();
        let rel = RelPath::new("docs").unwrap();
        let entries = drv.readdir(&rel, &FsCallContext::default()).unwrap();
        assert!(entries.iter().any(|e| e.name == "skills.md" || e.name == "extensions.md"));
    }

    #[test]
    fn write_returns_read_only() {
        let drv = BundledResourcesDriver::pi_coding_agent();
        let rel = RelPath::new("foo.md").unwrap();
        let err = drv.write_file(&rel, b"x", &FsCallContext::default()).unwrap_err();
        assert!(matches!(err, FsError::ReadOnly));
    }
}
