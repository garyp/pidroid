//! The file system Rolldown reads: the tree in memory (`rolldown_fs`'s `MemoryFileSystem`), under a root that
//! exists on no real file system, with a record of every file read. The record is the build's `inputs`:
//! the modules and also the `package.json` files the resolver consulted, which a bundler's own module list
//! does not show (R2).

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use oxc_resolver::FileMetadata;
use rolldown_fs::{FileStat, FileSystem, MemoryFileSystem, OxcResolverFileSystem};
use rolldown_resolver::ResolveError;

use crate::Tree;

/// Where the tree is mounted.
pub const ROOT: &str = "/pidroid";

/// The tree path of an absolute module id, or `None` for ids outside the tree (virtual modules).
pub fn rel(id: &str) -> Option<&str> {
    id.strip_prefix(ROOT).and_then(|r| r.strip_prefix('/'))
}

/// `rel`, or the id itself, for messages.
pub fn show(id: &str) -> &str {
    rel(id).unwrap_or(id)
}

#[derive(Clone)]
pub struct TreeFs {
    inner: MemoryFileSystem,
    read: Arc<Mutex<BTreeSet<PathBuf>>>,
}

impl std::fmt::Debug for TreeFs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TreeFs")
    }
}

impl TreeFs {
    pub fn new(tree: &Tree) -> TreeFs {
        let mut inner = MemoryFileSystem::default();
        for (path, data) in &tree.files {
            inner.add_file_bytes(&Path::new(ROOT).join(path), data);
        }
        TreeFs {
            inner,
            read: Arc::default(),
        }
    }

    /// The same files with a record of its own, so one build's reads do not mix with another's.
    pub fn with_new_record(&self) -> TreeFs {
        TreeFs {
            inner: self.inner.clone(),
            read: Arc::default(),
        }
    }

    /// The tree paths of every file read so far, sorted.
    pub fn reads(&self) -> Vec<String> {
        let read = self.read.lock().expect("read record");
        // Sorted as strings (a `Path` compares by component).
        let mut paths: Vec<String> = read
            .iter()
            .filter_map(|p| p.to_str().and_then(rel))
            .map(str::to_string)
            .collect();
        paths.sort();
        paths
    }

    fn note(&self, path: &Path) {
        self.read
            .lock()
            .expect("read record")
            .insert(path.to_path_buf());
    }
}

impl FileSystem for TreeFs {
    fn remove_dir_all(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_dir_all(path)
    }
    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        self.inner.create_dir_all(path)
    }
    fn write(&self, path: &Path, content: &[u8]) -> io::Result<()> {
        self.inner.write(path, content)
    }
    fn exists(&self, path: &Path) -> bool {
        self.inner.exists(path)
    }
    fn read_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        self.inner.read_dir(path)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_file(path)
    }
    fn stat(&self, path: &Path) -> io::Result<Option<FileStat>> {
        self.inner.stat(path)
    }
}

impl OxcResolverFileSystem for TreeFs {
    fn new(_yarn_pnp: bool) -> Self {
        TreeFs {
            inner: MemoryFileSystem::default(),
            read: Arc::default(),
        }
    }
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let data = OxcResolverFileSystem::read(&self.inner, path)?;
        self.note(path);
        Ok(data)
    }
    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        let data = OxcResolverFileSystem::read_to_string(&self.inner, path)?;
        self.note(path);
        Ok(data)
    }
    fn metadata(&self, path: &Path) -> io::Result<FileMetadata> {
        self.inner.metadata(path)
    }
    fn symlink_metadata(&self, path: &Path) -> io::Result<FileMetadata> {
        self.inner.symlink_metadata(path)
    }
    fn read_link(&self, path: &Path) -> Result<PathBuf, ResolveError> {
        self.inner.read_link(path)
    }
    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.inner.canonicalize(path)
    }
}
