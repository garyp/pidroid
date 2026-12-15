//! VFS path rules (Global Constraints, "VFS"): absolute, `/`-separated, no NUL, `..` resolved
//! lexically without climbing above `/`, segments of at most 255 bytes and paths of at most
//! 4,096, names byte-exact. Any symlink met on disk is refused.

use std::path::{Path, PathBuf};

use super::FsError;
use crate::broker::capability::Mount;

/// Longest path, in bytes (before normalization).
const MAX_PATH_BYTES: usize = 4096;
/// Longest segment, in bytes.
const MAX_SEGMENT_BYTES: usize = 255;

/// The mounts with a directory under `<data>/vfs`. `/shared` is served by a
/// [`SharedFs`](super::SharedFs) provider instead.
pub(crate) const DISK_MOUNTS: [Mount; 5] = [
    Mount::Files,
    Mount::Inbox,
    Mount::Workspace,
    Mount::Extensions,
    Mount::Resources,
];

/// Resolves `vfs_path` lexically into its normalized form (`/` for the root).
pub(crate) fn normalize_lexical(vfs_path: &str) -> Result<String, FsError> {
    let invalid = |why: &str| Err(FsError::invalid(format!("{why}: {vfs_path:?}")));
    if !vfs_path.starts_with('/') {
        return invalid("path must be absolute");
    }
    if vfs_path.contains('\0') {
        return invalid("path contains NUL");
    }
    if vfs_path.len() > MAX_PATH_BYTES {
        return invalid("path is longer than 4096 bytes");
    }
    resolve_dots(
        vfs_path,
        |seg| {
            if seg.len() > MAX_SEGMENT_BYTES {
                return Err(FsError::invalid(format!(
                    "path segment is longer than 255 bytes: {vfs_path:?}"
                )));
            }
            Ok(())
        },
        || FsError::invalid(format!("path climbs above /: {vfs_path:?}")),
    )
}

/// The lexical core of the path rules, shared with fs capability requests
/// ([`crate::broker::capability`]): drops empty and `.` segments, resolves `..`, and joins the
/// rest under `/`. Each kept segment must pass `check`, in order; a `..` with nothing left to
/// remove fails with `climb()`.
pub(crate) fn resolve_dots<E>(
    path: &str,
    mut check: impl FnMut(&str) -> Result<(), E>,
    climb: impl FnOnce() -> E,
) -> Result<String, E> {
    let mut parts: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(climb());
                }
            }
            seg => {
                check(seg)?;
                parts.push(seg);
            }
        }
    }
    Ok(format!("/{}", parts.join("/")))
}

/// Whether `seg` can be one VFS path segment: not empty, `.` or `..`, at most 255 bytes,
/// without `/`, NUL or a [card-unsafe](crate::broker::capability::card_unsafe) character
/// (control, Unicode format (Cf), line or paragraph separator), which no fs capability
/// request would accept.
pub(crate) fn valid_segment(seg: &str) -> bool {
    !matches!(seg, "" | "." | "..")
        && seg.len() <= MAX_SEGMENT_BYTES
        && !seg.contains(['/', '\0'])
        && !seg.chars().any(crate::broker::capability::card_unsafe)
}

/// The mount and normalized VFS path of `vfs_path`. The root itself and anything outside the
/// mounts are `invalid`.
pub(crate) fn normalize(vfs_path: &str) -> Result<(Mount, String), FsError> {
    let path = normalize_lexical(vfs_path)?;
    let first = path[1..].split('/').next().unwrap_or_default();
    DISK_MOUNTS
        .into_iter()
        .chain([Mount::Shared])
        .find(|m| &m.as_str()[1..] == first)
        .map(|m| (m, path.clone()))
        .ok_or_else(|| FsError::invalid(format!("not inside a mount: {vfs_path:?}")))
}

/// `folder` normalized, when it may be a conversation's folder (its agent `cwd`): at or under
/// `/workspace` or `/files`, or at or under a `/shared/<tree>`, with no control characters. Else
/// the reason, for the user.
/// Whether it exists is the runtime's check.
pub fn check_folder(folder: &str) -> Result<String, String> {
    let refused = || format!("{folder:?} is not a folder in /workspace, /files or a shared folder");
    if folder.chars().any(crate::broker::capability::card_unsafe) {
        return Err(refused());
    }
    let (mount, path) = normalize(folder).map_err(|_| refused())?;
    match mount {
        Mount::Workspace | Mount::Files => Ok(path),
        Mount::Shared if path.len() > "/shared/".len() => Ok(path),
        _ => Err(refused()),
    }
}

/// The on-disk path of `rel` (a path relative to the mount, `/`-separated) under `mount_root`.
/// Refuses NUL and `..` (`invalid`), and any symlink on disk along the way, the mount root and
/// the final component included (`permission_denied`). Components past the first missing one
/// are not checked: they do not exist.
pub(crate) fn validated_path(mount_root: &Path, rel: &str) -> Result<PathBuf, FsError> {
    if rel.contains('\0') {
        return Err(FsError::invalid(format!("path contains NUL: {rel:?}")));
    }
    let mut p = mount_root.to_path_buf();
    // `Some` while every component so far exists, so the next one may too.
    let mut checking = no_symlink(&p, rel)?;
    for seg in rel.split('/') {
        match seg {
            "" | "." => continue,
            ".." => return Err(FsError::invalid(format!("path climbs out: {rel:?}"))),
            seg => p.push(seg),
        }
        if checking {
            checking = no_symlink(&p, rel)?;
        }
    }
    Ok(p)
}

/// Whether `p` exists (not followed); `permission_denied` if it is a symlink.
fn no_symlink(p: &Path, rel: &str) -> Result<bool, FsError> {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.file_type().is_symlink() => Err(FsError::permission_denied(format!(
            "symbolic links are refused: {rel:?}"
        ))),
        Ok(_) => Ok(true),
        // Missing, or a file in the middle of the path: the operation reports it.
        Err(_) => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn conversation_folders() {
        for (given, want) in [
            ("/workspace", "/workspace"),
            ("/workspace/a", "/workspace/a"),
            ("/files", "/files"),
            ("/files/repos/x/", "/files/repos/x"),
            ("/files/a/../b", "/files/b"),
            ("/shared/t", "/shared/t"),
            ("/shared/t/a", "/shared/t/a"),
        ] {
            assert_eq!(check_folder(given).as_deref(), Ok(want), "{given}");
        }
        for bad in [
            "/",
            "/shared",
            "/shared/",
            "/inbox/a",
            "/extensions",
            "/resources/x",
            "relative",
            "/files/../..",
            "/files/a\u{7}b",
            "/files/../inbox",
        ] {
            assert!(check_folder(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn normalize_rules() {
        let ok = |p: &str| normalize(p).unwrap().1;
        assert_eq!(ok("/files//a/"), "/files/a");
        assert_eq!(ok("/workspace/./a/../b"), "/workspace/b");
        assert_eq!(normalize("/workspace").unwrap().0, Mount::Workspace);
        assert_eq!(
            normalize("/shared/t/../../files/x").unwrap(),
            (Mount::Files, "/files/x".to_string())
        );
        assert_eq!(normalize("/shared/t/%2e%2e").unwrap().1, "/shared/t/%2e%2e");
        for bad in [
            "/files/../policy",
            "/../x",
            "/",
            "a",
            "",
            "/files/\0",
            "/filesx/a",
        ] {
            assert_eq!(normalize(bad).unwrap_err().code, "invalid", "{bad:?}");
        }
        assert_eq!(normalize_lexical("/").unwrap(), "/");
        assert!(normalize(&format!("/files/{}", "a".repeat(255))).is_ok());
        assert!(normalize(&format!("/files/{}", "a".repeat(256))).is_err());
    }

    #[test]
    fn valid_segment_rules() {
        for ok in ["a", "%2e%2e", "\u{e9}t\u{e9}", "...", &"a".repeat(255)] {
            assert!(valid_segment(ok), "{ok:?}");
        }
        for bad in [
            "",
            ".",
            "..",
            "a/b",
            "a\0b",
            "a\u{202e}b",
            "a\u{200b}",
            "a\nb",
            &"a".repeat(256),
        ] {
            assert!(!valid_segment(bad), "{bad:?}");
        }
    }

    #[test]
    fn validated_path_refuses_symlinks_and_dotdot() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("files");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(root.join("d")).unwrap();
        std::os::unix::fs::symlink("/etc", root.join("out")).unwrap();
        assert_eq!(validated_path(&root, "d/x").unwrap(), root.join("d/x"));
        assert_eq!(validated_path(&root, "").unwrap(), root);
        for (rel, code) in [
            ("out", "permission_denied"),
            ("out/passwd", "permission_denied"),
            ("../x", "invalid"),
            ("d/../../x", "invalid"),
            ("a\0b", "invalid"),
        ] {
            assert_eq!(
                validated_path(&root, rel).unwrap_err().code,
                code,
                "{rel:?}"
            );
        }
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&root, &link).unwrap();
        assert_eq!(
            validated_path(&link, "d").unwrap_err().code,
            "permission_denied"
        );
    }

    proptest! {
        #[test]
        fn prop_resolve_stays_in_mount(
            segs in proptest::collection::vec(
                proptest::sample::select(vec!["a", "..", ".", "", "\u{e9}", "x/y"]),
                0..8,
            )
        ) {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("workspace");
            std::fs::create_dir(&root).unwrap();
            let rel = segs.join("/");
            if let Ok(p) = validated_path(&root, &rel) {
                // Lexically and after resolving what exists on disk.
                prop_assert!(p.starts_with(&root), "{rel:?} -> {p:?}");
                let mut existing = p.as_path();
                while !existing.exists() {
                    existing = existing.parent().unwrap();
                }
                prop_assert!(
                    existing.canonicalize().unwrap().starts_with(root.canonicalize().unwrap()),
                    "{rel:?} -> {p:?}"
                );
            }
        }
    }
}
