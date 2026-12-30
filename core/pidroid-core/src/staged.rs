//! Writing a tree of untrusted files into a new folder of the app's own: each file is new, each
//! path stays inside the folder, no link is made, and the room of every write is claimed
//! ([`DiskSpace::claim`]).

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::PathBuf;

use crate::disk_space::{Claim, DiskSpace};

/// What a file or folder is charged beyond its bytes. It stands for one file system block per
/// entry, for its index node and its name: an estimate, not measured on a phone.
pub(crate) const ENTRY_BYTES: u64 = 4096;

#[derive(Debug)]
pub(crate) enum WriteError {
    BadPath(String),
    Exists(String),
    StorageFull,
    /// The source ended before the size named.
    Short,
    /// The source failed.
    Source(io::Error),
    /// The file system failed.
    Io(io::Error),
}

pub(crate) struct TreeWriter {
    root: PathBuf,
    disk: DiskSpace,
    /// One charge for each file and folder made, held while the tree is written: empty ones
    /// use the file system too, and their bytes would not say so.
    charged: Vec<Claim>,
}

/// How much of a file is held at once.
const PIECE: usize = 64 * 1024;

impl TreeWriter {
    /// Writes under `root`, a folder the caller has just made and nothing else writes to.
    pub(crate) fn new(root: PathBuf, disk: DiskSpace) -> Self {
        Self {
            root,
            disk,
            charged: Vec::new(),
        }
    }

    /// Writes `size` bytes of `from` as the new file at the relative path `path`, making its
    /// folders. A failure may leave part of it: the caller removes the tree.
    pub(crate) fn file(
        &mut self,
        path: &str,
        size: u64,
        from: &mut impl Read,
    ) -> Result<u64, WriteError> {
        if path.contains('\0') || path.split('/').any(|p| matches!(p, "" | "." | "..")) {
            return Err(WriteError::BadPath(path.to_string()));
        }
        // A size that does not fit is refused before the file is made.
        drop(self.claim(size)?);
        let full = self.root.join(path);
        if let Some((folder, _)) = path.rsplit_once('/') {
            self.folders(folder)?;
        }
        let charge = self.claim(ENTRY_BYTES)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&full)
            .map_err(|e| failed(path, e))?;
        self.charged.push(charge);
        let mut from = from.take(size);
        let mut piece = vec![0; usize::try_from(size).map_or(PIECE, |s| s.min(PIECE))];
        let mut written = 0;
        while written < size {
            let n = match from.read(&mut piece) {
                Ok(0) => return Err(WriteError::Short),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(WriteError::Source(e)),
            };
            let _room = self.claim(n as u64)?;
            file.write_all(&piece[..n]).map_err(|e| failed(path, e))?;
            written += n as u64;
        }
        Ok(written)
    }

    fn claim(&self, bytes: u64) -> Result<Claim, WriteError> {
        self.disk
            .claim(&self.root, bytes)
            .map_err(|_| WriteError::StorageFull)
    }

    /// Makes the folders of the checked relative path `folder` that are not there.
    fn folders(&mut self, folder: &str) -> Result<(), WriteError> {
        if self.root.join(folder).is_dir() {
            return Ok(());
        }
        let mut at = self.root.clone();
        for part in folder.split('/') {
            at.push(part);
            if at.is_dir() {
                continue;
            }
            let charge = self.claim(ENTRY_BYTES)?;
            fs::create_dir(&at).map_err(|e| failed(folder, e))?;
            self.charged.push(charge);
        }
        Ok(())
    }
}

/// What a failure to make or write `path` means.
fn failed(path: &str, e: io::Error) -> WriteError {
    use io::ErrorKind::{AlreadyExists, InvalidFilename, NotADirectory, StorageFull};
    match e.kind() {
        AlreadyExists | NotADirectory => WriteError::Exists(path.to_string()),
        // The file system's own limit on a name or a path.
        InvalidFilename => WriteError::BadPath(path.to_string()),
        StorageFull => WriteError::StorageFull,
        _ => WriteError::Io(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk_space::RESERVE_BYTES;
    use std::path::Path;

    fn plenty() -> DiskSpace {
        DiskSpace::new(|_| Ok(u64::MAX))
    }

    fn writer(disk: DiskSpace) -> (tempfile::TempDir, TreeWriter) {
        let dir = tempfile::tempdir().unwrap();
        let writer = TreeWriter::new(dir.path().to_path_buf(), disk);
        (dir, writer)
    }

    fn put(w: &mut TreeWriter, path: &str, data: &[u8]) -> Result<u64, WriteError> {
        w.file(path, data.len() as u64, &mut &data[..])
    }

    #[test]
    fn files_are_written_in_their_folders() {
        let (dir, mut w) = writer(plenty());
        let big = vec![3; 200_000];
        assert_eq!(put(&mut w, "a/b/c", &big).unwrap(), 200_000);
        assert_eq!(put(&mut w, "a/d", b"").unwrap(), 0);
        assert_eq!(std::fs::read(dir.path().join("a/b/c")).unwrap(), big);
        assert_eq!(std::fs::read(dir.path().join("a/d")).unwrap(), b"");
    }

    #[test]
    fn a_source_gives_only_the_size_named() {
        let (dir, mut w) = writer(plenty());
        let mut from: &[u8] = b"abcdef";
        w.file("x", 4, &mut from).unwrap();
        assert_eq!(std::fs::read(dir.path().join("x")).unwrap(), b"abcd");
        assert_eq!(from, b"ef");
    }

    #[test]
    fn a_path_that_leaves_the_folder_is_refused() {
        let (dir, mut w) = writer(plenty());
        for path in ["a/../b", "../b", "/a", "", "a//b", "a/", ".", "a\0b"] {
            let got = put(&mut w, path, b"x");
            assert!(
                matches!(got, Err(WriteError::BadPath(_))),
                "{path:?}: {got:?}"
            );
        }
        let long = "n".repeat(256);
        assert!(matches!(
            put(&mut w, &long, b"x"),
            Err(WriteError::BadPath(_))
        ));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_name_is_written_once() {
        let (dir, mut w) = writer(plenty());
        put(&mut w, "a", b"first").unwrap();
        put(&mut w, "d/e", b"").unwrap();
        // The same file; a folder where there is a file; a file where there is a folder.
        for path in ["a", "a/b", "a/b/c", "d"] {
            let got = put(&mut w, path, b"second");
            assert!(matches!(got, Err(WriteError::Exists(_))), "{path}: {got:?}");
        }
        assert_eq!(std::fs::read(dir.path().join("a")).unwrap(), b"first");
    }

    #[test]
    fn a_short_source_is_an_error() {
        let (_dir, mut w) = writer(plenty());
        let got = w.file("a", 10, &mut &b"abc"[..]);
        assert!(matches!(got, Err(WriteError::Short)), "{got:?}");
    }

    #[test]
    fn a_source_that_fails_is_told_apart_from_the_disk() {
        struct Fails;
        impl Read for Fails {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::ErrorKind::TimedOut.into())
            }
        }
        let (_dir, mut w) = writer(plenty());
        let got = w.file("a", 1, &mut Fails);
        assert!(
            matches!(&got, Err(WriteError::Source(e)) if e.kind() == io::ErrorKind::TimedOut),
            "{got:?}"
        );
    }

    #[test]
    fn the_reserve_is_left_free() {
        let (dir, mut w) = writer(DiskSpace::new(|_| Ok(RESERVE_BYTES)));
        assert!(matches!(
            put(&mut w, "a", b"x"),
            Err(WriteError::StorageFull)
        ));
        assert!(!dir.path().join("a").exists());
    }

    #[test]
    fn a_claim_that_does_not_fit_is_refused_before_the_file_is_made() {
        let (dir, mut w) = writer(DiskSpace::new(|_| Ok(RESERVE_BYTES + (64 << 20))));
        let got = w.file("a", 8 << 30, &mut io::repeat(0));
        assert!(matches!(got, Err(WriteError::StorageFull)), "{got:?}");
        assert!(!dir.path().join("a").exists());
    }

    #[test]
    fn every_entry_is_charged_while_the_tree_is_written() {
        let disk = DiskSpace::new(|_| Ok(RESERVE_BYTES + 10 * ENTRY_BYTES));
        let (_dir, mut w) = writer(disk.clone());
        for i in 0..8 {
            put(&mut w, &format!("e{i}"), b"").unwrap();
        }
        // A folder is an entry too.
        put(&mut w, "d/e", b"").unwrap();
        assert!(matches!(
            put(&mut w, "f", b""),
            Err(WriteError::StorageFull)
        ));
        drop(w);
        // The charges end with the writer.
        assert!(disk.claim(Path::new("/"), 10 * ENTRY_BYTES).is_ok());
    }
}
