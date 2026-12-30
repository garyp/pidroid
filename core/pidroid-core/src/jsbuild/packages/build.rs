//! Building a consumer's files with the packages its lock names: the converter's input made from the store and the
//! installed base, and its output written to a folder. Every package file and everything the converter returns are
//! untrusted.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write as _};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use pidroid_bundle::{BuildRequest, Tree, BUILD_REQUEST};
use pidroid_convert_wire::{decode_bundle_to_dir, DecodeError};

use super::memory::{record_build, BuildMemory, BuildOutcome};
use super::{Lock, PackageStore};
use crate::convert::{BundleError, BundleInput, Converter, NO_STORAGE, TIMED_OUT};

/// The most one built file may be: what a runtime frame carries to the engine. A temporary limit of PiDroid's own,
/// not of the phone's; it goes once the runtime takes a built file in pieces.
pub const MAX_BUILT_FILE: u64 = (pidroid_runtime::wire::MAX_FRAME_BYTES - 4096) as u64;

/// The longest a build may give no output.
pub const BUILD_STALL: Duration = Duration::from_secs(120);

/// What the base gives a build: the Node shims and the packages they import.
const FROM_BASE: [&str; 6] = [
    "src/node-shims/",
    "node_modules/buffer/",
    "node_modules/base64-js/",
    "node_modules/ieee754/",
    "node_modules/path-browserify/",
    "node_modules/@noble/hashes/",
];

/// Files of a package that no build reads.
const LEFT_OUT: [&str; 5] = [".d.ts", ".d.mts", ".d.cts", ".map", ".md"];

/// What is built.
pub struct Consumer<'a> {
    /// Its own files, by path.
    pub files: &'a BTreeMap<String, Vec<u8>>,
    pub request: BuildRequest,
    pub lock: &'a Lock,
}

/// Why a build of packages had too little memory, in the words of the user's screens.
pub fn memory_reason(needed: u64, free: u64, started: bool) -> String {
    let (needed, free) = (memory_size(needed, true), memory_size(free, false));
    match started {
        false => {
            format!("Its packages need about {needed} of memory to build, and {free} is free.")
        }
        true => format!(
            "Building its packages ran out of memory: they were expected to need about {needed}, and {free} was free."
        ),
    }
}

/// `bytes` of memory as the user reads it: in MB, and in GB above 1,024 MB. A need is rounded `up`, so that rounding
/// never makes what is free look like enough.
fn memory_size(bytes: u64, up: bool) -> String {
    let round = |n: u64, by: u64| match up {
        true => n.div_ceil(by),
        false => n / by,
    };
    let mb = round(bytes, 1_000_000);
    if mb <= 1024 {
        return format!("{mb} MB");
    }
    let tenths = round(mb.saturating_mul(10), 1024);
    format!("{}.{} GB", tenths / 10, tenths % 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_is_given_in_gb_above_1024_mb() {
        assert_eq!(
            memory_reason(3_526_300_000, 599_700_000, false),
            "Its packages need about 3.5 GB of memory to build, and 599 MB is free."
        );
        assert_eq!(memory_size(1_024_000_000, true), "1024 MB");
        assert_eq!(memory_size(1_025_000_000, false), "1.0 GB");
    }
}

/// Why [`build`] made nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PackagesBuildError {
    /// `name@version` of a locked package that is not stored.
    #[error("{0} is not downloaded.")]
    Missing(String),
    /// The code does not build: the converter's text.
    #[error("{0}")]
    Refused(String),
    #[error("{}", memory_reason(*needed, *free, *started))]
    Memory {
        needed: u64,
        free: u64,
        /// The build was started and the converter died under its limit; else it was not tried.
        started: bool,
    },
    /// A built file over [`MAX_BUILT_FILE`].
    #[error(
        "One built file is {} MB; PiDroid loads at most {} MB.",
        bytes.div_ceil(1 << 20),
        MAX_BUILT_FILE.div_ceil(1 << 20)
    )]
    TooLarge { bytes: u64 },
    #[error("There is not enough free storage to build the packages.")]
    StorageFull,
    #[error("Building ran out of time.")]
    TimedOut,
    #[error("Stopped.")]
    Stopped,
    /// Not the code's fault: it may build when asked again.
    #[error("The packages could not be built: {0}.")]
    Unavailable(String),
}

fn io_failed(e: io::Error) -> PackagesBuildError {
    match e.kind() {
        io::ErrorKind::StorageFull => PackagesBuildError::StorageFull,
        _ => PackagesBuildError::Unavailable(e.to_string()),
    }
}

/// The converter's input, a tar written to a file.
struct Input<'a> {
    tar: tar::Builder<BufWriter<File>>,
    path: &'a Path,
    store: &'a PackageStore,
}

impl Input<'_> {
    fn add(&mut self, name: &str, size: u64, data: impl Read) -> Result<(), PackagesBuildError> {
        // Its header and padding too.
        let _room = self
            .store
            .disk()
            .claim(self.path, size.saturating_add(1024))
            .map_err(io_failed)?;
        let mut header = tar::Header::new_gnu();
        header.set_size(size);
        header.set_mode(0o644);
        header.set_entry_type(tar::EntryType::Regular);
        self.tar
            .append_data(&mut header, name, data)
            .map_err(io_failed)
    }

    fn bytes(&mut self, name: &str, data: &[u8]) -> Result<(), PackagesBuildError> {
        self.add(name, data.len() as u64, data)
    }

    /// Adds the files of the package in `dir` under `place`; returns their bytes.
    fn package(&mut self, dir: &Path, place: &str) -> Result<u64, PackagesBuildError> {
        let mut entries = std::fs::read_dir(dir)
            .and_then(Iterator::collect::<io::Result<Vec<_>>>)
            .map_err(io_failed)?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        let mut bytes = 0;
        for entry in entries {
            let name = entry.file_name();
            // The store holds only names that came from a tar's UTF-8 paths.
            let Some(name) = name.to_str() else { continue };
            let at = format!("{place}/{name}");
            if entry.file_type().map_err(io_failed)?.is_dir() {
                bytes += self.package(&entry.path(), &at)?;
            } else if !LEFT_OUT.iter().any(|suffix| name.ends_with(suffix)) {
                let file = File::open(entry.path()).map_err(io_failed)?;
                let size = file.metadata().map_err(io_failed)?.len();
                self.add(&at, size, file.take(size))?;
                bytes += size;
            }
        }
        Ok(bytes)
    }
}

/// Writes the build of `consumer` into the empty folder `to` and returns the built files' names, the entry first. On a
/// failure the caller removes what `to` holds. A build that was limited to the free memory is recorded in the data
/// directory `data` ([`super::recorded_builds`]). Blocking.
pub fn build(
    store: &PackageStore,
    base: &Tree,
    converter: &dyn Converter,
    consumer: &Consumer<'_>,
    to: &Path,
    stop: &AtomicBool,
    data: &Path,
) -> Result<Vec<String>, PackagesBuildError> {
    let stopped = || match stop.load(Ordering::SeqCst) {
        true => Err(PackagesBuildError::Stopped),
        false => Ok(()),
    };
    stopped()?;
    let packages = consumer
        .lock
        .packages
        .iter()
        .map(|locked| {
            let entry = &locked.entry;
            store
                .get(&entry.integrity)
                .filter(|p| (&p.name, &p.version) == (&entry.name, &entry.version))
                .map(|p| (&locked.place, p.files))
                .ok_or_else(|| {
                    PackagesBuildError::Missing(format!("{}@{}", entry.name, entry.version))
                })
        })
        .collect::<Result<Vec<_>, _>>()?;

    // Removed, with all that is made in it, when this returns.
    let work = store.staging().map_err(io_failed)?;
    let tar_path = work.path().join("input.tar");
    let mut input = Input {
        tar: tar::Builder::new(BufWriter::new(File::create(&tar_path).map_err(io_failed)?)),
        path: &tar_path,
        store,
    };
    let request = serde_json::to_vec(&consumer.request)
        .map_err(|e| PackagesBuildError::Unavailable(e.to_string()))?;
    input.bytes(BUILD_REQUEST, &request)?;
    for (path, data) in &base.files {
        if path == "build-config.json" || FROM_BASE.iter().any(|p| path.starts_with(p)) {
            input.bytes(path, data)?;
        }
    }
    for (path, data) in consumer.files {
        // What is under `node_modules/` is what the lock names, and nothing else.
        if !path.starts_with("node_modules/") {
            input.bytes(&format!("ext/{path}"), data)?;
        }
    }
    let mut set_bytes = 0;
    for (place, files) in &packages {
        stopped()?;
        set_bytes += input.package(files, &format!("ext/{place}"))?;
    }
    input
        .tar
        .into_inner()
        .and_then(|mut w| w.flush())
        .map_err(io_failed)?;

    let tar = File::open(&tar_path).map_err(io_failed)?;
    let size = BundleInput {
        bytes: tar.metadata().map_err(io_failed)?.len(),
        // A build with packages is limited to the free memory, however small they are.
        set_bytes: set_bytes.max(1),
    };
    let wire = work.path().join("output");
    let streamed = converter.bundle_measured(
        Box::new(tar),
        size,
        &wire,
        store.disk(),
        BUILD_STALL,
        Some(stop),
    );
    let mut peak = None;
    let built = streamed
        .result
        .map_err(|e| match e {
            BundleError::Refused(why) => PackagesBuildError::Refused(why),
            BundleError::Memory {
                needed,
                free,
                started,
            } => PackagesBuildError::Memory {
                needed,
                free,
                started,
            },
            BundleError::Stopped => PackagesBuildError::Stopped,
            BundleError::Unavailable(why) if why == TIMED_OUT => PackagesBuildError::TimedOut,
            BundleError::Unavailable(why) if why == NO_STORAGE => PackagesBuildError::StorageFull,
            BundleError::Unavailable(why) => PackagesBuildError::Unavailable(why),
            e @ BundleError::Killed => PackagesBuildError::Unavailable(e.to_string()),
        })
        .and_then(|length| split(store, &wire, length, to))
        .map(|(names, grew)| {
            peak = Some(grew).filter(|grew| *grew > 0);
            names
        });
    if let Some(limit) = streamed.memory {
        let outcome = match &built {
            Ok(_) => BuildOutcome::Built,
            Err(PackagesBuildError::Memory { started: false, .. }) => BuildOutcome::NotStarted,
            Err(PackagesBuildError::Memory { started: true, .. }) => BuildOutcome::RanOut,
            Err(PackagesBuildError::Stopped) => BuildOutcome::Stopped,
            Err(_) => BuildOutcome::Failed,
        };
        record_build(
            data,
            BuildMemory {
                at_ms: crate::policy::now_ms(),
                input_bytes: size.bytes,
                set_bytes,
                needed_bytes: limit.needed,
                free_bytes: limit.free,
                peak_bytes: peak,
                outcome,
            },
        );
    }
    built
}

/// Writes the built files of the converter's output `wire`, of `length` bytes, into `to`: their names, and the most the
/// converter's memory grew by.
fn split(
    store: &PackageStore,
    wire: &Path,
    length: u64,
    to: &Path,
) -> Result<(Vec<String>, u64), PackagesBuildError> {
    let _room = store.disk().claim(to, length).map_err(io_failed)?;
    let mut wire = BufReader::new(File::open(wire).map_err(io_failed)?);
    match decode_bundle_to_dir(&mut wire, to, MAX_BUILT_FILE) {
        Ok(Ok(built)) => Ok(built),
        Ok(Err(why)) => Err(PackagesBuildError::Refused(why)),
        Err(DecodeError::TooLarge { bytes, .. }) => Err(PackagesBuildError::TooLarge { bytes }),
        Err(DecodeError::Io(e)) => Err(io_failed(e)),
        Err(DecodeError::Wire(e)) => Err(PackagesBuildError::Unavailable(e.to_string())),
    }
}
