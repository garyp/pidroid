//! Attachments (plan 1d Tasks 11, 11b; share-in is deferred to after v1): files Kotlin staged
//! from the composer's pickers (other apps' `content://` URIs) move into
//! `/inbox/attachments/<conversation id>/<stamp>/<name>`, under a sanitized name (Review Focus
//! 2), and a submission of that conversation names them by VFS path. An attachment belongs to
//! its conversation and is part of backups (owner 2026-11-28, plan 2a Task 0).
//!
//! F3: the source must be a regular file directly inside the staging directory Kotlin copies
//! into (`<no backup>/attachments-staging/`), opened with `O_NOFOLLOW`; a path from Dart or JNI
//! can name nothing else. Kotlin names staging files itself (`File.createTempFile("att", …)`,
//! P0-3: never the provider's display name), which travels only as `name` and is cleaned by
//! [`safe_name`].

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Component, Path, PathBuf};

use time::OffsetDateTime;
use unicode_general_category::{get_general_category, GeneralCategory};

use crate::app::AppError;
use crate::broker::Clock;
use crate::ui::conversation::visible_conversation_id;

/// Longest imported name, in UTF-8 bytes.
pub const MAX_NAME_BYTES: usize = 120;
/// The longest extension, without its dot, that a cut name keeps.
const MAX_KEPT_EXTENSION_BYTES: usize = 20;
/// The staging directory's name inside the app's `noBackupFilesDir`.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub const STAGING_DIR: &str = "attachments-staging";

/// Where an import lands: `/inbox/attachments/<conversation id>/` (picked in the composer). Share-in from other
/// apps (`/inbox/shared/`) is deferred to after v1 by the owner, so it is the only kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportKind {
    Attachments,
}

impl ImportKind {
    pub fn parse(kind: &str) -> Result<Self, AppError> {
        match kind {
            "attachments" => Ok(Self::Attachments),
            _ => Err(AppError::Invalid(format!(
                "attachment kind {:?} is not attachments",
                kind.chars().take(32).collect::<String>()
            ))),
        }
    }

    fn dir(self) -> &'static str {
        match self {
            Self::Attachments => "attachments",
        }
    }
}

/// `name`'s last path segment, made safe for the inbox: NUL, control, format (`Cf`: bidi
/// overrides, zero-width characters) and line/paragraph separators dropped; leading dots
/// dropped (no hidden files, no `.` or `..`); `"file"` when nothing is left. A name over
/// [`MAX_NAME_BYTES`] has its stem cut at a character boundary and marked `…`, keeping an
/// extension of up to [`MAX_KEPT_EXTENSION_BYTES`].
pub(crate) fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let kept: String = last
        .chars()
        .filter(|&c| {
            !matches!(
                get_general_category(c),
                GeneralCategory::Control
                    | GeneralCategory::Format
                    | GeneralCategory::LineSeparator
                    | GeneralCategory::ParagraphSeparator
                    | GeneralCategory::Surrogate
            )
        })
        .collect();
    let kept = kept.trim_start_matches('.');
    if kept.is_empty() {
        return "file".to_string();
    }
    if kept.len() <= MAX_NAME_BYTES {
        return kept.to_string();
    }
    // With the dot.
    let extension = kept
        .rfind('.')
        .map(|at| &kept[at..])
        .filter(|e| e.len() > 1 && e.len() <= MAX_KEPT_EXTENSION_BYTES + 1)
        .unwrap_or("");
    let mut end = MAX_NAME_BYTES - extension.len() - '…'.len_utf8();
    while !kept.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…{extension}", &kept[..end])
}

/// `yyyymmdd-hhmmss-<4 random hex>`, in local time.
fn stamp(clock: &dyn Clock) -> Result<String, AppError> {
    let now = clock.now_ms();
    let secs =
        i64::try_from(now / 1000).unwrap_or(i64::MAX) + i64::from(clock.local_offset_secs(now));
    let t = OffsetDateTime::from_unix_timestamp(secs).unwrap_or(OffsetDateTime::UNIX_EPOCH);
    let mut r = [0u8; 2];
    getrandom::fill(&mut r).map_err(|e| AppError::Invalid(format!("random: {e}")))?;
    Ok(format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}-{:02x}{:02x}",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second(),
        r[0],
        r[1]
    ))
}

fn io_err(what: &str, e: io::Error) -> AppError {
    AppError::Io(format!("{what}: {e}"))
}

/// Opens `src`, which must be a regular file directly inside `staging` (F3), with
/// `O_NOFOLLOW` (a symlink fails to open) and `O_NONBLOCK` (a FIFO never blocks the open).
pub(crate) fn open_staged(staging: &Path, src: &Path) -> Result<(File, fs::Metadata), AppError> {
    let invalid = |why: &str| AppError::Invalid(format!("not a staged file: {why}"));
    let mut comps = src.components();
    let name = match comps.next_back() {
        Some(Component::Normal(n)) => n,
        _ => return Err(invalid("no file name")),
    };
    if comps.as_path() != staging
        || src
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        || name.is_empty()
    {
        return Err(invalid("outside the staging directory"));
    }
    let dir = fs::symlink_metadata(staging).map_err(|_| invalid("no staging directory"))?;
    if !dir.is_dir() {
        return Err(invalid("the staging directory is not a directory"));
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(src)
        .map_err(|_| invalid("cannot be opened (missing, or a link)"))?;
    let meta = file.metadata().map_err(|e| io_err("staged file", e))?;
    if !meta.is_file() {
        return Err(invalid("not a regular file"));
    }
    Ok((file, meta))
}

/// Moves staged `src` (F3: directly inside `staging`) into
/// `<vfs_root>/inbox/<kind>/<conversation>/<stamp>/<safe name>` and returns its VFS path.
/// `conversation` must be a conversation id other than root's ([`AppError::Invalid`]; whether it
/// is listed is checked when it is submitted). Renames when source and target share a
/// filesystem, else copies from the opened source and then deletes it. A staged file whose import
/// fails is deleted; a `src` that is not one (F3) is left alone.
pub(crate) fn import(
    vfs_root: &Path,
    staging: &Path,
    clock: &dyn Clock,
    kind: ImportKind,
    conversation: &str,
    name: &str,
    src: &Path,
) -> Result<String, AppError> {
    let (file, meta) = open_staged(staging, src)?;
    let placed = place(vfs_root, clock, kind, conversation, name, src, file, &meta);
    if placed.is_err() {
        // Nothing else would delete it before the next start.
        let _ = fs::remove_file(src);
    }
    placed
}

/// [`import`] of the opened staged file.
#[allow(clippy::too_many_arguments)]
fn place(
    vfs_root: &Path,
    clock: &dyn Clock,
    kind: ImportKind,
    conversation: &str,
    name: &str,
    src: &Path,
    mut file: File,
    meta: &fs::Metadata,
) -> Result<String, AppError> {
    check_conversation(conversation)?;
    let name = safe_name(name);
    let kind_dir = vfs_root.join("inbox").join(kind.dir()).join(conversation);
    fs::create_dir_all(&kind_dir).map_err(|e| io_err("inbox", e))?;
    // A fresh directory per import, so equal names never meet.
    let (stamp, dir) = loop {
        let s = stamp(clock)?;
        let d = kind_dir.join(&s);
        match fs::create_dir(&d) {
            Ok(()) => break (s, d),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_err("inbox", e)),
        }
    };
    let target = dir.join(&name);
    let placed = match fs::rename(src, &target) {
        // The same file that was checked (a swap after the open would show here).
        Ok(()) => match fs::symlink_metadata(&target) {
            Ok(m) if m.is_file() && m.dev() == meta.dev() && m.ino() == meta.ino() => Ok(()),
            _ => {
                let _ = fs::remove_file(&target);
                Err(AppError::Invalid(
                    "not a staged file: it changed while it was imported".into(),
                ))
            }
        },
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            copy_then_delete(&mut file, src, &target)
        }
        Err(e) => Err(io_err("import", e)),
    };
    if let Err(e) = placed {
        let _ = fs::remove_dir(&dir);
        return Err(e);
    }
    Ok(format!(
        "/inbox/{}/{conversation}/{stamp}/{name}",
        kind.dir()
    ))
}

fn copy_then_delete(file: &mut File, src: &Path, target: &PathBuf) -> Result<(), AppError> {
    let res = (|| -> io::Result<()> {
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(target)?;
        io::copy(file, &mut out)?;
        out.sync_all()
    })();
    match res {
        Ok(()) => {
            let _ = fs::remove_file(src);
            Ok(())
        }
        Err(e) => {
            let _ = fs::remove_file(target);
            Err(io_err("import", e))
        }
    }
}

/// [`AppError::Invalid`] unless `id` is a conversation id other than root's (hidden: it takes no
/// submissions).
fn check_conversation(id: &str) -> Result<(), AppError> {
    if visible_conversation_id(id) {
        Ok(())
    } else {
        Err(AppError::Invalid(format!(
            "{:?} is not a conversation",
            id.chars().take(64).collect::<String>()
        )))
    }
}

/// Checks the attachments of a submission to `conversation`: each
/// `/inbox/attachments/<conversation>/<stamp>/<name>` (that conversation's own directory)
/// naming an existing regular file (not a link) under `vfs_root`.
pub(crate) fn check_attachments(
    vfs_root: &Path,
    conversation: &str,
    paths: &[String],
) -> Result<(), AppError> {
    for p in paths {
        let shown = p.chars().take(200).collect::<String>();
        let bad = || AppError::Invalid(format!("{shown:?} is not an attachment in /inbox"));
        let segs: Vec<&str> = p.split('/').collect();
        let ok_shape = segs.len() == 6
            && segs[0].is_empty()
            && segs[1] == "inbox"
            && segs[2] == "attachments"
            && segs[3] == conversation
            && segs[4..]
                .iter()
                .all(|s| !s.is_empty() && *s != "." && *s != ".." && !s.contains(['\0', '\\']));
        if !ok_shape {
            return Err(bad());
        }
        let on_disk = vfs_root.join(&p[1..]);
        match fs::symlink_metadata(&on_disk) {
            Ok(m) if m.is_file() => {}
            _ => {
                return Err(AppError::Invalid(format!(
                    "{shown:?} does not exist (or is not a file)"
                )))
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_names() {
        assert_eq!(safe_name("../../policy/policy.db"), "policy.db");
        assert_eq!(safe_name("a\u{202E}gpj.exe"), "agpj.exe");
        assert_eq!(safe_name(""), "file");
        assert_eq!(safe_name(".hidden"), "hidden");
        assert_eq!(safe_name(".."), "file");
        assert_eq!(safe_name("dir\\x.txt"), "x.txt");
        assert_eq!(safe_name("a\0b\nc\u{2028}d"), "abcd");
        // A long name keeps its extension, and says it was cut.
        let emoji = "😀".repeat(75); // 300 bytes
        assert_eq!(safe_name(&emoji), format!("{}…", "😀".repeat(29)));
        let long = "é".repeat(100);
        assert_eq!(
            safe_name(&format!("{long}.pdf")),
            format!("{}….pdf", "é".repeat(56))
        );
        assert_eq!(safe_name(&format!("{long}.pdf")).len(), 119);
        let twenty = "y".repeat(20);
        assert!(safe_name(&format!("{long}.{twenty}")).ends_with(&format!("….{twenty}")));
        // A longer "extension" is part of the name.
        let cut = safe_name(&format!("{long}.{twenty}z"));
        assert!(cut.ends_with('…') && cut.len() <= 120, "{cut}");
        assert_eq!(safe_name(&"x".repeat(120)), "x".repeat(120));
    }

    #[test]
    fn attachment_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for c in ["7", "8"] {
            fs::create_dir_all(root.join(format!("inbox/attachments/{c}/s1"))).unwrap();
            fs::write(root.join(format!("inbox/attachments/{c}/s1/a.txt")), "x").unwrap();
        }
        fs::create_dir_all(root.join("inbox/attachments/s1")).unwrap();
        fs::write(root.join("inbox/attachments/s1/a.txt"), "x").unwrap();
        let good = "/inbox/attachments/7/s1/a.txt";
        assert!(check_attachments(root, "7", &[good.into()]).is_ok());
        for bad in [
            "/files/x",
            "/inbox/../files/x",
            "/inbox/attachments/7/s1/../s1/a.txt",
            "/inbox/attachments/7/s1/missing",
            "/inbox/attachments/7/s1",
            "inbox/attachments/7/s1/a.txt",
            "/inbox/other/7/s1/a.txt",
            // Another conversation's, and the layout without a conversation directory.
            "/inbox/attachments/8/s1/a.txt",
            "/inbox/attachments/s1/a.txt",
        ] {
            assert!(
                matches!(
                    check_attachments(root, "7", &[bad.into()]),
                    Err(AppError::Invalid(_))
                ),
                "{bad}"
            );
        }
        let many = vec![good.to_string(); 200];
        assert!(check_attachments(root, "7", &many).is_ok());
    }
}
