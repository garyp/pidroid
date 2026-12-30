//! The base: PiDroid's JS as source (`runtime-js/src`, `build-config.json` and the npm files the
//! build reads), packed by `build.rs` from `runtime-js/dist/base` and embedded in the APK.
//! [`install_base`] unpacks it into `<data>/js/base/` like [`crate::resources`] does its tree
//! (one archive, a `.sha256` stamp, a swap); the build on the phone reads it back as a
//! [`pidroid_bundle::Tree`].
//!
//! The archive also holds `base-cache/`, a bytecode cache the APK build prefilled with the build of
//! this very tree (`pidroid-prefill`, [`super::prefill`]); [`install_base`] seeds it into
//! `<data>/js/cache/` when its entry is absent, so a fresh install's first boot is a cache hit. It
//! is an ordinary cache entry, checked by its hashes on `get`, and not part of the manifest.
//! It also holds `repo/`, the shipped git repository (a one-commit pack, see `runtime-js/scripts/pack-repo.mjs`),
//! likewise outside `files`; the manifest's `repo_commit` names its commit.
//!
//! `<data>/js/version` holds [`JS_DATA_VERSION`]. [`open_js_dir`] refuses another version
//! (`AGENTS.md`, "Data compatibility").

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The packed base (gzip tar, `manifest.json` at its root), as `build.rs` wrote it.
pub static BASE_TGZ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/base.tar.gz"));

/// The SHA-256 of [`BASE_TGZ`] (lowercase hex), computed by `build.rs`.
pub const BASE_SHA256: &str = env!("PIDROID_BASE_SHA256");

/// The pinned rquickjs version (`rquickjs = { version = "=0.15.0"` in `core/Cargo.toml`), set by `build.rs`
/// (which records it in the manifest). The one value the phone's cache key and the prefill's both use.
pub const QUICKJS_VERSION: &str = env!("PIDROID_QUICKJS_VERSION");

/// The directory of the archive that holds the prefilled bytecode cache.
pub const BASE_CACHE_DIR: &str = "base-cache";

/// The version of the layout under `<data>/js/`, stored in `<data>/js/version`. Bump it when that
/// layout changes; [`open_js_dir`] then refuses the older data.
pub const JS_DATA_VERSION: u32 = 2;

/// `manifest.json` inside the archive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaseManifest {
    /// Every file of the base but this manifest: path to SHA-256 (lowercase hex).
    pub files: BTreeMap<String, String>,
    /// The commit the APK was built from (`ui::debug_info::GIT_COMMIT`).
    pub build_commit: String,
    /// The commit of the shipped git repository (`repo/` in the archive), 40 lowercase hex: `HEAD` of a clean build,
    /// else the synthetic "Uncommitted changes in this build" commit. The base commit Rust trusts.
    pub repo_commit: String,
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

impl BaseManifest {
    /// The files' SHA-256s as bytes: what the base's identity is made of
    /// ([`pidroid_bundle::tree_hash_of_digests`]). The manifest is read from `<data>/js/base`
    /// and trusted as of unpack, like the stamp that vouches for the base (it is not compared with the APK's copy at
    /// every start); the base's files are not re-read on a boot that hits the cache, only when something builds
    /// ([`BaseTree::load_tree_verified`]).
    pub fn digests(&self) -> io::Result<BTreeMap<String, [u8; 32]>> {
        let bad = |path: &str| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("base manifest: {path} has no SHA-256"),
            )
        };
        self.files
            .iter()
            .map(|(path, hex)| {
                let bytes: Vec<u8> = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
                    .collect::<Option<_>>()
                    .ok_or_else(|| bad(path))?;
                Ok((path.clone(), bytes.try_into().map_err(|_| bad(path))?))
            })
            .collect()
    }
}

impl BaseTree {
    /// [`Self::load_tree`], refused unless it is exactly what the manifest lists: the same paths with the same
    /// SHA-256s. A boot that hits the bytecode cache never reads the base's files (its key comes from the manifest),
    /// so everything that reads them to build checks that they are the files the key names.
    ///
    /// A damaged installed base (the stamp is this build's) is repaired once: the stamp is cleared and the embedded
    /// archive unpacked again (the app holds the base, so nothing the user has is lost), then the files are checked
    /// again. A mismatch that remains, a base that is not this build's, or a repair that fails is `InvalidData`.
    pub fn load_tree_verified(&self) -> io::Result<pidroid_bundle::Tree> {
        let first = match self.read_verified() {
            Ok(tree) => return Ok(tree),
            Err(e) => e,
        };
        // Whatever went wrong may be another thread's repair swapping the base out (a missing file, a half-written
        // one): wait for it, then look again. Repairs and `install_base` take this lock, so one runs at a time and
        // a second caller finds the first one's result instead of unpacking over it.
        let _installing = BASE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let e = match self.read_verified() {
            Ok(tree) => return Ok(tree),
            Err(e) => e,
        };
        if e.kind() != io::ErrorKind::InvalidData || !self.is_embedded() {
            return Err(if first.kind() == io::ErrorKind::InvalidData {
                first
            } else {
                e
            });
        }
        log::warn!(target: "pidroid::jsbuild", "{e}; reinstalling the base from the app");
        self.reinstall().map_err(|r| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{e} It could not be reinstalled ({r})."),
            )
        })?;
        self.read_verified()
    }

    /// Whether the installed base is the one this build embeds (its stamp is [`BASE_SHA256`]).
    fn is_embedded(&self) -> bool {
        std::fs::read_to_string(self.dir.join(crate::resources::STAMP))
            .is_ok_and(|s| s == BASE_SHA256)
    }

    /// Unpacks [`BASE_TGZ`] over `self.dir` again (`<root>/js/base`). The caller holds [`BASE_LOCK`].
    fn reinstall(&self) -> io::Result<()> {
        let root = self
            .dir
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| io::Error::other("the base is not under a data directory"))?;
        #[cfg(test)]
        REPAIRS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        std::fs::remove_file(self.dir.join(crate::resources::STAMP))?;
        install_base_from(root, BASE_TGZ, BASE_SHA256, true).map(|_| ())
    }

    fn read_verified(&self) -> io::Result<pidroid_bundle::Tree> {
        let tree = self.load_tree()?;
        let want = self.manifest.digests()?;
        let have = pidroid_bundle::file_digests(&tree);
        if have != want {
            let odd = have
                .iter()
                .find(|(p, d)| want.get(*p) != Some(*d))
                .map(|(p, _)| p.clone())
                .or_else(|| want.keys().find(|p| !have.contains_key(*p)).cloned())
                .unwrap_or_default();
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "PiDroid's installed JavaScript is damaged ({odd} is not what was installed). Delete the app's data directory and start again."
                ),
            ));
        }
        Ok(tree)
    }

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
                if !matches!(
                    entry.file_name().to_str(),
                    Some("version.tmp" | "base.tmp" | "base.old")
                ) {
                    return Err(JsDirError::Incompatible);
                }
                ours.push(entry.path());
            }
            for p in ours {
                let r = if p.is_dir() {
                    std::fs::remove_dir_all(&p)
                } else {
                    std::fs::remove_file(&p)
                };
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
/// (opening `<root>/js` first, so older JS data is refused), reads its manifest and seeds the source repository
/// ([`super::repo::seed`]).
pub fn install_base(root: &Path) -> io::Result<BaseTree> {
    install_and_seed(root, true)
}

/// [`install_base`] without the sync of the unpacked tree (test hooks,
/// [`crate::agent::AgentConfig::debug_skip_resources_sync`]): a test agent in a throwaway directory does not need a
/// power-loss guarantee.
#[cfg(feature = "test-hooks")]
pub(crate) fn install_base_unsynced(root: &Path) -> io::Result<BaseTree> {
    install_and_seed(root, false)
}

fn install_and_seed(root: &Path, sync: bool) -> io::Result<BaseTree> {
    let _installing = BASE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let base = install_base_from(root, BASE_TGZ, BASE_SHA256, sync)?;
    // The store and the working copy come from the base's shipped pack. They are not what the build reads, so a
    // failure here is logged and never fails the start; the next start tries again.
    match super::repo::seed(root, &root.join("vfs").join("files"), &base) {
        Ok(report) => log::info!(target: "pidroid::jsbuild", "source repository: {report:?}"),
        Err(e) => {
            log::error!(target: "pidroid::jsbuild", "seeding PiDroid's source repository: {e}")
        }
    }
    Ok(base)
}

/// [`install_base`] without seeding the source repository, for a caller that runs after this start's seeding (the
/// agent's start seeds once, first).
pub fn install_base_unseeded(root: &Path) -> io::Result<BaseTree> {
    let _installing = BASE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    install_base_from(root, BASE_TGZ, BASE_SHA256, true)
}

/// Held while the base directory is unpacked or swapped (`install_archive` works in fixed `base.tmp` and `base.old`
/// names): by [`install_base`] and by the repair in [`BaseTree::load_tree_verified`]. A reader that finds the base
/// unreadable waits on it too.
static BASE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// How many times a damaged base was reinstalled by [`BaseTree::load_tree_verified`] in this process.
#[cfg(test)]
static REPAIRS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn install_base_from(
    root: &Path,
    archive: &[u8],
    sha256: &str,
    sync: bool,
) -> io::Result<BaseTree> {
    let js = open_js_dir(root).map_err(|e| match e {
        JsDirError::Incompatible => io::Error::new(io::ErrorKind::InvalidData, e.to_string()),
        JsDirError::Io(m) => io::Error::other(m),
    })?;
    let t = std::time::Instant::now();
    let previous = std::fs::read_to_string(js.join(BASE_DIR).join(crate::resources::STAMP)).ok();
    let unpacked = crate::resources::install_archive(&js, BASE_DIR, archive, sha256, sync)?;
    let unpack_ms = t.elapsed().as_secs_f64() * 1000.0;
    // Another build of the app may compare what an earlier one could not. A base unpacked where there was no stamp is
    // a first install or the repair of a damaged one ([`BaseTree::reinstall`]), not another build.
    if unpacked && previous.is_some_and(|s| s != sha256) {
        clear_diff_guard(root);
    }
    let dir = js.join(BASE_DIR);
    let manifest_bytes = std::fs::read(dir.join("manifest.json"))?;
    let manifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("base manifest: {e}")))?;
    // The prefilled cache entry, seeded when the cache lacks it. An unusable data directory is the
    // cache's own refusal (`open`); failing to copy the entry only costs the first boot its build.
    let t = std::time::Instant::now();
    let cache = super::cache::BytecodeCache::open(&js.join("cache"))?;
    let seeded = match cache.seed_from(&dir.join(BASE_CACHE_DIR)) {
        Ok(n) => n,
        Err(e) => {
            log::warn!(target: "pidroid::jsbuild", "seeding the prefilled bytecode cache failed: {e}; the first boot builds");
            0
        }
    };
    // Where the first boot's time goes (read by the phase-end emulator run: the unpack, which hashes and syncs the
    // archive's files, and the seed, a rename per entry).
    log::info!(
        target: "pidroid::jsbuild",
        "base installed: unpacked={unpacked} unpack_ms={unpack_ms:.0} seeded={seeded} seed_ms={:.0}",
        t.elapsed().as_secs_f64() * 1000.0
    );
    Ok(BaseTree { dir, manifest })
}

fn clear_diff_guard(root: &Path) {
    match std::fs::remove_dir_all(crate::datadir::diff_guard_dir(root)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            log::warn!(target: "pidroid::jsbuild", "clearing the diff markers: {e}");
        }
        _ => {}
    }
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

    const GOLDEN_TREE_HASH: &str =
        "5c6123df8c2829bbf47e790bdb5b1c84c6d0186f0162a4888018cc83670a69a1";

    fn runtime_js() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js")
    }

    #[test]
    fn base_archive_holds_src_and_closure_only() {
        let root = tempfile::tempdir().unwrap();
        let base = install_base(root.path()).unwrap();
        let files: Vec<&String> = base.manifest.files.keys().collect();
        // Nothing from `dist/` is in the base: the build derives everything from `src/` and its closure.
        for f in &files {
            assert!(
                f.starts_with("src/")
                    || f.starts_with("node_modules/")
                    || f.as_str() == "build-config.json",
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
        let have: std::collections::BTreeSet<String> =
            base.manifest.files.keys().cloned().collect();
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
        assert!(
            !root.path().join("js/base.tmp").exists() && !root.path().join("js/base.old").exists()
        );
    }

    #[test]
    fn a_base_unpacked_anew_forgets_the_diffs_it_died_comparing() {
        let root = tempfile::tempdir().unwrap();
        let base = install_base(root.path()).unwrap();
        let marker = crate::datadir::diff_guard_dir(root.path()).join("marker");
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(&marker, "").unwrap();
        install_base(root.path()).unwrap();
        assert!(marker.exists(), "the same build");
        std::fs::write(base.dir.join(crate::resources::STAMP), "another build").unwrap();
        install_base(root.path()).unwrap();
        assert!(!marker.exists());
        // Repairing this build's damaged base is not another build.
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(&marker, "").unwrap();
        let (first, _) = base.manifest.files.iter().next().unwrap();
        std::fs::write(base.dir.join(first), b"damaged").unwrap();
        base.load_tree_verified().unwrap();
        assert!(marker.exists(), "a repair");
    }

    #[test]
    fn manifest_digests_are_the_trees_identity_and_a_changed_file_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let base = install_base(root.path()).unwrap();
        // The manifest's digests name the installed tree: its hash is the hash of the tree read from disk.
        let tree = base.load_tree_verified().unwrap();
        assert_eq!(
            pidroid_bundle::tree_hash_of_digests(&base.manifest.digests().unwrap()),
            pidroid_bundle::tree_hash(&tree)
        );
        // A changed, an added and a removed file of this build's own base are repaired from the app.
        let (first, _) = base.manifest.files.iter().next().unwrap();
        let file = base.dir.join(first);
        let original = std::fs::read(&file).unwrap();
        std::fs::write(&file, b"tampered").unwrap();
        assert_eq!(base.load_tree_verified().unwrap(), tree);
        assert_eq!(std::fs::read(&file).unwrap(), original);
        std::fs::write(base.dir.join("src/extra.ts"), b"x").unwrap();
        assert_eq!(base.load_tree_verified().unwrap(), tree);
        assert!(!base.dir.join("src/extra.ts").exists());
        std::fs::remove_file(&file).unwrap();
        assert_eq!(base.load_tree_verified().unwrap(), tree);
        // A base that is not this build's (another stamp) is refused, not overwritten.
        std::fs::write(base.dir.join(crate::resources::STAMP), "another build").unwrap();
        std::fs::write(&file, b"tampered").unwrap();
        let err = base.load_tree_verified().unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(err.to_string().contains(first.as_str()), "{err}");
        assert_eq!(std::fs::read(&file).unwrap(), b"tampered");
    }

    #[test]
    fn concurrent_repairs_of_a_damaged_base_reinstall_it_once() {
        let root = tempfile::tempdir().unwrap();
        let base = install_base(root.path()).unwrap();
        let tree = base.load_tree_verified().unwrap();
        let (first, _) = base.manifest.files.iter().next().unwrap();
        std::fs::write(base.dir.join(first), b"damaged").unwrap();
        let before = REPAIRS.load(std::sync::atomic::Ordering::SeqCst);
        let gate = std::sync::Barrier::new(4);
        std::thread::scope(|s| {
            let handles: Vec<_> = (0..4)
                .map(|_| {
                    s.spawn(|| {
                        gate.wait();
                        base.load_tree_verified()
                    })
                })
                .collect();
            for h in handles {
                assert_eq!(h.join().unwrap().unwrap(), tree);
            }
        });
        assert_eq!(
            REPAIRS.load(std::sync::atomic::Ordering::SeqCst) - before,
            1
        );
        assert!(
            !root.path().join("js/base.tmp").exists() && !root.path().join("js/base.old").exists()
        );
    }

    /// The same vector is asserted in `scripts/base-archive.test.mjs`: the Rust and JS tree hashes must agree.
    #[test]
    fn tree_hash_golden_vector() {
        let mut t = pidroid_bundle::Tree::default();
        t.files.insert("build-config.json".into(), b"{}".to_vec());
        t.files
            .insert("src/a.ts".into(), b"export const a = 1;\n".to_vec());
        let hash: String = pidroid_bundle::tree_hash(&t)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(hash, GOLDEN_TREE_HASH);
    }

    #[test]
    fn manifest_digests_refuse_a_bad_hash() {
        let mut m = BaseManifest {
            files: BTreeMap::new(),
            build_commit: String::new(),
            repo_commit: String::new(),
            interface_version: 1,
            rolldown: String::new(),
            quickjs: String::new(),
        };
        m.files.insert("src/a.ts".into(), "zz".into());
        assert!(m.digests().is_err());
        m.files.insert("src/a.ts".into(), "ab".repeat(31));
        assert!(m.digests().is_err());
        m.files.insert("src/a.ts".into(), "ab".repeat(32));
        assert_eq!(m.digests().unwrap()["src/a.ts"], [0xab; 32]);
    }

    /// The manifest names the commit of the shipped pack (`runtime-js/dist/repo/commit`), which `build.rs` also packs
    /// as `repo/` outside `files`.
    #[test]
    fn manifest_names_the_shipped_commit() {
        let root = tempfile::tempdir().unwrap();
        let base = install_base(root.path()).unwrap();
        let commit = &base.manifest.repo_commit;
        assert!(
            commit.len() == 40
                && commit
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        );
        let shipped = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/dist/repo/commit"),
        )
        .unwrap();
        assert_eq!(commit, shipped.trim());
        assert!(!base.manifest.files.keys().any(|p| p.starts_with("repo/")));
    }

    #[test]
    fn manifest_hashes_match_files() {
        let root = tempfile::tempdir().unwrap();
        let base = install_base(root.path()).unwrap();
        assert!(!base.manifest.files.is_empty());
        for (path, digest) in &base.manifest.files {
            assert_eq!(
                hex(&std::fs::read(base.dir.join(path)).unwrap()),
                *digest,
                "{path}"
            );
        }
        // Nothing is installed that the manifest does not list.
        let tree = base.load_tree().unwrap();
        for path in tree.files.keys() {
            assert!(base.manifest.files.contains_key(path), "{path} is unlisted");
        }
        assert_eq!(
            base.manifest.build_commit,
            crate::ui::debug_info::GIT_COMMIT
        );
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
        assert!(
            line.contains(&format!("\"={}\"", base.manifest.quickjs)),
            "{line}"
        );
    }

    /// A converter and a compiler that must never be asked: a load that finds its entry in the cache
    /// asks neither.
    struct Unused(std::sync::atomic::AtomicUsize);

    impl crate::convert::Converter for Unused {
        fn run(
            &self,
            _: pidroid_convert_wire::Op,
            _: &[u8],
            _: usize,
            _: std::time::Duration,
        ) -> Result<Vec<u8>, crate::convert::ConvertError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(crate::convert::ConvertError::Failed("not used".into()))
        }
        fn bundle(
            &self,
            _: &[u8],
            _: std::time::Duration,
        ) -> Result<pidroid_bundle::BuildOutput, crate::convert::BundleError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(crate::convert::BundleError::Refused("not used".into()))
        }
    }

    #[async_trait::async_trait]
    impl crate::jsbuild::BundleCompiler for Unused {
        async fn compile(
            &self,
            _: &str,
            _: &[(String, String)],
        ) -> Result<Vec<(String, Vec<u8>)>, crate::jsbuild::CompileError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(crate::jsbuild::CompileError::Rejected("not used".into()))
        }
        async fn describe(
            &self,
            _: &[u8],
            _: &[(String, Vec<u8>)],
        ) -> Result<String, crate::jsbuild::CompileError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(crate::jsbuild::CompileError::Rejected("not used".into()))
        }
    }

    #[tokio::test]
    async fn prefilled_entry_is_seeded_and_hit() {
        use crate::jsbuild::{load_effective, BytecodeCache, PipelineEnv};
        let root = tempfile::tempdir().unwrap();
        let base = install_base(root.path()).unwrap();
        if !base.dir.join(BASE_CACHE_DIR).is_dir() {
            let why = "the base archive has no base-cache/ (run pidroid-prefill before building the core)";
            assert_ne!(
                std::env::var("PIDROID_REQUIRE_REAL_TREE").as_deref(),
                Ok("1"),
                "{why}"
            );
            eprintln!("SKIPPED: {why}");
            return;
        }
        // The archive's entries are in the data dir's cache, and the manifest does not list them.
        assert!(base
            .manifest
            .files
            .keys()
            .all(|f| !f.starts_with(BASE_CACHE_DIR)));
        let unused = std::sync::Arc::new(Unused(Default::default()));
        let env = PipelineEnv {
            converter: unused.clone(),
            compiler: unused.clone(),
            cache: std::sync::Arc::new(BytecodeCache::open(&root.path().join("js/cache")).unwrap()),
            rolldown: pidroid_bundle::ROLLDOWN_VERSION.into(),
            quickjs: base.manifest.quickjs.clone(),
            interface: pidroid_runtime::bundle::INTERFACE_VERSION,
        };
        let loaded = load_effective(&env, &base.load_tree().unwrap(), |_| {})
            .await
            .expect("the unmodified base is a cache hit");
        assert_eq!(
            unused.0.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "no build, compile or describe"
        );
        assert!(!loaded.entry.is_empty() && !loaded.chunks.is_empty());
        assert!(!loaded.derived.builtins.is_empty());
        // The seeded entry is the archive's own bytes, not a rebuild.
        let entry = std::fs::read(env.cache.entry_dir(&loaded.key).join("entry.qbc")).unwrap();
        assert_eq!(entry, loaded.entry);

        // An entry the cache already has is left alone: a second install seeds nothing over it.
        let marker = env.cache.entry_dir(&loaded.key).join("marker");
        std::fs::write(&marker, "x").unwrap();
        install_base(root.path()).unwrap();
        assert!(marker.exists());
        // The entry was moved, not copied: the archive's copy is gone, so the bytes are on the disk once.
        assert!(!base
            .dir
            .join(BASE_CACHE_DIR)
            .join(loaded.key.dir_name())
            .exists());
    }

    #[test]
    fn seeding_skips_other_layouts_and_stray_names() {
        let root = tempfile::tempdir().unwrap();
        let src = root.path().join("src");
        std::fs::create_dir_all(src.join("not-an-entry")).unwrap();
        let cache = crate::jsbuild::BytecodeCache::open(&root.path().join("cache")).unwrap();
        // No source, no version: nothing.
        assert_eq!(cache.seed_from(&root.path().join("absent")).unwrap(), 0);
        assert_eq!(cache.seed_from(&src).unwrap(), 0);
        // Another layout version: skipped, whatever it holds.
        std::fs::write(src.join("version"), "1").unwrap();
        let name = "ab".repeat(32);
        std::fs::create_dir_all(src.join(&name)).unwrap();
        std::fs::write(src.join(&name).join("index.json"), "{}").unwrap();
        assert_eq!(cache.seed_from(&src).unwrap(), 0);
        // This layout: a well-named entry is copied, a stray name is not, and a second seed adds nothing.
        std::fs::write(
            src.join("version"),
            crate::jsbuild::cache::CACHE_VERSION.to_string(),
        )
        .unwrap();
        assert_eq!(cache.seed_from(&src).unwrap(), 1);
        assert!(root
            .path()
            .join("cache")
            .join(&name)
            .join("index.json")
            .is_file());
        assert!(!src.join(&name).exists(), "moved, not copied");
        assert!(!root.path().join("cache/not-an-entry").exists());
        assert_eq!(cache.seed_from(&src).unwrap(), 0);
    }

    #[test]
    fn crash_leftovers_do_not_brick_the_data_dir() {
        for with_base in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let js = root.path().join("js");
            std::fs::create_dir_all(&js).unwrap();
            std::fs::write(js.join("version.tmp"), JS_DATA_VERSION.to_string()).unwrap();
            if with_base {
                std::fs::create_dir_all(js.join("base.tmp/src")).unwrap();
                std::fs::create_dir_all(js.join("base.old")).unwrap();
            }
            open_js_dir(root.path()).unwrap();
            assert_eq!(
                std::fs::read_to_string(js.join("version")).unwrap(),
                JS_DATA_VERSION.to_string()
            );
            assert!(
                !js.join("version.tmp").exists()
                    && !js.join("base.tmp").exists()
                    && !js.join("base.old").exists()
            );
        }
        // Other content is still refused, and nothing is deleted or written.
        let root = tempfile::tempdir().unwrap();
        let js = root.path().join("js");
        std::fs::create_dir_all(&js).unwrap();
        std::fs::write(js.join("version.tmp"), JS_DATA_VERSION.to_string()).unwrap();
        std::fs::write(js.join("stray"), "x").unwrap();
        assert_eq!(
            open_js_dir(root.path()).unwrap_err().to_string(),
            "PiDroid's JavaScript data is from an incompatible build. Delete the app's data directory and start again."
        );
        assert!(
            js.join("version.tmp").exists()
                && js.join("stray").exists()
                && !js.join("version").exists()
        );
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
        let names: Vec<_> = std::fs::read_dir(&js)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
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
        assert!(matches!(
            open_js_dir(odd.path()),
            Err(JsDirError::Incompatible)
        ));
    }
}
