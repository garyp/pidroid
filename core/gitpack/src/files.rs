//! A job's files: temporary files that never outlive it, and the check that storage stays free.

use std::cell::Cell;
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use rustix::fs::OFlags;

use crate::{Error, Limits, Result, Watch};

/// Free space is looked up once for this many bytes written.
const STEP: u64 = 8 << 20;

/// The named temporary files that jobs in this process own. Creating, sweeping and removing them hold the lock, so a
/// sweep never takes a file of a running job.
static OWNED: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);

fn owned() -> MutexGuard<'static, HashSet<PathBuf>> {
    OWNED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One call into this crate: its limits, its watcher and the folder its temporary files go in.
pub(crate) struct Job<'a> {
    dir: PathBuf,
    pub limits: Limits,
    pub watch: &'a dyn Watch,
    unchecked: Cell<u64>,
}

impl<'a> Job<'a> {
    pub fn new(dir: &Path, limits: Limits, watch: &'a dyn Watch) -> Self {
        // One spelling of the folder, so that `OWNED` compares.
        let dir = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_owned());
        Job {
            dir,
            limits,
            watch,
            unchecked: Cell::new(0),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn check(&self) -> Result<()> {
        if self.watch.stopped() {
            Err(Error::Stopped)
        } else {
            Ok(())
        }
    }

    /// Fails unless the reserve stays free after another [`STEP`] is written.
    pub fn check_space(&self) -> Result<()> {
        self.unchecked.set(0);
        let free = self.watch.free_space(&self.dir)?;
        if free < self.limits.reserve.saturating_add(STEP) {
            return Err(Error::Full { needed: None, free });
        }
        Ok(())
    }

    /// Counts `n` bytes that are about to be written.
    pub fn writing(&self, n: usize) -> Result<()> {
        let sum = self.unchecked.get() + n as u64;
        self.unchecked.set(sum);
        if sum >= STEP {
            self.check_space()?;
        }
        Ok(())
    }

    /// The job's result, with the free space filled in when a write found the storage full.
    pub fn finish<T>(&self, result: Result<T>) -> Result<T> {
        result.map_err(|e| match e {
            Error::Full { needed, free: 0 } => Error::Full {
                needed,
                free: self.watch.free_space(&self.dir).unwrap_or(0),
            },
            e => e,
        })
    }

    /// A file with no name, which is gone when it is closed.
    pub fn scratch(&self) -> Result<File> {
        let mut owned = owned();
        let (path, file) = create(&self.dir, "scratch", &mut owned)?;
        owned.remove(&path);
        fs::remove_file(&path)?;
        Ok(file)
    }

    pub fn temp(&self, what: &str) -> Result<Temp> {
        let (path, file) = create(&self.dir, what, &mut owned())?;
        Ok(Temp { path, file })
    }

    /// Removes the temporary files of a process that was killed. One that cannot be removed only takes up space.
    pub fn sweep(&self) -> Result<()> {
        let owned = owned();
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_name().as_encoded_bytes().starts_with(b"tmp_") && !owned.contains(&path) {
                let _ = fs::remove_file(&path);
            }
        }
        Ok(())
    }
}

fn create(dir: &Path, what: &str, owned: &mut HashSet<PathBuf>) -> io::Result<(PathBuf, File)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("tmp_{what}_{}_{n}", std::process::id()));
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => {
                owned.insert(path.clone());
                return Ok((path, file));
            }
            // Left by a killed process that had the same id.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

/// A temporary file with a name. It is removed when dropped, unless it was kept.
pub(crate) struct Temp {
    path: PathBuf,
    pub file: File,
}

impl Temp {
    /// Gives the file its final name, replacing what has it.
    pub fn keep(&self, to: &Path) -> Result<()> {
        // Then nothing is left at the path for the drop to remove.
        Ok(fs::rename(&self.path, to)?)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let mut owned = owned();
        let _ = fs::remove_file(&self.path);
        owned.remove(&self.path);
    }
}

/// Opens a regular file to read. A link is refused, so a name in the user's folder reaches nothing outside it; a pipe
/// is refused without waiting for its writer.
pub(crate) fn open_plain(path: &Path) -> io::Result<File> {
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok(file)
}

/// Refuses a folder that is a link: the names in it would be somewhere else.
pub(crate) fn no_link(dir: &Path) -> Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(m) if m.is_symlink() => Err(Error::Bad(
            "a folder of the repository's objects is a symbolic link",
        )),
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}
