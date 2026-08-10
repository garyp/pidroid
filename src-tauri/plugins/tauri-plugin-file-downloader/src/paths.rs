//! Path validation shared by every `tauri-plugin-file-downloader` command
//! that accepts a caller-supplied path.
//!
//! Both callers are reachable from WebView JavaScript (the guest-js bindings
//! are invoked from the UI *and*, via `worker-tauri-proxy.ts`, from inside the
//! agent worker), so every path argument is untrusted input:
//!
//! * `start_download`'s `relativePath` is joined onto the platform downloads
//!   root by the Android side (`DownloaderPlugin.kt`'s
//!   `File(root, args.relativePath)`) and used as a `DownloadManager`
//!   destination. Unvalidated, `../../..`-style input writes anywhere the app
//!   can write. → [`validate_relative_path`]
//!
//! * `sha256`'s `absolutePath` was originally hashed as given, which made the
//!   command a general-purpose "does this path exist, and what is its
//!   content-hash" oracle for any file the app process can read — a way
//!   around the fs sandbox that `docs/architecture/security.md` describes
//!   (Rust-side enforcement in `fs_bridge.rs`) for every *other* file-reading
//!   path in the app. The command's job is verifying downloaded artifacts, so
//!   it is now constrained to the downloads root. → [`ensure_within_root`]
//!
//! Checks are on path COMPONENTS, never substrings: `..foo` and `foo..bar`
//! are perfectly legal file names, and a substring test for ".." would reject
//! them while a naive `starts_with` string test would accept
//! `/root/../rooted-elsewhere`.

use std::path::{Component, Path, PathBuf};

/// Filename suffix marking a caller's STAGING artifact — the destination an
/// "update available" re-download writes to while the file it will replace
/// stays in place and stays usable.
///
/// MIRRORED IN TYPESCRIPT as `STAGED_UPDATE_SUFFIX` in
/// `src/local-llm/catalog.ts`, which is what COMPOSES the staging
/// `relativePath` passed to `start_download`. The two must agree; they cannot
/// share a definition across the language boundary, so each carries a pointer
/// to the other. A mismatch fails loudly and harmlessly — [`staged_final_path`]
/// rejects any path that does not end in this suffix, so nothing is moved.
///
/// Note this is a DIFFERENT suffix from `DownloaderPlugin.kt`'s `TEMP_SUFFIX`,
/// and the two nest: a staged update's DownloadManager destination is
/// `…/model.gguf` + this suffix + `TEMP_SUFFIX`, and the Kotlin side's own
/// atomic move drops only its own suffix. That leaves a fully-downloaded, not
/// yet verified file at the staging path — exactly what
/// `promote_staged_file` then hashes and promotes.
pub const STAGED_UPDATE_SUFFIX: &str = ".pidroid-update-staged";

/// Derives the promotion destination for a staging path: the same path with
/// [`STAGED_UPDATE_SUFFIX`] removed.
///
/// The destination is DERIVED, never accepted from the caller. `promote_staged_file`
/// is a "replace one file with another" primitive reachable from WebView
/// JavaScript, and a two-argument (from, to) shape would let any caller move an
/// arbitrary in-root file over any other in-root file. Deriving the target from
/// the source constrains every possible promotion to "this staging file becomes
/// the artifact it is staging for, in the same directory" — which is also what
/// makes the rename atomic (`rename(2)` is only atomic within one filesystem,
/// and a same-directory rename cannot cross one).
///
/// Rejects a path that does not end in the suffix (nothing to promote), and a
/// path whose stripped form names no file: empty, a trailing separator, or a
/// final component of `.`/`..`.
///
/// The `.`/`..` cases are reachable — `/downloads/..pidroid-update-staged`
/// strips to `/downloads/.`, and a triple-dot variant to `/downloads/..` —
/// because `..` is a legal prefix of a real filename and `validate_relative_path`
/// only rejects a `..` COMPONENT, not a name that starts with one. Neither is a
/// hazard on its own (`rename(2)` onto a directory fails `EISDIR`, and onto `.`
/// fails `EBUSY`), so this is about failing at the right layer with the right
/// message rather than surfacing an errno from a promotion that was never
/// coherent. Fix round 1, review Minor.
pub fn staged_final_path(staged_path: &str) -> Result<PathBuf, String> {
    let Some(final_path) = staged_path.strip_suffix(STAGED_UPDATE_SUFFIX) else {
        return Err(format!(
            "invalid staged path {staged_path:?}: must end with {STAGED_UPDATE_SUFFIX:?}"
        ));
    };
    // On the RAW final segment, not `Path::components()`: `Components`
    // normalizes an interior "." away entirely, so `Path::new("/downloads/.")`
    // ends in `Normal("downloads")` and a component-based check silently
    // misses the very case this guard exists for.
    let last_segment = final_path.rsplit('/').next().unwrap_or("");
    let names_a_file = !last_segment.is_empty() && last_segment != "." && last_segment != "..";
    if !names_a_file {
        return Err(format!(
            "invalid staged path {staged_path:?}: nothing left after removing {STAGED_UPDATE_SUFFIX:?}"
        ));
    }
    Ok(PathBuf::from(final_path))
}

/// Validates a caller-supplied path that will be joined onto the platform
/// downloads root.
///
/// Rejects:
/// * the empty string (nothing sensible to join),
/// * absolute paths (`/etc/passwd`, or a Windows prefix/root on desktop) —
///   `Path::join` *replaces* the base entirely when given an absolute path, so
///   an absolute `relativePath` escapes the root even without any `..`,
/// * any `..` component, at any depth (`../x`, `a/../../x`, `a/..`),
/// * embedded NUL bytes (rejected by the OS anyway, but with a far worse
///   error message than this one).
///
/// Accepts ordinary nested paths — `models/qwen3-0.6b/model.litertlm`, which
/// is exactly the shape `src/local-llm/catalog.ts`'s `modelRelativePath()`
/// produces — including harmless `.` components.
pub fn validate_relative_path(relative_path: &str) -> Result<(), String> {
    if relative_path.is_empty() {
        return Err("invalid relativePath: must not be empty".into());
    }
    if relative_path.contains('\0') {
        return Err("invalid relativePath: must not contain NUL bytes".into());
    }
    // Backslash is a path separator on Windows only, so `Components` would
    // treat "..\\.." as a single ordinary file name on Linux/Android and let
    // it through. The downloads root never legitimately contains a backslash
    // in a path segment, so rejecting it outright keeps this check
    // platform-independent instead of platform-dependent.
    if relative_path.contains('\\') {
        return Err("invalid relativePath: must not contain backslashes".into());
    }

    for component in Path::new(relative_path).components() {
        match component {
            Component::ParentDir => {
                return Err(format!(
                    "invalid relativePath {relative_path:?}: must not contain a \"..\" component"
                ));
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "invalid relativePath {relative_path:?}: must be relative, not absolute"
                ));
            }
            Component::CurDir | Component::Normal(_) => {}
        }
    }

    Ok(())
}

/// Constrains a caller-supplied ABSOLUTE path to `root`, returning the path to
/// operate on.
///
/// Two layers, in order:
///
/// 1. **Lexical** (always applied): the path must be absolute, must contain no
///    `..` component, and must be `root` or below it by whole-component
///    comparison (`Path::starts_with`, so `/downloads-elsewhere` does *not*
///    count as inside `/downloads`).
///
/// 2. **Symlink resolution** (applied only when *both* paths canonicalize):
///    a symlink planted inside the root pointing outside it would satisfy the
///    lexical check, so when `canonicalize` succeeds for both the root and the
///    candidate, the canonical candidate must also be inside the canonical
///    root. This is best-effort by design: `canonicalize` needs every
///    component to exist and be traversable, and on Android the external-files
///    downloads root lives behind a FUSE mount whose resolvability this crate
///    cannot assume. A canonicalization failure therefore falls back to the
///    layer-1 result rather than failing the command, so a hardening measure
///    can never turn a legitimate hash of a real downloaded file into an
///    error.
pub fn ensure_within_root(root: &str, absolute_path: &str) -> Result<PathBuf, String> {
    if absolute_path.contains('\0') {
        return Err("invalid path: must not contain NUL bytes".into());
    }

    let root_path = Path::new(root);
    let candidate = Path::new(absolute_path);

    if !candidate.is_absolute() {
        return Err(format!("invalid path {absolute_path:?}: must be absolute"));
    }
    if candidate.components().any(|c| c == Component::ParentDir) {
        return Err(format!(
            "invalid path {absolute_path:?}: must not contain a \"..\" component"
        ));
    }
    if !candidate.starts_with(root_path) {
        return Err(format!(
            "path {absolute_path:?} is outside the downloads root {root:?}"
        ));
    }

    if let (Ok(canonical_root), Ok(canonical_candidate)) =
        (root_path.canonicalize(), candidate.canonicalize())
    {
        if !canonical_candidate.starts_with(&canonical_root) {
            return Err(format!(
                "path {absolute_path:?} resolves outside the downloads root {root:?}"
            ));
        }
    }

    Ok(candidate.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---------------------------------------------------------------
    // validate_relative_path
    // ---------------------------------------------------------------

    #[test]
    fn accepts_a_legit_nested_relative_path() {
        // The exact shape src/local-llm/catalog.ts's modelRelativePath() emits.
        assert!(validate_relative_path("models/qwen3-0.6b/model.litertlm").is_ok());
        assert!(validate_relative_path("file.bin").is_ok());
        assert!(validate_relative_path("./nested/file.bin").is_ok());
        // ".." as a SUBSTRING of a legal file name must not be rejected.
        assert!(validate_relative_path("..leading-dots.bin").is_ok());
        assert!(validate_relative_path("weird..name/f..b").is_ok());
    }

    #[test]
    fn rejects_parent_dir_traversal_at_any_depth() {
        for path in [
            "../escaped.bin",
            "../../../../etc/passwd",
            "models/../../escaped.bin",
            "models/..",
            "a/b/../../../c",
        ] {
            let err = validate_relative_path(path).expect_err(path);
            assert!(err.contains(".."), "unexpected error for {path:?}: {err}");
        }
    }

    #[test]
    fn rejects_absolute_paths() {
        for path in ["/etc/passwd", "/data/data/app.pidroid/files/secret"] {
            let err = validate_relative_path(path).expect_err(path);
            assert!(
                err.contains("must be relative"),
                "unexpected error for {path:?}: {err}"
            );
        }
    }

    #[test]
    fn rejects_empty_nul_and_backslash() {
        assert!(validate_relative_path("").is_err());
        assert!(validate_relative_path("a\0b").is_err());
        // Would be a single ordinary file name on Linux/Android, a traversal
        // on Windows — rejected on every platform for consistency.
        assert!(validate_relative_path("..\\..\\escaped.bin").is_err());
    }

    // ---------------------------------------------------------------
    // ensure_within_root
    // ---------------------------------------------------------------

    #[test]
    fn accepts_paths_inside_the_root() {
        let root = "/data/user/0/app.pidroid/files/downloads";
        assert!(ensure_within_root(root, &format!("{root}/models/a/model.litertlm")).is_ok());
        assert!(ensure_within_root(root, &format!("{root}/f.bin")).is_ok());
        // The root itself is "inside" — reading it just fails later at open().
        assert!(ensure_within_root(root, root).is_ok());
    }

    #[test]
    fn rejects_paths_outside_the_root() {
        let root = "/data/user/0/app.pidroid/files/downloads";
        for path in [
            "/etc/passwd",
            "/data/user/0/app.pidroid/files/stronghold.bin",
            // Whole-component comparison: a sibling directory that merely
            // shares a string prefix with the root is NOT inside it.
            "/data/user/0/app.pidroid/files/downloads-elsewhere/f.bin",
        ] {
            let err = ensure_within_root(root, path).expect_err(path);
            assert!(
                err.contains("outside the downloads root"),
                "unexpected error for {path:?}: {err}"
            );
        }
    }

    #[test]
    fn rejects_traversal_out_of_the_root_and_relative_input() {
        let root = "/data/user/0/app.pidroid/files/downloads";
        let err = ensure_within_root(root, &format!("{root}/../stronghold.bin")).expect_err("traversal");
        assert!(err.contains(".."), "unexpected error: {err}");

        let err = ensure_within_root(root, "models/f.bin").expect_err("relative");
        assert!(err.contains("must be absolute"), "unexpected error: {err}");
    }

    #[test]
    fn rejects_a_symlink_planted_inside_the_root_that_points_outside() {
        // Layer 2. Skipped on platforms/filesystems where the symlink can't be
        // created; on Linux CI it exercises the canonicalize() branch.
        let base = std::env::temp_dir().join("pidroid-downloader-symlink-test");
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("downloads");
        std::fs::create_dir_all(&root).unwrap();
        let secret = base.join("secret.txt");
        std::fs::write(&secret, b"secret").unwrap();

        let link = root.join("escape.txt");
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&secret, &link).is_ok();
        #[cfg(not(unix))]
        let linked = false;

        if linked {
            let err = ensure_within_root(root.to_str().unwrap(), link.to_str().unwrap())
                .expect_err("symlink escape must be rejected");
            assert!(
                err.contains("resolves outside the downloads root"),
                "unexpected error: {err}"
            );
        }

        // A real file inside the root still passes with canonicalization on.
        let real = root.join("real.bin");
        std::fs::write(&real, b"ok").unwrap();
        assert!(ensure_within_root(root.to_str().unwrap(), real.to_str().unwrap()).is_ok());

        let _ = std::fs::remove_dir_all(&base);
    }

    // ---------------------------------------------------------------
    // staged_final_path
    // ---------------------------------------------------------------

    #[test]
    fn derives_the_artifact_path_by_stripping_the_staging_suffix() {
        // The exact shape src/local-llm/catalog.ts's stagedUpdateRelativePath()
        // produces, joined onto a downloads root.
        let staged = "/downloads/models/qwen3.5-0.8b/portable/model.gguf.pidroid-update-staged";
        assert_eq!(
            staged_final_path(staged).unwrap(),
            PathBuf::from("/downloads/models/qwen3.5-0.8b/portable/model.gguf")
        );
    }

    #[test]
    fn rejects_a_path_that_is_not_a_staging_path() {
        // Without this the command would degenerate into "move any in-root
        // file over any other in-root file" — see staged_final_path's doc
        // comment for why the destination is derived, never passed in.
        for path in [
            "/downloads/models/a/portable/model.gguf",
            "/downloads/models/a/portable/model.gguf.pidroid-download-tmp",
            "/downloads/models/a/portable/model.gguf.pidroid-update-staged.bak",
        ] {
            let err = staged_final_path(path).expect_err(path);
            assert!(
                err.contains("must end with"),
                "unexpected error for {path:?}: {err}"
            );
        }
    }

    #[test]
    fn rejects_a_staging_path_with_nothing_left_to_promote_onto() {
        for path in [
            ".pidroid-update-staged",
            "/downloads/models/a/portable/.pidroid-update-staged",
            // Stripping leaves a "." or ".." final component — a directory, not
            // a file to promote onto. Reachable because ".." is a legal prefix
            // of a real filename, so nothing upstream rejects these.
            "/downloads/..pidroid-update-staged",
            "/downloads/...pidroid-update-staged",
            "..pidroid-update-staged",
        ] {
            let err = staged_final_path(path).expect_err(path);
            assert!(
                err.contains("nothing left"),
                "unexpected error for {path:?}: {err}"
            );
        }
    }

    #[test]
    fn still_accepts_a_filename_that_merely_starts_with_dots() {
        // The guard above is about the STRIPPED form being "."/"..", not about
        // leading dots — a real (if odd) filename must still promote.
        assert_eq!(
            staged_final_path("/downloads/..hidden.gguf.pidroid-update-staged").unwrap(),
            PathBuf::from("/downloads/..hidden.gguf")
        );
    }
}
