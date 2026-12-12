//! The base: PiDroid's JS as source (`runtime-js/src`, `build-config.json` and the npm files the
//! build reads), packed by `build.rs` from `runtime-js/dist/base` and embedded in the APK.
//! [`install_base`] unpacks it into `<data>/js/base/` like [`crate::resources`] does its tree
//! (one archive, a `.sha256` stamp, a swap); the build on the phone reads it back as a
//! [`pidroid_bundle::Tree`].
//!
//! `<data>/js/version` holds [`JS_DATA_VERSION`]. Pre-release there is no migration (`CLAUDE.md`):
//! [`open_js_dir`] refuses another version.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The packed base (gzip tar, `manifest.json` at its root), as `build.rs` wrote it.
pub static BASE_TGZ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/base.tar.gz"));

/// The SHA-256 of [`BASE_TGZ`] (lowercase hex), computed by `build.rs`.
pub const BASE_SHA256: &str = env!("PIDROID_BASE_SHA256");

/// The version of the layout under `<data>/js/`, stored in `<data>/js/version`. Bump it when that
/// layout changes; [`open_js_dir`] then refuses the older data.
pub const JS_DATA_VERSION: u32 = 1;

/// `manifest.json` inside the archive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaseManifest {
    /// Every file of the base but this manifest: path to SHA-256 (lowercase hex).
    pub files: BTreeMap<String, String>,
    /// The commit the APK was built from (`ui::debug_info::GIT_COMMIT`).
    pub build_commit: String,
    /// `pidroid_runtime::bundle::INTERFACE_VERSION` at build time.
    pub interface_version: u32,
    /// `pidroid_bundle::ROLLDOWN_VERSION`.
    pub rolldown: String,
    /// The pinned rquickjs version.
    pub quickjs: String,
}

/// The installed base.
#[derive(Clone, Debug)]
pub struct BaseTree {
    /// `<data>/js/base`.
    pub dir: PathBuf,
    pub manifest: BaseManifest,
}

impl BaseTree {
    /// Reads the installed files as a build input.
    pub fn load_tree(&self) -> io::Result<pidroid_bundle::Tree> {
        // Only the closure is installed, so no filter: `src`, `node_modules`, `build-config.json`
        // and the config's `extraFiles` are read whole.
        pidroid_bundle::Tree::from_dir(&self.dir, None)
    }
}

/// Why [`open_js_dir`] failed.
#[derive(Debug, thiserror::Error)]
pub enum JsDirError {
    #[error(
        "PiDroid's JavaScript data is from an incompatible build. Delete the app's data directory and start again."
    )]
    Incompatible,
    #[error("{0}")]
    Io(String),
}

const VERSION_FILE: &str = "version";
const BASE_DIR: &str = "base";

/// `<root>/js`, created with its `version` file when it is new; refuses one that has another
/// version (or content and no version). Writes nothing in that case.
pub fn open_js_dir(root: &Path) -> Result<PathBuf, JsDirError> {
    let io = |what: &Path, e: io::Error| JsDirError::Io(format!("{}: {e}", what.display()));
    let js = root.join("js");
    let version = js.join(VERSION_FILE);
    match std::fs::read_to_string(&version) {
        Ok(text) => {
            if text.trim().parse::<u32>().ok() == Some(JS_DATA_VERSION) {
                return Ok(js);
            }
            return Err(JsDirError::Incompatible);
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(&version, e)),
    }
    // No version file: a new directory is fine, one with content is not ours.
    match std::fs::read_dir(&js) {
        Ok(entries) => {
            // Our own leftovers of an interrupted start (the version file's temp, a base being
            // swapped) are ours; any other content is not. Nothing is touched before the check.
            let mut ours = Vec::new();
            for entry in entries {
                let entry = entry.map_err(|e| io(&js, e))?;
                if !matches!(entry.file_name().to_str(), Some("version.tmp" | "base.tmp" | "base.old")) {
                    return Err(JsDirError::Incompatible);
                }
                ours.push(entry.path());
            }
            for p in ours {
                let r = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
                r.map_err(|e| io(&p, e))?;
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            std::fs::create_dir_all(&js).map_err(|e| io(&js, e))?;
        }
        Err(e) => return Err(io(&js, e)),
    }
    let tmp = js.join("version.tmp");
    let write = || -> io::Result<()> {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        write!(f, "{JS_DATA_VERSION}")?;
        f.sync_all()?;
        std::fs::rename(&tmp, &version)?;
        crate::datadir::sync_dir(&js)
    };
    write().map_err(|e| io(&version, e))?;
    Ok(js)
}

/// Unpacks [`BASE_TGZ`] into `<root>/js/base` unless its stamp already holds [`BASE_SHA256`]
/// (opening `<root>/js` first, so older JS data is refused), and reads its manifest.
pub fn install_base(root: &Path) -> io::Result<BaseTree> {
    install_base_from(root, BASE_TGZ, BASE_SHA256)
}

fn install_base_from(root: &Path, archive: &[u8], sha256: &str) -> io::Result<BaseTree> {
    let js = open_js_dir(root).map_err(|e| match e {
        JsDirError::Incompatible => io::Error::new(io::ErrorKind::InvalidData, e.to_string()),
        JsDirError::Io(m) => io::Error::other(m),
    })?;
    crate::resources::install_archive(&js, BASE_DIR, archive, sha256, true)?;
    let dir = js.join(BASE_DIR);
    let manifest = serde_json::from_slice(&std::fs::read(dir.join("manifest.json"))?)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("base manifest: {e}")))?;
    Ok(BaseTree { dir, manifest })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn runtime_js() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js")
    }

    #[test]
    fn base_archive_holds_src_and_closure_only() {
        let root = tempfile::tempdir().unwrap();
        let base = install_base(root.path()).unwrap();
        let files: Vec<&String> = base.manifest.files.keys().collect();
        // The files `build-config.json` `extraFiles` names stay under `dist/` until Task 8a drops the
        // imports of `dist/a2ui-catalog.json` and `dist/skills.json`.
        let extra = ["dist/a2ui-catalog.json", "dist/skills.json"];
        for f in &files {
            assert!(
                f.starts_with("src/")
                    || f.starts_with("node_modules/")
                    || f.as_str() == "build-config.json"
                    || extra.contains(&f.as_str()),
                "unexpected {f}"
            );
            assert!(!f.starts_with("test/") && !f.ends_with(".map"), "{f}");
        }
        // The closure of a base build (what Rolldown read) plus `build-config.json` and every
        // `src` file (`Tree::from_dir` reads `src` whole). The consulted package.json files are
        // in the closure.
        let inputs: Vec<String> = serde_json::from_slice(
            &std::fs::read(runtime_js().join("dist/agent/inputs.json")).unwrap(),
        )
        .unwrap();
        let mut want: std::collections::BTreeSet<String> = inputs.into_iter().collect();
        want.insert("build-config.json".into());
        let tree = pidroid_bundle::Tree::from_dir(&runtime_js(), None).unwrap();
        want.extend(tree.files.keys().filter(|p| p.starts_with("src/")).cloned());
        let have: std::collections::BTreeSet<String> = base.manifest.files.keys().cloned().collect();
        assert_eq!(have, want);
        assert!(have.iter().any(|f| f.ends_with("/package.json")));
    }

    #[test]
    fn base_installs_once_and_stamps() {
        let root = tempfile::tempdir().unwrap();
        let first = install_base(root.path()).unwrap();
        assert_eq!(first.dir, root.path().join("js/base"));
        let stamp = first.dir.join(crate::resources::STAMP);
        assert_eq!(std::fs::read_to_string(&stamp).unwrap(), BASE_SHA256);
        // A marker survives a second install: nothing is unpacked.
        std::fs::write(first.dir.join("marker"), "x").unwrap();
        let second = install_base(root.path()).unwrap();
        assert_eq!(second.dir, first.dir);
        assert!(second.dir.join("marker").exists());
        // A stale stamp reinstalls.
        std::fs::write(&stamp, "stale").unwrap();
        install_base(root.path()).unwrap();
        assert!(!first.dir.join("marker").exists());
        assert_eq!(std::fs::read_to_string(&stamp).unwrap(), BASE_SHA256);
        assert!(!root.path().join("js/base.tmp").exists() && !root.path().join("js/base.old").exists());
    }

    #[test]
    fn manifest_hashes_match_files() {
        let root = tempfile::tempdir().unwrap();
        let base = install_base(root.path()).unwrap();
        assert!(!base.manifest.files.is_empty());
        for (path, digest) in &base.manifest.files {
            assert_eq!(hex(&std::fs::read(base.dir.join(path)).unwrap()), *digest, "{path}");
        }
        // Nothing is installed that the manifest does not list.
        let tree = base.load_tree().unwrap();
        for path in tree.files.keys() {
            assert!(base.manifest.files.contains_key(path), "{path} is unlisted");
        }
        assert_eq!(base.manifest.build_commit, crate::ui::debug_info::GIT_COMMIT);
        assert_eq!(
            base.manifest.interface_version,
            pidroid_runtime::bundle::INTERFACE_VERSION
        );
        assert_eq!(base.manifest.rolldown, pidroid_bundle::ROLLDOWN_VERSION);
    }

    #[test]
    fn quickjs_version_is_the_pinned_one() {
        let toml =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../Cargo.toml"))
                .unwrap();
        let line = toml.lines().find(|l| l.starts_with("rquickjs = ")).unwrap();
        let root = tempfile::tempdir().unwrap();
        let base = install_base(root.path()).unwrap();
        assert!(line.contains(&format!("\"={}\"", base.manifest.quickjs)), "{line}");
    }

    #[test]
    fn crash_leftovers_do_not_brick_the_data_dir() {
        for with_base in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let js = root.path().join("js");
            std::fs::create_dir_all(&js).unwrap();
            std::fs::write(js.join("version.tmp"), "1").unwrap();
            if with_base {
                std::fs::create_dir_all(js.join("base.tmp/src")).unwrap();
                std::fs::create_dir_all(js.join("base.old")).unwrap();
            }
            open_js_dir(root.path()).unwrap();
            assert_eq!(std::fs::read_to_string(js.join("version")).unwrap(), "1");
            assert!(!js.join("version.tmp").exists() && !js.join("base.tmp").exists() && !js.join("base.old").exists());
        }
        // Other content is still refused, and nothing is deleted or written.
        let root = tempfile::tempdir().unwrap();
        let js = root.path().join("js");
        std::fs::create_dir_all(&js).unwrap();
        std::fs::write(js.join("version.tmp"), "1").unwrap();
        std::fs::write(js.join("stray"), "x").unwrap();
        assert_eq!(
            open_js_dir(root.path()).unwrap_err().to_string(),
            "PiDroid's JavaScript data is from an incompatible build. Delete the app's data directory and start again."
        );
        assert!(js.join("version.tmp").exists() && js.join("stray").exists() && !js.join("version").exists());
    }

    #[test]
    fn older_js_data_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let js = root.path().join("js");
        std::fs::create_dir_all(&js).unwrap();
        std::fs::write(js.join("version"), "0").unwrap();
        let err = open_js_dir(root.path()).unwrap_err();
        assert_eq!(
            err.to_string(),
            "PiDroid's JavaScript data is from an incompatible build. Delete the app's data directory and start again."
        );
        assert!(install_base(root.path()).is_err());
        // Nothing was written.
        let names: Vec<_> = std::fs::read_dir(&js).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["version"]);
        assert_eq!(std::fs::read_to_string(js.join("version")).unwrap(), "0");
        // A new root gets the current version; an unversioned directory with content is refused.
        let fresh = tempfile::tempdir().unwrap();
        open_js_dir(fresh.path()).unwrap();
        assert_eq!(
            std::fs::read_to_string(fresh.path().join("js/version")).unwrap(),
            JS_DATA_VERSION.to_string()
        );
        let odd = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(odd.path().join("js/other")).unwrap();
        assert!(matches!(open_js_dir(odd.path()), Err(JsDirError::Incompatible)));
    }
}
