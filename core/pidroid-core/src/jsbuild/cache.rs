//! The bytecode cache: what the runtime child compiled from a build, kept
//! under `<data>/js/cache/<key>/` so a start that finds its tree there skips the build and the
//! compile.
//!
//! ```text
//! <data>/js/cache/version            CACHE_VERSION
//! <data>/js/cache/<key>/index.json   the key, and each file's SHA-256
//! <data>/js/cache/<key>/derived.json what the build derived ([`Derived`]: the built-ins, import map, tool views, skills)
//! <data>/js/cache/<key>/entry.qbc    the entry's bytecode (module `agent`)
//! <data>/js/cache/<key>/chunks/0000.qbc, 0001.qbc, ...   the chunks', in build order
//! ```
//!
//! The key ([`CacheKey`]) is what the bytes depend on: the tree's hash, the Rolldown version,
//! QuickJS's and the interface version. Never the base archive's digest, which changes with every
//! commit. `get` checks every file against `index.json`: bytes are only ever read back if they are
//! the bytes `put` wrote. (QuickJS does not verify bytecode, and the bytes are loaded into a
//! runtime child; a flipped bit on the disk must not reach it.) A mismatch deletes the entry and
//! is a miss. A `put` writes a directory of its own and renames it into place, then syncs the
//! parent, as [`crate::resources`] installs the base; one that is interrupted leaves a `*.tmp`
//! directory, which the next [`BytecodeCache::open`] sweeps.
//!
//! `version` is [`CACHE_VERSION`]. The cache is derived data, so [`BytecodeCache::open`] discards a
//! cache of another version (or a directory without one) and starts an empty one: a release that
//! changes the layout needs no migration (`AGENTS.md`, "Data compatibility"), and its first start
//! builds and compiles again.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::derived::Derived;

/// The layout version of the cache directory. Bump it when the layout changes; `open` then discards
/// the older cache. 2: an entry holds `derived.json`. 3: its `providers`.
pub const CACHE_VERSION: u32 = 3;

const VERSION_FILE: &str = "version";
const INDEX_FILE: &str = "index.json";
const ENTRY_FILE: &str = "entry.qbc";
const DERIVED_FILE: &str = "derived.json";
const CHUNK_DIR: &str = "chunks";

/// What a build's bytecode depends on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheKey {
    /// [`pidroid_bundle::tree_hash`] of the tree that was built.
    pub tree_hash: [u8; 32],
    /// [`pidroid_bundle::ROLLDOWN_VERSION`]: another Rolldown may write other JS.
    pub rolldown: String,
    /// The pinned rquickjs version (`BaseManifest::quickjs`): another QuickJS writes other bytecode.
    pub quickjs: String,
    /// [`pidroid_runtime::bundle::INTERFACE_VERSION`].
    pub interface: u32,
}

impl CacheKey {
    /// The directory the key's build lives in: the lowercase hex SHA-256 over every part, each
    /// length-prefixed so no two keys share a text.
    pub fn dir_name(&self) -> String {
        let mut h = Sha256::new();
        h.update(b"pidroid-js-cache-key\0");
        h.update(self.tree_hash);
        for text in [&self.rolldown, &self.quickjs] {
            h.update((text.len() as u64).to_le_bytes());
            h.update(text.as_bytes());
        }
        h.update(self.interface.to_le_bytes());
        hex(&h.finalize())
    }
}

/// One build's bytecode.
#[derive(Clone, Debug, PartialEq)]
pub struct CachedBuild {
    /// The entry's bytecode, compiled as module `agent`.
    pub entry: Vec<u8>,
    /// Each chunk's bytecode under its build name (`chunks/<file>.mjs`), in build order.
    pub chunks: Vec<(String, Vec<u8>)>,
    /// What the build derived: the registry, import map, API stamp, tool views and skills. Stored as `derived.json`,
    /// covered by the entry's hash check like the bytecode.
    pub derived: Derived,
}

#[derive(Serialize, Deserialize)]
struct IndexKey {
    tree_hash: String,
    rolldown: String,
    quickjs: String,
    interface: u32,
}

impl From<&CacheKey> for IndexKey {
    fn from(k: &CacheKey) -> Self {
        Self {
            tree_hash: hex(&k.tree_hash),
            rolldown: k.rolldown.clone(),
            quickjs: k.quickjs.clone(),
            interface: k.interface,
        }
    }
}

impl IndexKey {
    fn to_key(&self) -> Option<CacheKey> {
        let bytes: Vec<u8> = (0..self.tree_hash.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(self.tree_hash.get(i..i + 2)?, 16).ok())
            .collect::<Option<_>>()?;
        Some(CacheKey {
            tree_hash: bytes.try_into().ok()?,
            rolldown: self.rolldown.clone(),
            quickjs: self.quickjs.clone(),
            interface: self.interface,
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Index {
    key: IndexKey,
    entry_sha256: String,
    derived_sha256: String,
    /// Each chunk's name and SHA-256, in order; file `i` is `chunks/<i as 4 digits>.qbc`.
    chunks: Vec<IndexChunk>,
}

#[derive(Serialize, Deserialize)]
struct IndexChunk {
    name: String,
    sha256: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn chunk_file(i: usize) -> String {
    format!("{i:04}.qbc")
}

/// The cache directory (`<data>/js/cache`).
pub struct BytecodeCache {
    root: PathBuf,
    tmp_counter: AtomicU64,
    /// Test-only: the next `put` fails with this error kind.
    #[cfg(any(test, feature = "test-hooks"))]
    fail_put: std::sync::Mutex<Option<io::ErrorKind>>,
}

impl std::fmt::Debug for BytecodeCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BytecodeCache")
            .field("root", &self.root)
            .finish()
    }
}

impl BytecodeCache {
    /// Opens (creating, with its `version` file) the cache at `root`, and sweeps the `*.tmp`
    /// directories an interrupted `put` left. A cache of another version, or a directory with
    /// content and no version, is discarded: `root` is emptied and opened as a new cache.
    pub fn open(root: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(root)?;
        let version = root.join(VERSION_FILE);
        let found = match std::fs::read_to_string(&version) {
            Ok(text) => Some(text.trim().to_owned()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        if found.as_deref().and_then(|t| t.parse::<u32>().ok()) != Some(CACHE_VERSION) {
            // A new directory holds nothing but an interrupted open's leftovers; anything else is
            // a cache of another layout (or one whose discard was interrupted), so it goes.
            let foreign = std::fs::read_dir(root)?
                .flatten()
                .any(|e| !e.file_name().to_string_lossy().ends_with(".tmp"));
            if foreign {
                log::warn!(
                    target: "pidroid::jsbuild",
                    "discarding the bytecode cache of layout {found:?}, not {CACHE_VERSION}"
                );
                std::fs::remove_dir_all(root)?;
                std::fs::create_dir_all(root)?;
            }
            Self::sweep(root);
            let tmp = root.join("version.tmp");
            let mut f = std::fs::File::create(&tmp)?;
            io::Write::write_all(&mut f, CACHE_VERSION.to_string().as_bytes())?;
            f.sync_all()?;
            std::fs::rename(&tmp, &version)?;
            crate::datadir::sync_dir(root)?;
        }
        Self::sweep(root);
        Ok(Self {
            root: root.to_path_buf(),
            tmp_counter: AtomicU64::new(0),
            #[cfg(any(test, feature = "test-hooks"))]
            fail_put: std::sync::Mutex::new(None),
        })
    }

    /// Removes every `*.tmp` entry of `root`.
    fn sweep(root: &Path) {
        let Ok(entries) = std::fs::read_dir(root) else {
            return;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().ends_with(".tmp") {
                remove(&entry.path());
            }
        }
    }

    /// The cached build of `key`, if there is one and every file of it is what `put` wrote. A
    /// damaged entry is deleted and is a miss.
    pub fn get(&self, key: &CacheKey) -> Option<CachedBuild> {
        let dir = self.root.join(key.dir_name());
        if !dir.is_dir() {
            return None;
        }
        match Self::read(&dir, key) {
            Ok(build) => Some(build),
            Err(why) => {
                log::warn!(
                    target: "pidroid::jsbuild",
                    "the bytecode cache entry {} is damaged ({why}); it is rebuilt",
                    dir.display()
                );
                remove(&dir);
                None
            }
        }
    }

    fn read(dir: &Path, key: &CacheKey) -> Result<CachedBuild, String> {
        let bad = |what: &str, e: &dyn std::fmt::Display| format!("{what}: {e}");
        let index: Index = serde_json::from_slice(
            &std::fs::read(dir.join(INDEX_FILE)).map_err(|e| bad(INDEX_FILE, &e))?,
        )
        .map_err(|e| bad(INDEX_FILE, &e))?;
        if index.key.to_key().as_ref() != Some(key) {
            return Err("the index names another key".into());
        }
        let verified = |path: PathBuf, want: &str| -> Result<Vec<u8>, String> {
            let bytes = std::fs::read(&path).map_err(|e| bad(&path.display().to_string(), &e))?;
            if digest(&bytes) != want {
                return Err(format!("{} does not match its SHA-256", path.display()));
            }
            Ok(bytes)
        };
        let entry = verified(dir.join(ENTRY_FILE), &index.entry_sha256)?;
        let derived: Derived =
            serde_json::from_slice(&verified(dir.join(DERIVED_FILE), &index.derived_sha256)?)
                .map_err(|e| bad(DERIVED_FILE, &e))?;
        let mut chunks = Vec::with_capacity(index.chunks.len());
        for (i, c) in index.chunks.iter().enumerate() {
            chunks.push((
                c.name.clone(),
                verified(dir.join(CHUNK_DIR).join(chunk_file(i)), &c.sha256)?,
            ));
        }
        // Nothing the index does not list.
        let listed = std::fs::read_dir(dir.join(CHUNK_DIR))
            .map_err(|e| bad(CHUNK_DIR, &e))?
            .count();
        if listed != chunks.len() {
            return Err(format!("{listed} chunk files for {} chunks", chunks.len()));
        }
        Ok(CachedBuild {
            entry,
            chunks,
            derived,
        })
    }

    /// Stores `build` as `key`'s entry, replacing one that is there. Atomic: the entry is written
    /// under a temporary name and renamed into place, and the parent is synced.
    pub fn put(&self, key: &CacheKey, build: &CachedBuild) -> io::Result<()> {
        #[cfg(any(test, feature = "test-hooks"))]
        if let Some(kind) = self
            .fail_put
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            return Err(io::Error::new(kind, "injected"));
        }
        let name = key.dir_name();
        let n = self.tmp_counter.fetch_add(1, Ordering::Relaxed);
        let tmp = self.root.join(format!("{name}.{n}.tmp"));
        let written = (|| {
            std::fs::create_dir_all(tmp.join(CHUNK_DIR))?;
            write_synced(&tmp.join(ENTRY_FILE), &build.entry)?;
            let derived = serde_json::to_vec(&build.derived).map_err(io::Error::other)?;
            write_synced(&tmp.join(DERIVED_FILE), &derived)?;
            for (i, (_, bytes)) in build.chunks.iter().enumerate() {
                write_synced(&tmp.join(CHUNK_DIR).join(chunk_file(i)), bytes)?;
            }
            let index = Index {
                key: key.into(),
                entry_sha256: digest(&build.entry),
                derived_sha256: digest(&derived),
                chunks: build
                    .chunks
                    .iter()
                    .map(|(name, bytes)| IndexChunk {
                        name: name.clone(),
                        sha256: digest(bytes),
                    })
                    .collect(),
            };
            let json = serde_json::to_vec(&index).map_err(io::Error::other)?;
            write_synced(&tmp.join(INDEX_FILE), &json)?;
            crate::datadir::sync_dir(&tmp.join(CHUNK_DIR))?;
            crate::datadir::sync_dir(&tmp)?;
            let dir = self.root.join(&name);
            if dir.exists() {
                std::fs::remove_dir_all(&dir)?;
            }
            std::fs::rename(&tmp, &dir)?;
            crate::datadir::sync_dir(&self.root)
        })();
        if written.is_err() {
            remove(&tmp);
        }
        written
    }

    /// Moves the entries of `src`, a cache directory of this layout (the base archive's `base-cache/`),
    /// that this cache does not have, into this cache (a rename, so a crash leaves no half entry). It is not read here:
    /// `get` checks every file against its `index.json` as for any entry. Returns how many were moved. A `src` that is missing is no entry, and one of
    /// another layout version is skipped (a build with a stale prefill, which costs only the build).
    pub fn seed_from(&self, src: &Path) -> io::Result<usize> {
        let version = match std::fs::read_to_string(src.join(VERSION_FILE)) {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e),
        };
        if version.trim().parse::<u32>().ok() != Some(CACHE_VERSION) {
            log::warn!(
                target: "pidroid::jsbuild",
                "the prefilled bytecode cache is of layout {:?}, not {CACHE_VERSION}: not used",
                version.trim()
            );
            return Ok(0);
        }
        let mut copied = 0;
        for entry in std::fs::read_dir(src)?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_entry = name.len() == 64
                && name
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                && entry.path().is_dir();
            if !is_entry || self.root.join(&name).exists() {
                continue;
            }
            // Moved, not copied: the archive was unpacked and synced as a whole (`install_archive`), so
            // the entry is on the disk already and a rename puts it in place with no second copy of the
            // bytes (the entry's directory leaves `src`). A rename across file systems falls back to a
            // synced copy under a temporary name.
            let target = self.root.join(&name);
            let done = match std::fs::rename(entry.path(), &target) {
                Ok(()) => crate::datadir::sync_dir(&self.root)
                    .and_then(|()| crate::datadir::sync_dir(src)),
                Err(_) => {
                    let n = self.tmp_counter.fetch_add(1, Ordering::Relaxed);
                    let tmp = self.root.join(format!("{name}.{n}.tmp"));
                    let r = copy_synced(&entry.path(), &tmp).and_then(|()| {
                        std::fs::rename(&tmp, &target)?;
                        crate::datadir::sync_dir(&self.root)
                    });
                    if r.is_err() {
                        remove(&tmp);
                    }
                    r
                }
            };
            done?;
            copied += 1;
        }
        Ok(copied)
    }

    /// Deletes every entry but those of `keep`, and any leftover temporary directory.
    pub fn evict(&self, keep: &[CacheKey]) {
        let keep: Vec<String> = keep.iter().map(CacheKey::dir_name).collect();
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == VERSION_FILE || keep.contains(&name) {
                continue;
            }
            remove(&entry.path());
        }
    }

    /// The most recently built entry that is not `current`'s: the previous build, which eviction
    /// keeps beside the current one (a revert to it is a hit).
    pub fn previous(&self, current: &CacheKey) -> Option<CacheKey> {
        let current = current.dir_name();
        let mut best: Option<(std::time::SystemTime, CacheKey)> = None;
        for entry in std::fs::read_dir(&self.root).ok()?.flatten() {
            if entry.file_name().to_string_lossy() == current {
                continue;
            }
            let index = entry.path().join(INDEX_FILE);
            let Ok(modified) = std::fs::metadata(&index).and_then(|m| m.modified()) else {
                continue;
            };
            let key = std::fs::read(&index)
                .ok()
                .and_then(|b| serde_json::from_slice::<Index>(&b).ok())
                .and_then(|i| i.key.to_key());
            if let Some(key) = key {
                if best.as_ref().is_none_or(|(t, _)| modified > *t) {
                    best = Some((modified, key));
                }
            }
        }
        best.map(|(_, k)| k)
    }

    /// Test-only: the next `put` fails with `kind` (a full disk, say).
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn fail_next_put(&self, kind: io::ErrorKind) {
        *self.fail_put.lock().unwrap_or_else(|e| e.into_inner()) = Some(kind);
    }

    /// Test-only: the directory of `key`'s entry.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn entry_dir(&self, key: &CacheKey) -> PathBuf {
        self.root.join(key.dir_name())
    }

    /// Test-only: the cache's root.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn root(&self) -> &Path {
        &self.root
    }
}

/// Copies the directory `from` (files and directories only) to `to`, each file synced.
fn copy_synced(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_synced(&entry.path(), &target)?;
        } else if kind.is_file() {
            write_synced(&target, &std::fs::read(entry.path())?)?;
        }
    }
    crate::datadir::sync_dir(to)
}

fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    io::Write::write_all(&mut f, bytes)?;
    f.sync_all()
}

fn remove(path: &Path) {
    let r = if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    if let Err(e) = r {
        log::warn!(target: "pidroid::jsbuild", "removing {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: u8) -> CacheKey {
        CacheKey {
            tree_hash: [n; 32],
            rolldown: "1.5.1".into(),
            quickjs: "0.15.0".into(),
            interface: 2,
        }
    }

    fn derived(tag: u8) -> Derived {
        Derived {
            api_stamp: format!("stamp-{tag}"),
            builtins: std::collections::BTreeMap::from([(
                "alpha".to_owned(),
                vec!["look".to_owned()],
            )]),
            ..Derived::default()
        }
    }

    fn build(tag: u8) -> CachedBuild {
        CachedBuild {
            entry: vec![tag; 40],
            chunks: vec![
                ("chunks/a-1.mjs".into(), vec![tag, 1, 2, 3, 4, 5, 6, 7, 8]),
                ("chunks/b-2.mjs".into(), vec![tag; 100]),
            ],
            derived: derived(tag),
        }
    }

    #[test]
    fn key_differs_when_any_part_differs() {
        let base = key(1);
        let variants = [
            CacheKey {
                tree_hash: [2; 32],
                ..base.clone()
            },
            CacheKey {
                rolldown: "1.5.2".into(),
                ..base.clone()
            },
            CacheKey {
                quickjs: "0.15.1".into(),
                ..base.clone()
            },
            CacheKey {
                interface: 3,
                ..base.clone()
            },
        ];
        let mut names = vec![base.dir_name()];
        for v in &variants {
            names.push(v.dir_name());
        }
        let unique: std::collections::BTreeSet<_> = names.iter().collect();
        assert_eq!(unique.len(), 5, "{names:?}");
        // The same key names the same directory, and a part moved between fields does not.
        assert_eq!(base.dir_name(), key(1).dir_name());
        let shifted = CacheKey {
            rolldown: "1.5.1.0.14".into(),
            quickjs: "0".into(),
            ..base.clone()
        };
        assert_ne!(base.dir_name(), shifted.dir_name());
    }

    #[test]
    fn put_get_round_trips() {
        let root = tempfile::tempdir().unwrap();
        let cache = BytecodeCache::open(&root.path().join("cache")).unwrap();
        assert!(cache.get(&key(1)).is_none());
        cache.put(&key(1), &build(7)).unwrap();
        assert_eq!(cache.get(&key(1)), Some(build(7)));
        assert!(cache.get(&key(2)).is_none());
        // A second open sees it; a put of the same key replaces it.
        let cache = BytecodeCache::open(&root.path().join("cache")).unwrap();
        assert_eq!(cache.get(&key(1)), Some(build(7)));
        cache.put(&key(1), &build(8)).unwrap();
        assert_eq!(cache.get(&key(1)), Some(build(8)));
        // An empty chunk list is a build too.
        let bare = CachedBuild {
            entry: vec![1; 9],
            chunks: vec![],
            derived: derived(1),
        };
        cache.put(&key(3), &bare).unwrap();
        assert_eq!(cache.get(&key(3)), Some(bare));
    }

    #[test]
    fn corrupt_file_is_a_miss_and_is_deleted() {
        for victim in [
            "entry.qbc",
            "chunks/0001.qbc",
            "index.json",
            "derived.json",
            "extra-chunk",
        ] {
            let root = tempfile::tempdir().unwrap();
            let cache = BytecodeCache::open(&root.path().join("cache")).unwrap();
            cache.put(&key(1), &build(7)).unwrap();
            let dir = cache.entry_dir(&key(1));
            match victim {
                "extra-chunk" => std::fs::write(dir.join("chunks/0002.qbc"), b"x").unwrap(),
                "index.json" => std::fs::write(dir.join(victim), b"{").unwrap(),
                _ => {
                    let mut bytes = std::fs::read(dir.join(victim)).unwrap();
                    bytes[3] ^= 1;
                    std::fs::write(dir.join(victim), bytes).unwrap();
                }
            }
            assert!(cache.get(&key(1)).is_none(), "{victim}");
            assert!(!dir.exists(), "{victim}: the damaged entry is deleted");
            // And it can be built again.
            cache.put(&key(1), &build(7)).unwrap();
            assert_eq!(cache.get(&key(1)), Some(build(7)));
        }
    }

    #[test]
    fn derived_json_is_in_the_cache_hash() {
        let root = tempfile::tempdir().unwrap();
        let cache = BytecodeCache::open(&root.path().join("cache")).unwrap();
        cache.put(&key(1), &build(7)).unwrap();
        let dir = cache.entry_dir(&key(1));
        // The entry holds what the build derived, and gives it back.
        let on_disk: Derived =
            serde_json::from_slice(&std::fs::read(dir.join("derived.json")).unwrap()).unwrap();
        assert_eq!(on_disk, derived(7));
        assert_eq!(cache.get(&key(1)).unwrap().derived, derived(7));
        // A byte changed (here a different, still valid, `derived.json`) is a miss, and the entry is deleted: the facts
        // the core trusts are exactly the ones it wrote.
        let other = serde_json::to_vec(&derived(9)).unwrap();
        std::fs::write(dir.join("derived.json"), other).unwrap();
        assert!(cache.get(&key(1)).is_none());
        assert!(!dir.exists());
        // A missing one is a miss too.
        cache.put(&key(1), &build(7)).unwrap();
        std::fs::remove_file(dir.join("derived.json")).unwrap();
        assert!(cache.get(&key(1)).is_none());
    }

    #[test]
    fn interrupted_put_leaves_no_entry() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("cache");
        let cache = BytecodeCache::open(&path).unwrap();
        // What a put that died before its rename leaves: a full-looking directory under a temp name.
        let half = path.join(format!("{}.0.tmp", key(1).dir_name()));
        std::fs::create_dir_all(half.join("chunks")).unwrap();
        std::fs::write(half.join("entry.qbc"), b"half").unwrap();
        assert!(cache.get(&key(1)).is_none());
        // The next open sweeps it.
        let cache = BytecodeCache::open(&path).unwrap();
        assert!(!half.exists());
        assert!(cache.get(&key(1)).is_none());
        // A failed put cleans up after itself, and leaves any older entry alone.
        cache.put(&key(1), &build(1)).unwrap();
        cache.fail_next_put(io::ErrorKind::StorageFull);
        assert_eq!(
            cache.put(&key(2), &build(2)).unwrap_err().kind(),
            io::ErrorKind::StorageFull
        );
        assert!(cache.get(&key(2)).is_none());
        assert_eq!(cache.get(&key(1)), Some(build(1)));
        let names: Vec<_> = std::fs::read_dir(&path)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().all(|n| !n.ends_with(".tmp")), "{names:?}");
    }

    #[test]
    fn evict_keeps_current_and_previous() {
        let root = tempfile::tempdir().unwrap();
        let cache = BytecodeCache::open(&root.path().join("cache")).unwrap();
        for n in [1, 2, 3] {
            cache.put(&key(n), &build(n)).unwrap();
            // Entries differ in age by more than a coarse filesystem clock.
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        assert_eq!(cache.previous(&key(3)), Some(key(2)));
        let keep = [key(3), cache.previous(&key(3)).unwrap()];
        cache.evict(&keep);
        assert!(cache.get(&key(1)).is_none());
        assert_eq!(cache.get(&key(2)), Some(build(2)));
        assert_eq!(cache.get(&key(3)), Some(build(3)));
        // The version file stays, so the directory still opens.
        BytecodeCache::open(&root.path().join("cache")).unwrap();
    }

    #[test]
    fn older_cache_layout_is_discarded() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("cache");
        let cache = BytecodeCache::open(&path).unwrap();
        assert_eq!(
            std::fs::read_to_string(path.join("version")).unwrap(),
            CACHE_VERSION.to_string()
        );
        cache.put(&key(1), &build(1)).unwrap();
        drop(cache);
        // A cache of another layout opens as a new, empty one of this layout.
        std::fs::write(path.join("version"), "0").unwrap();
        let cache = BytecodeCache::open(&path).unwrap();
        assert_eq!(
            std::fs::read_to_string(path.join("version")).unwrap(),
            CACHE_VERSION.to_string()
        );
        assert_eq!(cache.get(&key(1)), None);
        assert_eq!(
            std::fs::read_dir(&path).unwrap().count(),
            1,
            "only the version file"
        );
        // So does a directory with content and no version (a discard that was interrupted).
        let odd = root.path().join("odd");
        std::fs::create_dir_all(odd.join("something")).unwrap();
        BytecodeCache::open(&odd).unwrap();
        assert!(!odd.join("something").exists());
        assert_eq!(
            std::fs::read_to_string(odd.join("version")).unwrap(),
            CACHE_VERSION.to_string()
        );
    }
}
