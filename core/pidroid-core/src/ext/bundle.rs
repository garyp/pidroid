//! The builds of installed versions that run with packages of their own: one folder each,
//! `<data>/ext-builds/<name>/<version>/{build.json, *.mjs}`, made from the version's files and the package store with no
//! network. A build is derived data: it is checked on every load, and made again when it is gone, altered or of another
//! PiDroid.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use pidroid_bundle::BuildRequest;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::loader::{prepare_built, Prepared, NODE_PATH};
use super::snapshot::snapshot_key;
use super::store::{hex, ExtensionVersion};
use super::{ExtTests, Manifest, Snapshot, TestError, TestReport};
use crate::convert::Converter;
use crate::jsbuild::packages::{
    add_incoming, build, memory_reason, package_of, CheckedEntry, Consumer, Declared, Lock,
    PackageStore, PackagesBuildError, StopOnDrop, LOCK_FILE,
};
use crate::jsbuild::BaseTree;

/// The format of `build.json`; a build of another is made again.
const FORMAT: u32 = 1;
const META: &str = "build.json";
/// Where builds are made, beside the extensions' folders: no extension's name starts with a dot.
const STAGING: &str = ".staging";
/// The test module's file in a build.
const TEST: &str = "test.mjs";

/// `build.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildMeta {
    pub format: u32,
    /// The digest of the files it was built from.
    pub digest: String,
    /// The API stamp of the PiDroid that built it.
    pub api_stamp: String,
    pub entries: Vec<String>,
    pub test: Option<String>,
    /// Each built file's SHA-256.
    pub files: BTreeMap<String, String>,
}

/// What a build is made with.
#[derive(Clone)]
pub struct BuildDeps {
    /// `None` when it could not be opened: nothing with packages can then be downloaded or built.
    pub packages: Option<Arc<PackageStore>>,
    pub base: Arc<BaseTree>,
    pub converter: Arc<dyn Converter>,
}

impl BuildDeps {
    pub(crate) fn package_store(&self) -> Result<&Arc<PackageStore>, BuildFail> {
        self.packages
            .as_ref()
            .ok_or_else(|| BuildFail::Later("The package store could not be opened.".into()))
    }
}

/// Why there is no build.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BuildFail {
    /// The version's own fault: building the same files again gives the same answer.
    #[error("{0}")]
    Version(String),
    /// Too little memory was free to build the packages.
    #[error("{}", memory_reason(*needed, *free, *started))]
    Memory {
        needed: u64,
        free: u64,
        started: bool,
    },
    /// Not its fault: a package is not stored, or storage or the converter gave out.
    #[error("{0}")]
    Later(String),
}

impl From<PackagesBuildError> for BuildFail {
    fn from(e: PackagesBuildError) -> Self {
        match e {
            PackagesBuildError::Refused(_) | PackagesBuildError::TooLarge { .. } => {
                Self::Version(e.to_string())
            }
            PackagesBuildError::Memory {
                needed,
                free,
                started,
            } => Self::Memory {
                needed,
                free,
                started,
            },
            _ => Self::Later(e.to_string()),
        }
    }
}

fn later(e: io::Error) -> BuildFail {
    BuildFail::Later(e.to_string())
}

/// A build made and not yet kept; dropped, it is removed.
pub struct Staged {
    dir: tempfile::TempDir,
    meta: BuildMeta,
}

/// The names of the packages PiDroid provides itself, which no build downloads or bundles.
pub fn shared_packages() -> BTreeSet<String> {
    let derived = crate::jsbuild::derived::current();
    let map = &derived.import_map;
    map.specs
        .keys()
        .chain(map.test.keys())
        .map(|spec| package_of(spec).to_owned())
        .collect()
}

/// What a build of `m`'s files imports from PiDroid: each spec and its export names.
fn shared_specs(test: bool) -> BTreeMap<String, Vec<String>> {
    let derived = crate::jsbuild::derived::current();
    let map = &derived.import_map;
    let mut shared = map.specs.clone();
    if test {
        shared.extend(map.test.clone());
    }
    if let Some(names) = shared.get_mut(NODE_PATH) {
        names.push("default".into());
    }
    shared
}

/// Whether the `package.json` among `files` asks for a package PiDroid does not provide.
pub(crate) fn needs_packages(files: &BTreeMap<String, Vec<u8>>) -> bool {
    files
        .get("package.json")
        .and_then(|bytes| Declared::parse(bytes).ok())
        .is_some_and(|declared| declared.needs_packages(&shared_packages()))
}

/// What the extension in `files` asks for and what its lock brings; `None` when it needs no packages. The error says
/// what is wrong with the two files.
pub(crate) fn locked(
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<Option<(Declared, Lock)>, String> {
    let shared = shared_packages();
    let manifest = files
        .get("package.json")
        .ok_or("there is no `package.json`")?;
    let declared = Declared::parse(manifest).map_err(|e| e.to_string())?;
    if !declared.needs_packages(&shared) {
        return Ok(None);
    }
    let lock = files.get(LOCK_FILE).ok_or_else(|| {
        format!("`package.json` asks for packages and there is no `{LOCK_FILE}`.")
    })?;
    let lock = Lock::parse(lock, &declared, &shared).map_err(|e| e.to_string())?;
    Ok(Some((declared, lock)))
}

/// How a proposal is tested ([`test_proposal`]).
pub(crate) enum Tested {
    /// It needs no packages: it is tested from its files.
    Files,
    /// Every package was stored: this is the run of its build.
    Built(Result<TestReport, TestError>),
    /// A package has still to be downloaded, so its tests run once the user has allowed that.
    AfterDownload,
}

/// Tests the proposed `snap` if it has packages and every one of them is stored, on a build that is not kept.
pub(crate) async fn test_proposal(
    tests: &ExtTests,
    builds: ExtBuilds,
    deps: BuildDeps,
    snap: Snapshot,
) -> Result<Tested, BuildFail> {
    // Ends the build when this future is dropped.
    let stop = StopOnDrop::default();
    let stopped = stop.flag();
    let prepared = tokio::task::spawn_blocking(move || {
        let Some((_, lock)) = locked(&snap.files).map_err(BuildFail::Version)? else {
            return Ok::<_, BuildFail>(Err(Tested::Files));
        };
        let packages = deps.package_store()?;
        if lock
            .entries()
            .iter()
            .any(|e| packages.get(&e.integrity).is_none())
        {
            return Ok(Err(Tested::AfterDownload));
        }
        let m = snap.manifest().map_err(BuildFail::Version)?;
        let staged = builds.make(&deps, &snap, &m, &stopped)?;
        Ok(Ok(builds.load_staged(&staged, &snap, &m)?))
    })
    .await
    .map_err(|e| BuildFail::Later(format!("building it panicked: {e}")))??;
    match prepared {
        Ok(prepared) => Ok(Tested::Built(tests.run_built(prepared).await)),
        Err(tested) => Ok(tested),
    }
}

fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// The builds of one data directory.
#[derive(Debug, Clone)]
pub struct ExtBuilds {
    dir: PathBuf,
}

impl ExtBuilds {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn of(&self, name: &str, version: &str) -> PathBuf {
        self.dir.join(name).join(version)
    }

    /// Builds `snap`, whose manifest is `m`, with the stored packages its lock names. Blocking.
    pub fn make(
        &self,
        deps: &BuildDeps,
        snap: &Snapshot,
        m: &Manifest,
        stop: &AtomicBool,
    ) -> Result<Staged, BuildFail> {
        let (_, lock) = locked(&snap.files)
            .map_err(BuildFail::Version)?
            .ok_or_else(|| BuildFail::Version("it needs no packages".into()))?;
        // Skill files are not extension code, and the lock is not part of it.
        let roots: Vec<String> = super::skills::extension_skills(snap, m)
            .map_err(BuildFail::Version)?
            .roots()
            .into_iter()
            .map(|r| format!("{r}/"))
            .collect();
        let files: BTreeMap<String, Vec<u8>> = snap
            .files
            .iter()
            .filter(|(path, _)| {
                *path != LOCK_FILE && !roots.iter().any(|r| path.starts_with(r.as_str()))
            })
            .map(|(path, bytes)| (path.clone(), bytes.clone()))
            .collect();
        let test = Some(snapshot_key(&m.test).to_string()).filter(|t| !t.is_empty());
        let consumer = Consumer {
            files: &files,
            request: BuildRequest {
                entries: m
                    .entries
                    .iter()
                    .map(|e| snapshot_key(e).to_string())
                    .collect(),
                shared: shared_specs(test.is_some()),
                test,
            },
            lock: &lock,
        };
        let packages = deps.package_store()?;
        for entry in lock.entries() {
            if packages.get(&entry.integrity).is_none() {
                add_incoming(packages, &*deps.converter, &entry, stop).map_err(|e| {
                    BuildFail::Later(format!(
                        "Could not add {}@{}: {e}.",
                        entry.name, entry.version
                    ))
                })?;
            }
        }
        let base = deps.base.load_tree_verified().map_err(later)?;
        let staging = self.dir.join(STAGING);
        fs::create_dir_all(&staging).map_err(later)?;
        let dir = tempfile::tempdir_in(&staging).map_err(later)?;
        let names = build(
            packages,
            &base,
            &*deps.converter,
            &consumer,
            dir.path(),
            stop,
            // `<data>/ext-builds`, so its parent is the data directory.
            self.dir.parent().unwrap_or(&self.dir),
        )?;
        // The entries are `e0.mjs`, `e1.mjs`, …, in the manifest's order.
        let meta = BuildMeta {
            format: FORMAT,
            digest: hex(&snap.digest()),
            api_stamp: super::api_stamp(),
            entries: (0..m.entries.len()).map(|i| format!("e{i}.mjs")).collect(),
            test: consumer.request.test.as_ref().map(|_| TEST.to_string()),
            files: names
                .into_iter()
                .map(|name| {
                    let bytes = fs::read(dir.path().join(&name))?;
                    Ok((name, sha256(&bytes)))
                })
                .collect::<io::Result<_>>()
                .map_err(later)?,
        };
        let json = serde_json::to_vec(&meta).map_err(|e| BuildFail::Later(e.to_string()))?;
        fs::write(dir.path().join(META), json).map_err(later)?;
        Ok(Staged { dir, meta })
    }

    /// Makes `staged` the build of `name` `version`, once all of it is on the disk.
    pub fn keep(&self, staged: Staged, name: &str, version: &str) -> io::Result<()> {
        crate::export::sync_tree(staged.dir.path())?;
        let to = self.of(name, version);
        let parent = self.dir.join(name);
        fs::create_dir_all(&parent)?;
        match fs::remove_dir_all(&to) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        fs::rename(staged.dir.path(), &to)?;
        // Renamed away: there is nothing left to remove.
        let _ = staged.dir.keep();
        crate::datadir::sync_dir(&parent)
    }

    /// The build in `dir` of the files of `digest`, its files as read and checked.
    fn read(dir: &Path, digest: &str) -> Option<(BuildMeta, BTreeMap<String, String>)> {
        let meta: BuildMeta = serde_json::from_slice(&fs::read(dir.join(META)).ok()?).ok()?;
        if meta.format != FORMAT || meta.digest != digest || meta.api_stamp != super::api_stamp() {
            return None;
        }
        let mut js = BTreeMap::new();
        for (name, hash) in &meta.files {
            if name.contains(['/', '\\']) {
                return None;
            }
            let bytes = fs::read(dir.join(name)).ok()?;
            if sha256(&bytes) != *hash {
                return None;
            }
            js.insert(name.clone(), String::from_utf8(bytes).ok()?);
        }
        meta.entries
            .iter()
            .chain(&meta.test)
            .all(|f| js.contains_key(f))
            .then_some((meta, js))
    }

    /// Whether `v` has a build this PiDroid can load.
    pub fn current(&self, v: &ExtensionVersion) -> bool {
        Self::read(&self.of(&v.name, &v.version), &v.digest).is_some()
    }

    /// The locked packages `v`, whose files are `snap`, lacks before it can be built: none when it has a build.
    /// Blocking.
    pub(crate) fn lacking(
        &self,
        packages: &PackageStore,
        v: &ExtensionVersion,
        snap: &Snapshot,
    ) -> Vec<CheckedEntry> {
        if !v.bundled || self.current(v) {
            return Vec::new();
        }
        let Ok(Some((_, lock))) = locked(&snap.files) else {
            return Vec::new();
        };
        let mut entries = lock.entries();
        entries.retain(|e| packages.get(&e.integrity).is_none());
        entries
    }

    /// The kept build of `v`, whose files are `snap` and manifest `m`. Blocking.
    pub fn load(
        &self,
        v: &ExtensionVersion,
        snap: &Snapshot,
        m: &Manifest,
    ) -> Result<Prepared, BuildFail> {
        let (meta, js) = Self::read(&self.of(&v.name, &v.version), &v.digest)
            .ok_or_else(|| BuildFail::Later("its build is not there".into()))?;
        Ok(prepare_built(snap, m, js, meta.entries, meta.test))
    }

    /// [`ExtBuilds::load`] of a build not yet kept.
    pub fn load_staged(
        &self,
        staged: &Staged,
        snap: &Snapshot,
        m: &Manifest,
    ) -> Result<Prepared, BuildFail> {
        let (meta, js) = Self::read(staged.dir.path(), &staged.meta.digest)
            .ok_or_else(|| BuildFail::Later("its build is not there".into()))?;
        Ok(prepare_built(snap, m, js, meta.entries, meta.test))
    }

    /// Removes the build of `name` `version`, or with `None` every build of `name`. What cannot be removed now goes
    /// at the next [`ExtBuilds::sweep`].
    pub fn remove(&self, name: &str, version: Option<&str>) {
        let path = match version {
            Some(v) => self.of(name, v),
            None => self.dir.join(name),
        };
        match fs::remove_dir_all(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                log::warn!(target: "pidroid::ext", "removing {}: {e}", path.display());
            }
            _ => {}
        }
        if version.is_some() {
            let _ = fs::remove_dir(self.dir.join(name));
        }
    }

    /// Removes what an earlier process left unfinished, and every build not of a version in `keep`.
    pub fn sweep(&self, keep: &BTreeSet<(String, String)>) {
        let names = |dir: &Path| -> Vec<String> {
            fs::read_dir(dir)
                .into_iter()
                .flatten()
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .collect()
        };
        for name in names(&self.dir) {
            if name == STAGING || !keep.iter().any(|(n, _)| *n == name) {
                self.remove(&name, None);
                continue;
            }
            for version in names(&self.dir.join(&name)) {
                if !keep.contains(&(name.clone(), version.clone())) {
                    self.remove(&name, Some(&version));
                }
            }
        }
    }
}
