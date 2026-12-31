//! Whole npm packages, stored by the integrity hash of their compressed file
//! (`docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md`). The registry and
//! everything it sends are untrusted.

mod build;
mod facts;
mod fetch;
mod lock;
mod memory;
mod npm_lock;
mod resolve;
mod store;
mod summary;

use std::fs::File;
use std::io::{self, Read, Write as _};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use pidroid_convert_wire::{read_record, UnpackRecord, COMPLETE};
use sha2::{Digest as _, Sha512};

use self::fetch::write_failed;
use self::store::{Meta, Staging};
use crate::broker::{Broker, JobScope, UserJob};
use crate::convert::{Converter, Op, Watched};
use crate::egress::PrivateFetch;
use crate::staged::{TreeWriter, WriteError};

pub use build::{build, memory_reason, Consumer, PackagesBuildError, BUILD_STALL, MAX_BUILT_FILE};
pub use facts::{registry_facts, Facts, RegistryFact, RECENT_DAYS};
pub use fetch::{download, Reason, STALL};
pub use lock::{name_ok, tarball_url, CheckedEntry, Integrity, LockEntry, LockError, REGISTRY};
pub use memory::{recorded_builds, BuildMemory, BuildOutcome};
pub use npm_lock::{
    made_from, package_of, target, Declared, Lock, LockedPackage, NpmLockError, LOCK_FILE,
};
pub use resolve::{resolve_registry, resolve_stored, FromStore, ResolveError, Wanted, FETCHES};
pub(crate) use store::tarball_in;
pub use store::{PackageStore, StoredPackage, STORE_FORMAT};
pub use summary::{summarize, PackagesSummary};

/// What [`add`] downloads and unpacks with.
pub struct FetchEnv {
    pub broker: Arc<Broker>,
    pub fetch: PrivateFetch,
    pub converter: Arc<dyn Converter>,
}

/// The package [`add`] is about to store.
pub struct Progress {
    /// `name@version`.
    pub package: String,
    /// How many of `total` are stored already by this call.
    pub done: usize,
    pub total: usize,
}

/// Which package could not be stored, and why.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Could not add {package}: {reason}.")]
pub struct PackageError {
    /// `name@version`.
    pub package: String,
    pub reason: Reason,
}

fn label(entry: &CheckedEntry) -> String {
    format!("{}@{}", entry.name, entry.version)
}

fn failed(entry: &CheckedEntry, reason: Reason) -> PackageError {
    PackageError {
        package: label(entry),
        reason,
    }
}

fn another_package() -> Reason {
    Reason::Refused("its file holds another package".into())
}

/// Stores every entry not already stored, downloading under one user job over exactly their
/// addresses. Stops at the first failure; packages already committed stay. Dropping the future
/// stops the download or the unpacking, and the package in hand is not stored.
pub async fn add(
    store: &Arc<PackageStore>,
    env: &FetchEnv,
    entries: &[CheckedEntry],
    progress: &(dyn Fn(Progress) + Send + Sync),
) -> Result<(), PackageError> {
    let mut missing: Vec<&CheckedEntry> = Vec::new();
    for entry in entries {
        match store.get(&entry.integrity) {
            // The hash names one file, so the lock is wrong about what is in it.
            Some(found) if (&found.name, &found.version) != (&entry.name, &entry.version) => {
                return Err(failed(entry, another_package()));
            }
            Some(_) => {}
            None if missing.iter().any(|m| m.integrity == entry.integrity) => {}
            None => missing.push(entry),
        }
    }
    let Some(&first) = missing.first() else {
        return Ok(());
    };
    let job = user_job(&env.broker, &missing).map_err(|e| failed(first, Reason::Io(e)))?;
    for (done, &entry) in missing.iter().enumerate() {
        progress(Progress {
            package: label(entry),
            done,
            total: missing.len(),
        });
        add_one(store, env, &job, entry)
            .await
            .map_err(|reason| failed(entry, reason))?;
    }
    Ok(())
}

/// A user job that may get these tarballs and nothing else.
fn user_job(broker: &Arc<Broker>, entries: &[&CheckedEntry]) -> Result<UserJob, String> {
    let pages: Vec<_> = entries.iter().map(|e| ("GET", e.url.clone())).collect();
    // A job names a folder; nothing is written to this one.
    let scope = JobScope::new(&pages, "/workspace/.package-job", false).map_err(|e| e.0)?;
    broker.user_job(scope).map_err(|e| e.to_string())
}

/// Sets its flag when dropped.
#[derive(Default)]
pub(crate) struct StopOnDrop(Arc<AtomicBool>);

impl StopOnDrop {
    pub(crate) fn flag(&self) -> Arc<AtomicBool> {
        self.0.clone()
    }
}

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Stores `entry` from the compressed file a restore brought, with no network; `false` when there is none, or it is
/// not the file the entry names. It is hashed again, and removed once stored or found to be wrong. Blocking.
pub(crate) fn add_incoming(
    store: &PackageStore,
    converter: &dyn Converter,
    entry: &CheckedEntry,
    stop: &AtomicBool,
) -> Result<bool, Reason> {
    let incoming = store.incoming(&entry.integrity);
    let mut from = match File::open(&incoming) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(write_failed(e)),
    };
    let staging = store.staging().map_err(write_failed)?;
    let tarball = staging.tarball();
    let mut to = File::create_new(&tarball).map_err(write_failed)?;
    let folder = tarball.parent().unwrap_or(&tarball);
    let mut hash = Sha512::new();
    let mut piece = vec![0; 64 * 1024];
    loop {
        if stop.load(Ordering::SeqCst) {
            return Err(Reason::Stopped);
        }
        let read = from.read(&mut piece).map_err(write_failed)?;
        if read == 0 {
            break;
        }
        let _room = store
            .disk()
            .claim(folder, read as u64)
            .map_err(write_failed)?;
        to.write_all(&piece[..read]).map_err(write_failed)?;
        hash.update(&piece[..read]);
    }
    let right = Integrity::of(hash.finalize().into()) == entry.integrity;
    if right {
        unpack(store, converter, entry, staging, stop)?;
    }
    if let Err(e) = std::fs::remove_file(&incoming) {
        log::warn!(target: "pidroid::packages", "removing a restored package file: {e}");
    }
    Ok(right)
}

async fn add_one(
    store: &Arc<PackageStore>,
    env: &FetchEnv,
    job: &UserJob,
    entry: &CheckedEntry,
) -> Result<(), Reason> {
    let stop = StopOnDrop(Arc::default());
    let restored = {
        let (store, converter, entry, stopped) = (
            store.clone(),
            env.converter.clone(),
            entry.clone(),
            stop.flag(),
        );
        tokio::task::spawn_blocking(move || add_incoming(&store, &*converter, &entry, &stopped))
            .await
            .map_err(|e| Reason::Io(e.to_string()))??
    };
    if restored {
        return Ok(());
    }
    let staging = store.staging().map_err(write_failed)?;
    download(&env.fetch, job, entry, &staging.tarball(), store.disk()).await?;
    let (store, converter, entry, stopped) = (
        store.clone(),
        env.converter.clone(),
        entry.clone(),
        stop.0.clone(),
    );
    // The staging folder goes with the thread, which removes it if it does not commit it.
    tokio::task::spawn_blocking(move || unpack(&store, &*converter, &entry, staging, &stopped))
        .await
        .map_err(|e| Reason::Io(e.to_string()))?
}

fn not_unpacked() -> Reason {
    Reason::Refused("it could not be unpacked".into())
}

/// What a failed read of the converter's output means.
fn read_failed(e: io::Error, stop: &AtomicBool) -> Reason {
    if stop.load(Ordering::SeqCst) {
        Reason::Stopped
    } else if e.kind() == io::ErrorKind::TimedOut {
        Reason::Stalled
    } else {
        log::warn!(target: "pidroid::packages", "unpacking: {e}");
        not_unpacked()
    }
}

/// Unpacks the downloaded tarball in `staging` and commits it, if it holds `entry`'s package.
fn unpack(
    store: &PackageStore,
    converter: &dyn Converter,
    entry: &CheckedEntry,
    staging: Staging,
    stop: &AtomicBool,
) -> Result<(), Reason> {
    let tgz = File::open(staging.tarball()).map_err(write_failed)?;
    // Ends at `stop` even while the converter says nothing.
    let mut out = Watched::open(
        converter,
        Op::Unpack,
        Box::new(tgz),
        STALL,
        None,
        Some(stop),
    )
    .map_err(|e| {
        log::warn!(target: "pidroid::packages", "unpacking: {e}");
        not_unpacked()
    })?;
    let mut writer = TreeWriter::new(staging.files(), store.disk().clone());
    std::fs::create_dir(staging.files()).map_err(write_failed)?;
    let mut bytes = 0;
    loop {
        match read_record(&mut out).map_err(|e| read_failed(e, stop))? {
            UnpackRecord::File { path, size } => {
                bytes += writer.file(&path, size, &mut out).map_err(|e| match e {
                    WriteError::BadPath(p) => Reason::Refused(format!(
                        "it holds a path that cannot be used ({})",
                        shown(&p)
                    )),
                    WriteError::Exists(p) => {
                        Reason::Refused(format!("it names a file twice ({})", shown(&p)))
                    }
                    WriteError::StorageFull => Reason::StorageFull,
                    WriteError::Short => not_unpacked(),
                    WriteError::Source(e) => read_failed(e, stop),
                    WriteError::Io(e) => Reason::Io(e.to_string()),
                })?;
            }
            last => {
                // Only a converter that finished says so.
                let mut status = [0];
                out.read_exact(&mut status)
                    .map_err(|e| read_failed(e, stop))?;
                let (name, version) = match last {
                    UnpackRecord::Done { name, version } if status == [COMPLETE] => (name, version),
                    UnpackRecord::Refused(why) if status == [COMPLETE] => {
                        return Err(Reason::Refused(shown(&why)));
                    }
                    _ => return Err(not_unpacked()),
                };
                if (&name, &version) != (&entry.name, &entry.version) {
                    return Err(another_package());
                }
                if stop.load(Ordering::SeqCst) {
                    return Err(Reason::Stopped);
                }
                let meta = Meta {
                    format: STORE_FORMAT,
                    name,
                    version,
                    bytes,
                };
                return store
                    .commit(staging, &entry.integrity, meta)
                    .map_err(write_failed);
            }
        }
    }
}

/// Text from the converter or the tarball, without control characters.
fn shown(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}
