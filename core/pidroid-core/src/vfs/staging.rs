//! The staging folder: files being written that nothing names yet. It lies beside the mounts, so on their file system
//! (a rename puts a staged file in place) and in no listing.
//!
//! A staged file is removed when its [`Staged`] is dropped, and those of a process that ended go when the next
//! [`Vfs`] is made ([`Vfs::sweep_staging`]). There is one exception. A document in `/shared` cannot be replaced in one
//! step, so once its old content is being overwritten the staged file is the only whole copy. It is marked for that
//! time ([`Staged::mark`]), and a marked file that was not finished is moved to [`RECOVERED`] instead.
//!
//! `/workspace/recovered` is an ordinary folder of the workspace, made when it is first needed. Every file in it has a
//! name of its own and replaces none, and PiDroid never removes one: that is for the user or the AI. What is in it was
//! bound for a folder the user shared and now lies under `/workspace`, so the workspace's permissions hold for it, not
//! those of `/shared`: the AI reads it without asking.
//!
//! A staged file is locked (`flock`) while it is held, so a VFS made while one before it still finishes a call leaves
//! that call's file alone.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustix::fs::{flock, FlockOperation};

use super::path::validated_path;
use super::{vfs_name, FsError, Vfs};
use crate::broker::capability::Mount;
use crate::broker::JOB_ROOT;
use crate::rename::rename_no_replace;

/// The folder's name under the VFS root. No mount has it, so no path names it.
const STAGING_DIR: &str = ".staging";
/// The ending of a mark: a file beside the staged one that holds the path of the document being overwritten.
const MARK: &str = ".overwriting";
/// Where the content of a document that could not be replaced is kept, below `/workspace`.
const RECOVERED: &str = "recovered";
/// The longest file name storage takes, in bytes, and the longest ending of one that counts as an extension.
const MAX_NAME: usize = 255;
const MAX_EXT: usize = 32;
/// The file under the VFS root that records that the job root is reserved. No mount has it.
const JOBS_RESERVED: &str = ".jobs-reserved";
/// Where content at the job root that no job made goes, below `/workspace`.
const MOVED_JOB_ROOT: &str = "recovered-jobs";
/// Bytes copied at a time.
const PIECE: usize = 1 << 20;

/// A file in the staging folder, removed when this is dropped.
pub(super) struct Staged {
    pub file: Arc<File>,
    path: PathBuf,
    /// Left for the next start, which keeps it by its mark.
    left: bool,
}

impl Drop for Staged {
    fn drop(&mut self) {
        if self.left {
            return;
        }
        // The mark first: a kill between the two then leaves a file that is not kept.
        let _ = std::fs::remove_file(self.mark_path());
        let _ = std::fs::remove_file(&self.path);
    }
}

fn mark_of(path: &Path) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(MARK);
    p.into()
}

impl Staged {
    fn mark_path(&self) -> PathBuf {
        mark_of(&self.path)
    }

    pub fn len(&self) -> io::Result<u64> {
        Ok(self.file.metadata()?.len())
    }

    /// Puts the file's position at its start.
    pub fn rewind(&self) -> io::Result<()> {
        (&*self.file).rewind()
    }

    /// Records that the document `vfs` is about to be overwritten with this file, which is written to storage first.
    pub fn mark(&self, vfs: &str) -> io::Result<()> {
        self.file.sync_all()?;
        let mut mark = File::create(self.mark_path())?;
        mark.write_all(vfs.as_bytes())?;
        mark.sync_all()
    }

    /// Puts the file at `to`, replacing a file there, whose permissions it takes. It is written to storage first:
    /// otherwise a power cut can leave an empty file under the new name.
    pub fn place(self, to: &Path) -> io::Result<()> {
        self.file.sync_all()?;
        self.replace(to)?;
        if let Some(dir) = to.parent().and_then(|p| File::open(p).ok()) {
            let _ = dir.sync_all();
        }
        Ok(())
    }

    /// [`Staged::place`] without writing to storage: a power cut can then leave the file empty, as one after a write in
    /// place can. A write of a whole file is not durable until `vfs_flush`, and syncing each one is slow where many
    /// files are written in turn (a git switch).
    pub fn replace(&self, to: &Path) -> io::Result<()> {
        match std::fs::symlink_metadata(to) {
            Ok(old) if old.is_file() => self.file.set_permissions(old.permissions())?,
            _ => {}
        }
        std::fs::rename(&self.path, to)
    }

    /// Puts the file at `to` only where nothing is, else `AlreadyExists`. It is not synced: there is no old content
    /// that a power cut could take.
    pub fn place_new(&self, to: &Path) -> io::Result<()> {
        match rename_no_replace(&self.path, to) {
            Err(e) if e.kind() == io::ErrorKind::Unsupported => {
                if std::fs::symlink_metadata(to).is_ok() {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                std::fs::rename(&self.path, to)
            }
            res => res,
        }
    }
}

/// Clears the job root ([`JOB_ROOT`]) under `vfs_root` at a start, before any job runs.
///
/// Only jobs write under the root once it is reserved, which [`JOBS_RESERVED`] records: from then
/// on a folder there is a job's leftover and is removed. Anything else found at the root (what
/// was there before it was reserved, or a file or link) is the user's: it moves whole to a free
/// name like [`MOVED_JOB_ROOT`] in `/workspace`.
pub(crate) fn sweep_job_root(vfs_root: &Path) {
    let root = vfs_root.join(JOB_ROOT.trim_start_matches('/'));
    let reserved = vfs_root.join(JOBS_RESERVED);
    let swept = match std::fs::symlink_metadata(&root) {
        Ok(m) if m.is_dir() && reserved.exists() => std::fs::remove_dir_all(&root),
        Ok(_) => move_aside(&root),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    };
    // Not recorded after a failure, so that the next start does not take the content for a job's.
    let recorded = swept
        .and_then(|()| std::fs::create_dir_all(vfs_root))
        .and_then(|()| File::create(reserved).map(drop));
    if let Err(e) = recorded {
        log::error!(target: "pidroid::vfs", "cannot sweep {JOB_ROOT}: {e}");
    }
}

/// Moves the entry at the job root (a link itself, not what it names) to a free name beside it.
fn move_aside(root: &Path) -> io::Result<()> {
    for n in 1.. {
        let name = if n == 1 {
            MOVED_JOB_ROOT.to_owned()
        } else {
            format!("{MOVED_JOB_ROOT} ({n})")
        };
        let to = root.with_file_name(&name);
        let moved = match rename_no_replace(root, &to) {
            Err(e) if e.kind() == io::ErrorKind::Unsupported => {
                if std::fs::symlink_metadata(&to).is_ok() {
                    continue;
                }
                std::fs::rename(root, &to)
            }
            res => res,
        };
        match moved {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Ok(()) => {
                log::warn!(target: "pidroid::vfs", "{JOB_ROOT} is reserved; what was there is in /workspace/{name}");
                return Ok(());
            }
            Err(e) => return Err(e),
        }
    }
    unreachable!("some number is free")
}

impl Vfs {
    fn staging_dir(&self) -> PathBuf {
        self.root.join(STAGING_DIR)
    }

    /// A new empty file in the staging folder, open for reading and writing, and for appending with `append`. `what` is
    /// the VFS path it is for.
    pub(super) fn stage(&self, what: &str, append: bool) -> Result<Staged, FsError> {
        let make = || {
            let dir = self.staging_dir();
            std::fs::create_dir_all(&dir)?;
            let mut rand = [0u8; 8];
            getrandom::fill(&mut rand).map_err(io::Error::other)?;
            let path = dir.join(format!("{:016x}", u64::from_ne_bytes(rand)));
            let mut opts = OpenOptions::new();
            opts.read(true).write(true).append(append).create_new(true);
            let file = opts.open(&path)?;
            let staged = Staged {
                file: Arc::new(file),
                path,
                left: false,
            };
            flock(&staged.file, FlockOperation::NonBlockingLockExclusive)?;
            Ok(staged)
        };
        make().map_err(|e: io::Error| FsError::io(what, &e))
    }

    /// Copies all of `from` to the end of `to`, taking the room of each piece ([`Vfs::claim`]). `from` may be a pipe.
    pub(super) fn copy_in(
        &self,
        what: &str,
        mut from: &File,
        mut to: &File,
    ) -> Result<u64, FsError> {
        let io = |e: io::Error| FsError::io(what, &e);
        let mut buf = vec![0u8; PIECE];
        let mut total = 0;
        loop {
            let n = match from.read(&mut buf) {
                Ok(0) => return Ok(total),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(io(e)),
            };
            let _room = self.claim(what, n as u64)?;
            to.write_all(&buf[..n]).map_err(io)?;
            total += n as u64;
        }
    }

    /// `file` if it is a file that can be read by offset, else a copy of its content that has no name. It is at its start.
    pub(super) fn seekable(
        &self,
        what: &str,
        mut file: File,
        stated: u64,
    ) -> Result<File, FsError> {
        let regular = file.metadata().is_ok_and(|m| m.is_file());
        if regular && file.seek(SeekFrom::Start(0)).is_ok() {
            return Ok(file);
        }
        let staged = self.stage(what, false)?;
        // A pipe ends the same way when its provider is done and when it fails.
        if self.copy_in(what, &file, &staged.file)? < stated {
            return Err(FsError::new(
                "unknown",
                format!("{what}: the file ended early"),
            ));
        }
        // The clone shares the position, which the copy left at the end.
        staged
            .rewind()
            .and_then(|()| staged.file.try_clone())
            .map_err(|e| FsError::io(what, &e))
    }

    /// Moves the marked `staged`, the new content of the document `vfs`, to a free name in `/workspace/recovered`, and
    /// gives its VFS path. When that fails, the next start tries again.
    pub(super) fn keep(&self, mut staged: Staged, vfs: &str) -> io::Result<String> {
        let at = self.recover(&staged.path, vfs);
        staged.left = at.is_err();
        at
    }

    /// Moves the file `from` to a name in `/workspace/recovered` like the last one of `vfs`.
    fn recover(&self, from: &Path, vfs: &str) -> io::Result<String> {
        let root = self.mount_root(Mount::Workspace);
        let refused = |e: FsError| io::Error::other(e.message);
        let dir = validated_path(&root, RECOVERED).map_err(refused)?;
        std::fs::create_dir_all(&dir)?;
        let name = vfs_name(vfs);
        let (stem, ext) = match name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() && ext.len() < MAX_EXT => {
                (stem, format!(".{ext}"))
            }
            _ => (name, String::new()),
        };
        for n in 1.. {
            let name = if n == 1 {
                name.to_owned()
            } else {
                let end = format!(" ({n}){ext}");
                let stem = &stem[..stem.floor_char_boundary(MAX_NAME - end.len())];
                format!("{stem}{end}")
            };
            match rename_no_replace(from, &dir.join(&name)) {
                Ok(()) => return Ok(format!("{}/{RECOVERED}/{name}", Mount::Workspace.as_str())),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        unreachable!("some number is free")
    }

    /// Empties the staging folder of what a process that ended left. A marked file is kept ([`Vfs::keep`]).
    pub(super) fn sweep_staging(&self) {
        let Ok(entries) = std::fs::read_dir(self.staging_dir()) else {
            return;
        };
        for path in entries.flatten().map(|e| e.path()) {
            if path.to_string_lossy().ends_with(MARK) {
                // Goes with its file; one without a file has nothing to keep.
                let file = path.to_string_lossy();
                if !Path::new(file.trim_end_matches(MARK)).exists() {
                    let _ = std::fs::remove_file(&path);
                }
                continue;
            }
            let held = File::open(&path)
                .is_ok_and(|f| flock(&f, FlockOperation::NonBlockingLockExclusive).is_err());
            if held {
                continue;
            }
            let mark = mark_of(&path);
            let kept = match std::fs::read_to_string(&mark) {
                Ok(vfs) => self.recover(&path, &vfs).map(|at| Some((vfs, at))),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e),
            };
            match kept {
                Ok(None) => {}
                Ok(Some((vfs, at))) => log::warn!(
                    target: "pidroid::vfs",
                    "replacing {vfs} was cut off; its new content is in {at}"
                ),
                Err(e) => {
                    // Tried again at the next start.
                    log::error!(
                        target: "pidroid::vfs",
                        "cannot keep the content that {} names: {e}",
                        mark.display()
                    );
                    continue;
                }
            }
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(&mark);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[test]
    fn a_job_root_that_no_job_made_is_moved_aside_and_only_then_swept() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("workspace");
        let root = ws.join(".jobs");
        // Made before the root was reserved, beside a folder that already has the name.
        std::fs::create_dir_all(root.join("notes")).unwrap();
        std::fs::write(root.join("notes/a"), "mine").unwrap();
        std::fs::create_dir(ws.join("recovered-jobs")).unwrap();
        sweep_job_root(dir.path());
        assert!(!root.exists());
        assert_eq!(read(&ws.join("recovered-jobs (2)/notes/a")), "mine");
        assert_eq!(
            std::fs::read_dir(ws.join("recovered-jobs"))
                .unwrap()
                .count(),
            0
        );
        // What a job left.
        std::fs::create_dir_all(root.join("1")).unwrap();
        sweep_job_root(dir.path());
        assert!(!root.exists());
        assert!(!ws.join("recovered-jobs (3)").exists());
    }

    #[test]
    fn a_file_or_a_link_at_the_job_root_is_kept() {
        for claimed in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let ws = dir.path().join("workspace");
            std::fs::create_dir_all(&ws).unwrap();
            if claimed {
                sweep_job_root(dir.path());
            }
            std::fs::write(ws.join(".jobs"), "mine").unwrap();
            sweep_job_root(dir.path());
            assert!(!ws.join(".jobs").exists(), "{claimed}");
            assert_eq!(read(&ws.join("recovered-jobs")), "mine");

            let target = dir.path().join("elsewhere");
            std::fs::create_dir(&target).unwrap();
            std::fs::write(target.join("a"), "there").unwrap();
            symlink(&target, ws.join(".jobs")).unwrap();
            sweep_job_root(dir.path());
            assert!(std::fs::symlink_metadata(ws.join(".jobs")).is_err());
            let moved = std::fs::symlink_metadata(ws.join("recovered-jobs (2)")).unwrap();
            assert!(moved.file_type().is_symlink());
            assert_eq!(read(&target.join("a")), "there");
        }
    }
}
