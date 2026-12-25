//! Renaming without replacing what is at the destination.

use std::path::Path;

/// Renames `from` to `to` only if `to` does not exist: `renameat2(RENAME_NOREPLACE)`, atomic,
/// failing [`std::io::ErrorKind::AlreadyExists`] (also for a non-empty target). A file system
/// without that flag (`EINVAL`, `ENOSYS`) fails [`std::io::ErrorKind::Unsupported`]: no
/// replacing rename is tried here: the caller decides what to do then.
pub(crate) fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use rustix::fs::{renameat_with, RenameFlags, CWD};
    use rustix::io::Errno;
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        Err(Errno::EXIST) | Err(Errno::NOTEMPTY) => Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "already exists",
        )),
        Err(Errno::INVAL) | Err(Errno::NOSYS) => Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "the file system cannot rename without replacing",
        )),
        Err(e) => Err(e.into()),
    }
}
