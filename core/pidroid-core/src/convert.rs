//! Where untrusted content is converted (plan 1d Tasks 8b and 11b): HTML to text for
//! `web_fetch` ([`crate::html_text`]), image prepare for the model ([`crate::images`]), and
//! extensions' TypeScript ([`crate::ext::transpile`], plan 2a Task 5). The code that parses it
//! (the `pidroid-convert` crate: html2text, the `image` crate's decoders, oxc)
//! never runs in this process; a [`Converter`] runs it where it can be killed:
//!
//! - desktop, the CLI and tests: [`ChildRunner`], a child process (`pidroid-convert`, this
//!   package's binary, which links only the converter crate) with the input on stdin and the
//!   wire format (`pidroid-convert-wire`) on stdout, killed at the deadline, its address space
//!   capped (`RLIMIT_AS`, per op) and its CPU time at the deadline plus a margin (`RLIMIT_CPU`);
//! - Android: Kotlin's isolated `ConvertService` (`android:isolatedProcess`), reached through
//!   `HostBridge.convert` (`jni/bridge.rs`); its process is killed at the deadline, and the
//!   system's low-memory killer bounds its memory (owner decision 2026-11-27). The process of a
//!   bundle whose input is not bounded ([`BundleInput::bounded`]) instead limits itself to the
//!   memory the phone has free.
//!
//! Every output ends in a status byte (`pidroid-convert-wire`): one without it is a crash.
//!
//! [`Converter::run`] holds the input and the output whole and ends at a deadline.
//! [`Converter::open`] streams both, so this process holds neither, and ends when no output
//! comes for a stated time: there the desktop child has its address space cap and no other.

use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub use pidroid_bundle::BuildOutput;
pub use pidroid_convert_wire::{ImageLimits, Op};

use pidroid_convert_wire::{decode_resolved, Resolved, WireError, RESOLVE_MAX_OUTPUT};
use pidroid_convert_wire::{BUNDLED, COMPLETE, NOT_RUN, REFUSED, UNCAPPED};

use crate::disk_space::DiskSpace;
use crate::jsbuild::packages::ResolveError;

/// The child's address space cap for HTML (`RLIMIT_AS`, desktop). Real 4 MiB pages peak at
/// about 160 MB of address space and the densest synthetic 4 MiB page measured at about 350 MB
/// (task-8b-report.md); hostile ones grow without bound and are stopped here.
pub const CHILD_MEMORY_BYTES: u64 = 512 * 1024 * 1024;
/// The child's address space cap for an image (desktop): the decoder's budget (480 MiB, the
/// converter's `MAX_DECODE_BYTES`) plus the 64 MiB input, the scaled copy and the encodings,
/// with room for the allocator. Measured (task-11b-report.md): a 50 MP progressive JPEG peaks
/// at 322 MB resident and still converts under a 640 MiB cap.
pub const IMAGE_CHILD_MEMORY_BYTES: u64 = 1024 * 1024 * 1024;
/// The child's address space cap for a transpile (desktop): the transpile thread's 64 MiB
/// stack and oxc's arenas for a 512 KiB file (a few times its size), with ample room; a file
/// deep enough to need more crashes the child.
pub const TRANSPILE_CHILD_MEMORY_BYTES: u64 = 1024 * 1024 * 1024;
/// The child's address space cap for a bundle (desktop): 2 GiB. The isolated process is at
/// +228 MB resident for the base tree; with `RLIMIT_AS` 768 MiB the build
/// fails and 1 GiB passes with little room (Rolldown's runtime threads, arenas and the mapped
/// binary all count), so the cap has a factor of two over the passing value. On Android the
/// limit is what the phone has free ([`Converter::free_memory`]).
pub const BUNDLE_CHILD_MEMORY_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// The most encoded output a bundle may return: 32 MiB, four times the base tree's 7.6 MB output.
pub const BUNDLE_MAX_OUTPUT_BYTES: usize = 32 << 20;

/// The converter's memory for each byte of a build's input, as its limit counts it, PiDroid's own
/// code and packages alike. On a 2.4 GiB emulator
/// (`docs/superpowers/spikes/2026-12-29-bundle-memory.md`): the base tree, 16.8 MB of real code,
/// needs between 24 and 28; builds with packages grew the converter's resident memory by 58 MB for
/// 4.4 MB of input and by 180 MB for 18.3 MB, 10 to 13 a byte, and the limit counts about one and
/// a half times the resident growth. So 28 is 1.4 times or more what those packages need, with
/// little to spare over the base tree, which alone is not limited. Densely generated code takes
/// about 48: a set of it that is let through fails only its converter. The record of limited
/// builds in Diagnostics ([`crate::jsbuild::packages::BuildMemory`]) gives a phone's own figures,
/// which can correct this.
const MEMORY_PER_BYTE: u64 = 28;

/// What a build of `input_bytes` of input is expected to need of the converter's memory, beyond
/// what an idle converter holds.
pub fn bundle_memory_need(input_bytes: u64) -> u64 {
    input_bytes.saturating_mul(MEMORY_PER_BYTE)
}

/// The size of a build's input, a tar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BundleInput {
    /// The tar's length.
    pub bytes: u64,
    /// Of those, the bytes of a set of packages.
    pub set_bytes: u64,
}

impl BundleInput {
    /// Whether the whole input is under a size cap. Such a build is neither limited to the free
    /// memory nor refused for it: the memory limit guards only builds whose input may be of any
    /// size. A set of packages has no cap, so a build with one is limited, whoever's code is
    /// beside it.
    pub fn bounded(&self) -> bool {
        self.set_bytes == 0 && self.bytes <= pidroid_convert_wire::BUNDLE_MAX_INPUT as u64
    }
}

/// One build at a time where memory is limited: each takes what is free as its limit, which two
/// would count twice.
static BUILDING: Turn = Turn {
    taken: Mutex::new(false),
    given: Condvar::new(),
};

/// A lock that is waited for no longer than a stated time.
struct Turn {
    taken: Mutex<bool>,
    given: Condvar,
}

/// The turn, until dropped.
struct Taken<'a>(&'a Turn);

impl Turn {
    fn lock(&self) -> MutexGuard<'_, bool> {
        self.taken.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The turn; None once `wait` has passed or `stop` is set, which is looked at every [`WATCH_STEP`].
    fn take(&self, wait: Duration, stop: Option<&AtomicBool>) -> Option<Taken<'_>> {
        let deadline = Instant::now() + wait;
        let mut taken = self.lock();
        loop {
            if stop.is_some_and(|s| s.load(Ordering::SeqCst)) {
                return None;
            }
            if !*taken {
                *taken = true;
                return Some(Taken(self));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            taken = self
                .given
                .wait_timeout(taken, left.min(WATCH_STEP))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

impl Drop for Taken<'_> {
    fn drop(&mut self) {
        *self.0.lock() = false;
        self.0.given.notify_one();
    }
}

/// How often a [`Watched`] read looks at its deadline and its stop flag.
const WATCH_STEP: Duration = Duration::from_millis(200);

/// A converter's streamed output that also ends at a deadline or when told to stop, however
/// silent or however slow the converter is.
pub(crate) struct Watched<'a> {
    inner: Box<dyn Read + Send>,
    stall: Duration,
    deadline: Option<Instant>,
    stop: Option<&'a AtomicBool>,
}

impl<'a> Watched<'a> {
    /// [`Converter::open`] with its stall time, deadline and stop flag.
    pub(crate) fn open(
        converter: &(impl Converter + ?Sized),
        op: Op,
        input: Box<dyn Read + Send>,
        stall: Duration,
        deadline: Option<Instant>,
        stop: Option<&'a AtomicBool>,
    ) -> Result<Self, ConvertError> {
        Ok(Self {
            inner: converter.open(op, input, stall.min(WATCH_STEP))?,
            stall,
            deadline,
            stop,
        })
    }
}

impl Read for Watched<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let quiet = Instant::now();
        loop {
            if self.stop.is_some_and(|stop| stop.load(Ordering::SeqCst)) {
                return Err(io::Error::other("stopped"));
            }
            if self.deadline.is_some_and(|at| Instant::now() >= at) {
                return Err(io::ErrorKind::TimedOut.into());
            }
            match self.inner.read(buf) {
                Err(e) if e.kind() == io::ErrorKind::TimedOut && quiet.elapsed() < self.stall => {}
                read => return read,
            }
        }
    }
}

/// What has been read of a build's input, and how that failed.
#[derive(Default)]
struct Seen {
    bytes: u64,
    failed: Option<String>,
}

/// A build's input, noting what is read of it: the thread that copies it to the converter has no
/// one to tell.
struct Tally {
    inner: Box<dyn Read + Send>,
    seen: Arc<Mutex<Seen>>,
}

impl Read for Tally {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buf);
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        match &read {
            Ok(n) => seen.bytes += *n as u64,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => seen.failed = Some(e.to_string()),
        }
        read
    }
}

/// Why a conversion gave no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConvertError {
    /// Not done by the deadline; the converter was killed.
    Timeout,
    /// The converter died (a signal, running out of memory, the service process gone).
    Crashed(String),
    /// The converter panicked (Rust's exit status 101 on a child, or a panic its JNI entry turned
    /// into an error on Android): it fails the same way on the same input.
    Panicked(String),
    /// The converter could not be run or reported an error.
    Failed(String),
    /// An earlier call held the converter until the deadline (Android's `ConvertClient` runs one
    /// call at a time); this one never started.
    Busy,
}

/// The message for a call that waited for the converter until its deadline ([`ConvertError::Busy`]).
pub const BUSY: &str = "PiDroid was busy converting another file; try again.";

impl std::error::Error for ConvertError {}

impl std::fmt::Display for ConvertError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout => write!(f, "timed out"),
            Self::Crashed(e) => write!(f, "crashed: {e}"),
            Self::Panicked(e) => write!(f, "panicked: {e}"),
            Self::Failed(e) => write!(f, "failed: {e}"),
            Self::Busy => write!(f, "waited for an earlier conversion"),
        }
    }
}

/// Why [`Converter::bundle`] gave no build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BundleError {
    /// The tree does not build: the build's error text, written for the agent that edited the
    /// tree (or the converter refused the input). Asking again gives the same answer.
    Refused(String),
    /// The converter gave no answer this time: it timed out, was busy or could not start. The
    /// same tree may build when asked again.
    Unavailable(String),
    /// The converter died (a signal, running out of memory): retryable.
    Killed,
    /// The build does not fit in the memory that is free: retryable, since what is free changes.
    Memory {
        /// What it was expected to need ([`bundle_memory_need`]).
        needed: u64,
        free: u64,
        /// It was started, and the converter died under its limit; else it was not tried.
        started: bool,
    },
    /// The caller told it to stop.
    Stopped,
}

impl std::fmt::Display for BundleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(e) => f.write_str(e),
            Self::Stopped => f.write_str("the JS build was stopped"),
            Self::Unavailable(e) => write!(f, "the JS build did not run: {e}"),
            Self::Killed => write!(
                f,
                "the JS build was stopped (the converter ran out of memory or crashed)"
            ),
            Self::Memory {
                needed,
                free,
                started,
            } => {
                let (needed, free) = (needed.div_ceil(1_000_000), free / 1_000_000);
                if *started {
                    write!(f, "the JS build was stopped (it ran out of memory or crashed): it was expected to need about {needed} MB, and {free} MB was free")
                } else {
                    write!(
                        f,
                        "the JS build needs about {needed} MB of memory and {free} MB is free"
                    )
                }
            }
        }
    }
}

/// Runs the converter where it can be killed. Blocking; called on a blocking thread.
pub trait Converter: Send + Sync {
    /// `op` on `input`: the converter's output (at most `read_limit` bytes, its status byte
    /// included, which the caller checks), or why not, within about `timeout`.
    fn run(
        &self,
        op: Op,
        input: &[u8],
        read_limit: usize,
        timeout: Duration,
    ) -> Result<Vec<u8>, ConvertError>;

    /// `op` with `input` piped in; the returned reader is the converter's output as it is
    /// produced. The caller checks the output's status byte. A read that gets nothing for
    /// `stall` fails with [`io::ErrorKind::TimedOut`], and one at the end of the output of a
    /// converter known to have failed with a [`ConvertError`] inside an [`io::Error`].
    /// Dropping the reader kills the converter.
    fn open(
        &self,
        op: Op,
        input: Box<dyn Read + Send>,
        stall: Duration,
    ) -> Result<Box<dyn Read + Send>, ConvertError> {
        let _ = (op, input, stall);
        Err(ConvertError::Failed("no converter".into()))
    }

    /// The bytes of memory a build may take now; None where nothing limits it (desktop). An
    /// error is that it could not be asked.
    fn free_memory(&self) -> Result<Option<u64>, String> {
        Ok(None)
    }

    /// PiDroid's JS build of the tree in `tree_tar` (`pidroid_bundle::Tree::to_tar`), Rolldown
    /// run in the converter, within about `timeout` ([`BUNDLE_DEADLINE`](pidroid_convert_wire::BUNDLE_DEADLINE)
    /// is the usual). Blocking. The tree's own failure is [`BundleError::Refused`].
    ///
    /// This process holds the input and the build whole, so both are capped.
    fn bundle(&self, tree_tar: &[u8], timeout: Duration) -> Result<BuildOutput, BundleError> {
        self.bundle_of(tree_tar, 0, timeout)
    }

    /// [`Converter::bundle`] of a tar of which `set_bytes` are packages. Where the input is not
    /// bounded ([`BundleInput::bounded`]) and memory is limited ([`Converter::free_memory`]),
    /// the converter limits itself to what is free, and `timeout` includes the wait for the
    /// build before this one.
    fn bundle_of(
        &self,
        tree_tar: &[u8],
        set_bytes: u64,
        timeout: Duration,
    ) -> Result<BuildOutput, BundleError> {
        use pidroid_convert_wire::{bundle_read_limit, decode_bundle, BUNDLE_MAX_INPUT};
        if tree_tar.len() > BUNDLE_MAX_INPUT {
            return Err(BundleError::Refused(format!(
                "the tree is {} bytes; at most {BUNDLE_MAX_INPUT}",
                tree_tar.len()
            )));
        }
        let max_out = BUNDLE_MAX_OUTPUT_BYTES;
        let read_limit = bundle_read_limit(max_out);
        let size = BundleInput {
            bytes: tree_tar.len() as u64,
            set_bytes,
        };
        let deadline = Instant::now() + timeout;
        let taken = limited(self, size, timeout, None)?;
        let limit = taken.as_ref().map(|(_, limit)| *limit);
        let out = match &limit {
            None => self
                .run(
                    Op::Bundle { max_out, memory: 0 },
                    tree_tar,
                    read_limit,
                    timeout,
                )
                .map_err(bundle_error),
            // A converter of its own, which the limit can be put on.
            Some(limit) => Watched::open(
                self,
                Op::Bundle {
                    max_out,
                    memory: limit.free,
                },
                Box::new(io::Cursor::new(tree_tar.to_vec())),
                deadline.saturating_duration_since(Instant::now()),
                Some(deadline),
                None,
            )
            .map_err(bundle_error)
            .and_then(|out| {
                let mut all = Vec::new();
                out.take(read_limit as u64)
                    .read_to_end(&mut all)
                    .map_err(read_error)?;
                Ok(all)
            }),
        };
        let built = out.and_then(|out| match decode_bundle(out, max_out) {
            Ok(Ok(build)) => Ok(build),
            Ok(Err(text)) => Err(BundleError::Refused(text)),
            Err(WireError::Incomplete) => Err(BundleError::Killed),
            Err(e @ (WireError::Invalid(_) | WireError::NotRun(_))) => {
                Err(BundleError::Unavailable(e.to_string()))
            }
        });
        built.map_err(|e| {
            log::warn!(target: "pidroid::jsbuild", "bundling {} bytes: {e}", tree_tar.len());
            stopped_for(e, limit)
        })
    }

    /// [`Converter::bundle`] between a stream and a file: the build of the tar `input` gives, of
    /// the `size` stated, written to `to` as the converter's wire format
    /// ([`pidroid_convert_wire::encode_bundle`]); returns its length. This process holds
    /// neither, so neither is capped: the converter's memory and `disk` are the limits. It ends
    /// when no output comes for `stall`, which is also the longest it waits for a build before
    /// it, and when `stop` is set. A build of input that was not read whole is no build. Blocking.
    /// On a failure there is no file.
    fn bundle_to_file(
        &self,
        input: Box<dyn Read + Send>,
        size: BundleInput,
        to: &Path,
        disk: &DiskSpace,
        stall: Duration,
        stop: Option<&AtomicBool>,
    ) -> Result<u64, BundleError> {
        self.bundle_measured(input, size, to, disk, stall, stop)
            .result
    }

    /// [`Converter::bundle_to_file`], with the memory limit it ran under.
    fn bundle_measured(
        &self,
        input: Box<dyn Read + Send>,
        size: BundleInput,
        to: &Path,
        disk: &DiskSpace,
        stall: Duration,
        stop: Option<&AtomicBool>,
    ) -> Streamed {
        let not_run = |e| Streamed {
            memory: match e {
                BundleError::Memory { needed, free, .. } => Some(MemoryLimit { needed, free }),
                _ => None,
            },
            result: Err(e),
        };
        let stopped = || stop.is_some_and(|s| s.load(Ordering::SeqCst));
        if stopped() {
            return not_run(BundleError::Stopped);
        }
        let taken = match limited(self, size, stall, stop) {
            Ok(taken) => taken,
            Err(e) => return not_run(e),
        };
        let limit = taken.as_ref().map(|(_, limit)| *limit);
        let op = Op::Bundle {
            max_out: UNCAPPED,
            memory: limit.map_or(0, |l| l.free),
        };
        let seen = Arc::default();
        let input = Box::new(Tally {
            inner: input,
            seen: Arc::clone(&seen),
        });
        // Ends at `stop` even while the converter says nothing.
        let built = Watched::open(self, op, input, stall, None, stop)
            .map_err(bundle_error)
            .and_then(|out| write_build(out, to, disk));
        // Whatever a stopped build said of itself, it was stopped.
        let built = whole(built, &seen, size.bytes).map_err(|e| match stopped() {
            true => BundleError::Stopped,
            false => e,
        });
        let result = built.map_err(|e| {
            // Not there when the converter did not start.
            let _ = std::fs::remove_file(to);
            log::warn!(target: "pidroid::jsbuild", "bundling {} bytes: {e}", size.bytes);
            stopped_for(e, limit)
        });
        Streamed {
            memory: limit,
            result,
        }
    }
}

/// `built`, unless its input of `bytes` was not read whole: the converter then had a cut tar,
/// and neither what it built of it nor why it refused it says anything about the tree.
fn whole(
    built: Result<u64, BundleError>,
    seen: &Mutex<Seen>,
    bytes: u64,
) -> Result<u64, BundleError> {
    let seen = seen.lock().unwrap_or_else(|e| e.into_inner());
    let cut = |why: &str| {
        Err(BundleError::Unavailable(format!(
            "its input was not read whole, {} of {bytes} bytes{why}",
            seen.bytes
        )))
    };
    match (&seen.failed, built) {
        (Some(e), _) => cut(&format!(": {e}")),
        (None, Ok(_) | Err(BundleError::Refused(_))) if seen.bytes != bytes => cut(""),
        (None, built) => built,
    }
}

/// `Op::Resolve` on the records of `input`, under the free memory and in the turn of the builds limited to it. It is
/// not refused before it starts: what a resolution needs is not known. It ends when no output comes for `stall`, which
/// is also the longest it waits for a build before it, and when `stop` is set. Blocking.
pub(crate) fn resolve(
    converter: &dyn Converter,
    input: Box<dyn Read + Send>,
    stall: Duration,
    stop: &AtomicBool,
) -> Result<Resolved, ResolveError> {
    let stopped = || stop.load(Ordering::SeqCst);
    let failed = |why: String| match stopped() {
        true => ResolveError::Stopped,
        false => ResolveError::Failed(why),
    };
    let free = || {
        converter
            .free_memory()
            .map_err(|e| failed(format!("the free memory could not be read ({e})")))
    };
    let (_taken, memory) = match free()? {
        None => (None, 0),
        Some(_) => {
            let taken = BUILDING
                .take(stall, Some(stop))
                .ok_or_else(|| failed(BUSY.into()))?;
            // Read again: what was before this has given its memory back. No bytes free would read as no limit.
            (Some(taken), free()?.unwrap_or(0).max(1))
        }
    };
    if stopped() {
        return Err(ResolveError::Stopped);
    }
    // What a converter that gave no answer means: under a limit, one that died ran out of memory.
    let gone = |e: BundleError| match e {
        BundleError::Killed if memory > 0 => ResolveError::Memory,
        e => failed(e.to_string()),
    };
    let seen = Arc::new(Mutex::new(Seen::default()));
    let input = Box::new(Tally {
        inner: input,
        seen: seen.clone(),
    });
    let out = Watched::open(
        converter,
        Op::Resolve { memory },
        input,
        stall,
        None,
        Some(stop),
    )
    .map_err(|e| gone(bundle_error(e)))?;
    let mut answer = Vec::new();
    let read = out
        .take(RESOLVE_MAX_OUTPUT as u64 + 2)
        .read_to_end(&mut answer);
    // A converter that was given a cut input says nothing about the packages.
    if let Some(e) = &seen.lock().unwrap_or_else(|e| e.into_inner()).failed {
        return Err(failed(format!(
            "the converter's input could not be read: {e}"
        )));
    }
    read.map_err(|e| gone(read_error(e)))?;
    decode_resolved(answer).map_err(|e| match e {
        WireError::Incomplete => gone(BundleError::Killed),
        e => failed(e.to_string()),
    })
}

/// The turn and the memory limit of a build of `size`, waiting at most `wait` for the build
/// before it, or until `stop` is set; None where the build is not limited.
fn limited(
    converter: &(impl Converter + ?Sized),
    size: BundleInput,
    wait: Duration,
    stop: Option<&AtomicBool>,
) -> Result<Option<(Taken<'static>, MemoryLimit)>, BundleError> {
    let free = || {
        converter.free_memory().map_err(|e| {
            BundleError::Unavailable(format!("the free memory could not be read ({e})"))
        })
    };
    if size.bounded() || free()?.is_none() {
        return Ok(None);
    }
    let taken = BUILDING.take(wait, stop).ok_or_else(|| {
        match stop.is_some_and(|s| s.load(Ordering::SeqCst)) {
            true => BundleError::Stopped,
            false => BundleError::Unavailable(BUSY.into()),
        }
    })?;
    // Read again: the build before this one has given its memory back.
    Ok(MemoryLimit::of(free()?, size)?.map(|limit| (taken, limit)))
}

/// The memory limit of one build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryLimit {
    /// What the build was expected to need ([`bundle_memory_need`]).
    pub needed: u64,
    /// What was free, which the converter limits itself to.
    pub free: u64,
}

/// What [`Converter::bundle_measured`] did.
pub struct Streamed {
    /// The build's limit, or the one it was refused under; None where nothing limited it.
    pub memory: Option<MemoryLimit>,
    /// [`Converter::bundle_to_file`]'s answer.
    pub result: Result<u64, BundleError>,
}

impl MemoryLimit {
    /// The limit for a build of `size`, or why it is not to be started.
    fn of(free: Option<u64>, size: BundleInput) -> Result<Option<Self>, BundleError> {
        let Some(free) = free else { return Ok(None) };
        let needed = bundle_memory_need(size.bytes);
        if needed > free {
            return Err(BundleError::Memory {
                needed,
                free,
                started: false,
            });
        }
        // No bytes free would read as no limit.
        Ok(Some(Self {
            needed,
            free: free.max(1),
        }))
    }
}

/// `e`, naming the numbers if the converter died under a limit.
fn stopped_for(e: BundleError, limit: Option<MemoryLimit>) -> BundleError {
    match (e, limit) {
        (BundleError::Killed, Some(MemoryLimit { needed, free })) => BundleError::Memory {
            needed,
            free,
            started: true,
        },
        (e, _) => e,
    }
}

/// What [`BundleError::Unavailable`] says of a build that ran out of time.
pub(crate) const TIMED_OUT: &str = "timed out";
/// What it says of a build there was no storage for.
pub(crate) const NO_STORAGE: &str = "there is not enough free storage";

/// What a converter that gave no output means for a build.
fn bundle_error(e: ConvertError) -> BundleError {
    match e {
        // A panic is the build tool failing on this very tree: asking again gives
        // the same answer, so it is a refusal, not a kill. A signal or another exit
        // (the allocator aborting under the cap, the low-memory killer) may not
        // repeat. On a child the exit code says so; on Android the JNI entry
        // catches the panic and throws, which arrives as `Failed` (a refusal).
        ConvertError::Panicked(m) => BundleError::Refused(format!(
            "the JS build tool crashed on this source ({m}); editing the source is the only change that can help"
        )),
        ConvertError::Crashed(_) => BundleError::Killed,
        ConvertError::Timeout => BundleError::Unavailable(TIMED_OUT.into()),
        ConvertError::Busy => BundleError::Unavailable(BUSY.into()),
        // The converter could not run at all: not the tree's fault.
        ConvertError::Failed(m)
            if [CANNOT_START, "wait: ", "no converter", BRIDGE_ERROR]
                .iter()
                .any(|p| m.starts_with(p)) =>
        {
            BundleError::Unavailable(m)
        }
        ConvertError::Failed(m) => BundleError::Refused(m),
    }
}

/// What a failed read of a streamed build means.
fn read_error(e: io::Error) -> BundleError {
    if e.kind() == io::ErrorKind::TimedOut {
        return BundleError::Unavailable(TIMED_OUT.into());
    }
    match e.get_ref().and_then(|i| i.downcast_ref::<ConvertError>()) {
        Some(inner) => bundle_error(inner.clone()),
        None => BundleError::Killed,
    }
}

/// Copies a streamed build to the new file `to`, keeping storage's reserve, and checks that it is
/// a whole build.
fn write_build(mut from: impl Read, to: &Path, disk: &DiskSpace) -> Result<u64, BundleError> {
    /// The most of a refusal's text that is kept.
    const TEXT: usize = 64 << 10;
    let failed = |e: io::Error| {
        BundleError::Unavailable(if e.kind() == io::ErrorKind::StorageFull {
            NO_STORAGE.into()
        } else {
            format!("writing the build: {e}")
        })
    };
    let mut file = std::fs::File::create(to).map_err(failed)?;
    let mut piece = vec![0; 64 << 10];
    let (mut length, mut first, mut last) = (0u64, None, 0u8);
    let mut text = Vec::new();
    loop {
        let n = match from.read(&mut piece) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(read_error(e)),
        };
        first.get_or_insert(piece[0]);
        last = piece[n - 1];
        if matches!(first, Some(REFUSED | NOT_RUN)) {
            text.extend_from_slice(&piece[..n.min(TEXT - text.len())]);
        }
        let room = disk.claim(to, n as u64).map_err(failed)?;
        file.write_all(&piece[..n]).map_err(failed)?;
        drop(room);
        length += n as u64;
    }
    if length < 2 || last != COMPLETE {
        return Err(BundleError::Killed);
    }
    match first {
        Some(BUNDLED) => Ok(length),
        Some(status @ (REFUSED | NOT_RUN)) => {
            // The status byte, if all of the text was kept.
            if text.len() as u64 == length {
                text.pop();
            }
            let why = String::from_utf8_lossy(&text[1..]).into_owned();
            Err(if status == REFUSED {
                BundleError::Refused(why)
            } else {
                BundleError::Unavailable(why)
            })
        }
        _ => Err(BundleError::Unavailable(
            "the converter's output is not a build".into(),
        )),
    }
}

/// The exit status of a Rust panic: a converter child that exits with it is [`ConvertError::Panicked`].
const PANIC_EXIT_CODE: i32 = 101;

/// How a [`ConvertError::Failed`] begins when the Android bridge's own call into the service
/// failed (not the converter): not the tree's fault. A panic inside the Android converter is
/// caught by its JNI entry and thrown as a `RuntimeException`, which the service reports as a
/// plain `Failed` (a refusal, as on a child); an abort is a dead service, `Crashed`.
const BRIDGE_ERROR: &str = "convert: ";

/// How a [`ConvertError::Failed`] begins when the converter could not be started at all.
const CANNOT_START: &str = "cannot start ";

/// Reads from a pipe, waiting at most `stall` for each piece.
#[cfg(unix)]
pub(crate) struct StallReader<R: Read + AsFd> {
    inner: R,
    stall: Duration,
}

#[cfg(unix)]
impl<R: Read + AsFd> StallReader<R> {
    /// `inner` must hold no buffer of its own: what is waited for is its descriptor.
    pub(crate) fn new(inner: R, stall: Duration) -> Self {
        Self { inner, stall }
    }
}

#[cfg(unix)]
impl<R: Read + AsFd> Read for StallReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        use rustix::event::{poll, PollFd, PollFlags, Timespec};

        let started = Instant::now();
        loop {
            let left = self.stall.saturating_sub(started.elapsed());
            let timeout = Timespec::try_from(left).ok();
            let mut fds = [PollFd::new(&self.inner, PollFlags::IN)];
            match poll(&mut fds, timeout.as_ref()) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("the converter gave no output for {:?}", self.stall),
                    ))
                }
                // Data, or the other end closed: either way the read does not block.
                Ok(_) => return self.inner.read(buf),
                Err(rustix::io::Errno::INTR) => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
}

/// The converter in a child process (desktop, the CLI and tests).
#[derive(Debug, Clone)]
pub struct ChildRunner {
    exe: PathBuf,
    /// An address space cap for every op instead of the per-op ones (tests).
    memory: Option<u64>,
    /// What a build may take, as a phone states it (tests).
    free: Option<u64>,
}

/// The converter binary's file name.
pub const CHILD_EXE: &str = "pidroid-convert";

impl ChildRunner {
    /// Runs `exe` (a `pidroid-convert` binary).
    pub fn new(exe: impl Into<PathBuf>) -> Self {
        Self {
            exe: exe.into(),
            memory: None,
            free: None,
        }
    }

    /// The same runner with an address space cap of `bytes` for every op.
    pub fn with_memory(mut self, bytes: u64) -> Self {
        self.memory = Some(bytes);
        self
    }

    /// The same runner, limiting each build to `bytes` as if that were what is free.
    pub fn with_free_memory(mut self, bytes: u64) -> Self {
        self.free = Some(bytes);
        self
    }

    /// `pidroid-convert` next to the running executable (the CLI), or, for a test binary in
    /// `target/<profile>/deps`, in `target/<profile>`. Always an absolute path (never a bare name
    /// looked up on `PATH`); missing, every conversion fails `Failed`.
    pub fn beside_current_exe() -> Self {
        let exe = std::env::current_exe().ok();
        let dir = exe.as_deref().and_then(|e| e.parent());
        let mut candidates: Vec<PathBuf> = dir.iter().map(|d| d.join(CHILD_EXE)).collect();
        if let Some(d) = dir.filter(|d| d.file_name().is_some_and(|n| n == "deps")) {
            candidates.extend(d.parent().map(|p| p.join(CHILD_EXE)));
        }
        let found = candidates
            .iter()
            .find(|c| c.is_file())
            .or(candidates.first())
            .cloned();
        // No executable path at all: an empty path, which never starts.
        Self::new(found.unwrap_or_default())
    }

    /// The binary this runner starts.
    pub fn exe(&self) -> &std::path::Path {
        &self.exe
    }
}

#[cfg(unix)]
impl ChildRunner {
    /// The child for `op`: its arguments, its pipes, its address space cap and, with `cpu`, a
    /// cap of that many seconds of CPU.
    fn command(&self, op: Op, cpu: Option<u64>) -> std::process::Command {
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};

        let memory = self.memory.unwrap_or(match op {
            // An unpack holds one piece at a time, and `package.json`.
            Op::Html { .. } | Op::Unpack => CHILD_MEMORY_BYTES,
            Op::Resolve { .. } => BUNDLE_CHILD_MEMORY_BYTES,
            Op::Image { .. } => IMAGE_CHILD_MEMORY_BYTES,
            Op::Transpile { .. } => TRANSPILE_CHILD_MEMORY_BYTES,
            Op::Bundle { .. } => BUNDLE_CHILD_MEMORY_BYTES,
        });
        let (code, params) = op.encode();
        let mut cmd = Command::new(&self.exe);
        debug_assert_eq!(Op::code_of(op.name()), code);
        cmd.arg(op.name())
            .args(params.iter().map(i64::to_string))
            .env_clear()
            // Rolldown's rayon pool otherwise has a thread per core, whose stacks and allocator
            // arenas can exceed `RLIMIT_AS` on a many-core host.
            .env(
                "RAYON_NUM_THREADS",
                pidroid_bundle::BUILD_THREADS.to_string(),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // SAFETY: the closure runs in the forked child before exec; it only makes two
        // setrlimit system calls (async-signal-safe) and allocates nothing.
        unsafe {
            cmd.pre_exec(move || {
                use rustix::process::{setrlimit, Resource, Rlimit};
                let cap = |n| Rlimit {
                    current: Some(n),
                    maximum: Some(n),
                };
                setrlimit(Resource::As, cap(memory))?;
                if let Some(cpu) = cpu {
                    setrlimit(Resource::Cpu, cap(cpu))?;
                }
                Ok(())
            });
        }
        cmd
    }

    fn cannot_start(&self, e: &io::Error) -> ConvertError {
        ConvertError::Failed(format!("{CANNOT_START}{}: {e}", self.exe.display()))
    }
}

/// What a child's exit says; `stderr` gives the message of one that failed.
#[cfg(unix)]
fn exit_result(
    status: std::process::ExitStatus,
    stderr: impl FnOnce() -> String,
) -> Result<(), ConvertError> {
    use std::os::unix::process::ExitStatusExt;

    if let Some(sig) = status.signal() {
        return Err(ConvertError::Crashed(format!("signal {sig}")));
    }
    if status.success() {
        return Ok(());
    }
    let msg = format!("{status}: {}", stderr().trim());
    // Exits 2 and 3 are the converter's own errors (`child_main`); anything else (a panic, 101,
    // an allocation that failed under the cap) is a crash.
    Err(if matches!(status.code(), Some(2 | 3)) {
        ConvertError::Failed(msg)
    } else if status.code() == Some(PANIC_EXIT_CODE) {
        ConvertError::Panicked(msg)
    } else {
        ConvertError::Crashed(msg)
    })
}

/// A streamed child's output. Dropping it kills the child and waits for it.
#[cfg(unix)]
struct ChildStream {
    child: std::process::Child,
    out: StallReader<std::process::ChildStdout>,
    /// The thread reading the child's stderr, until its message is asked for.
    said: Option<std::thread::JoinHandle<String>>,
}

#[cfg(unix)]
impl Read for ChildStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        use wait_timeout::ChildExt;

        let n = self.out.read(buf)?;
        if n > 0 || buf.is_empty() {
            return Ok(n);
        }
        // The end of the output: the exit says whether the converter finished.
        let Some(status) = self.child.wait_timeout(self.out.stall)? else {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the converter closed its output and did not exit",
            ));
        };
        let said = &mut self.said;
        exit_result(status, || {
            said.take().and_then(|t| t.join().ok()).unwrap_or_default()
        })
        .map_err(io::Error::other)?;
        Ok(0)
    }
}

#[cfg(unix)]
impl Drop for ChildStream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Converter for ChildRunner {
    fn free_memory(&self) -> Result<Option<u64>, String> {
        Ok(self.free)
    }

    #[cfg(unix)]
    fn run(
        &self,
        op: Op,
        input: &[u8],
        read_limit: usize,
        timeout: Duration,
    ) -> Result<Vec<u8>, ConvertError> {
        use wait_timeout::ChildExt;

        let started = Instant::now();
        // The CPU backstop: the deadline plus a margin, in whole seconds.
        let cpu = timeout.as_secs() + 2;
        let mut cmd = self.command(op, Some(cpu));
        let mut child = cmd.spawn().map_err(|e| self.cannot_start(&e))?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let mut stdout = child.stdout.take().expect("piped stdout");
        let mut stderr = child.stderr.take().expect("piped stderr");
        std::thread::scope(|s| {
            // A crashed or killed child closes its end: the write fails and the read ends.
            let writer = s.spawn(move || {
                let _ = stdin.write_all(input);
            });
            let reader = s.spawn(move || {
                let mut out = Vec::new();
                let _ = (&mut stdout).take(read_limit as u64).read_to_end(&mut out);
                out
            });
            let left = timeout.saturating_sub(started.elapsed());
            let status = match child.wait_timeout(left) {
                Ok(Some(status)) => status,
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ConvertError::Timeout);
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ConvertError::Failed(format!("wait: {e}")));
                }
            };
            let _ = writer.join();
            let out = reader.join().unwrap_or_default();
            // The child has exited, so this read ends; it writes a line at most.
            exit_result(status, || {
                let mut msg = String::new();
                let _ = (&mut stderr).take(1024).read_to_string(&mut msg);
                msg
            })?;
            Ok(out)
        })
    }

    #[cfg(unix)]
    fn open(
        &self,
        op: Op,
        mut input: Box<dyn Read + Send>,
        stall: Duration,
    ) -> Result<Box<dyn Read + Send>, ConvertError> {
        let mut child = self
            .command(op, None)
            .spawn()
            .map_err(|e| self.cannot_start(&e))?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let mut stderr = child.stderr.take().expect("piped stderr");
        let mut stream = ChildStream {
            child,
            out: StallReader::new(stdout, stall),
            said: None,
        };
        let failed = |e: io::Error| ConvertError::Failed(format!("{CANNOT_START}a thread: {e}"));
        // A crashed or killed child closes its end: the copy fails and the thread ends. What
        // cannot be read is for the reader given to note.
        std::thread::Builder::new()
            .name("convert-write".into())
            .spawn(move || {
                let _ = io::copy(&mut input, &mut stdin);
            })
            .map_err(failed)?;
        // Read as it comes, so a child that says much never waits for a reader.
        stream.said = Some(
            std::thread::Builder::new()
                .name("convert-stderr".into())
                .spawn(move || {
                    let mut msg = String::new();
                    let _ = (&mut stderr).take(1024).read_to_string(&mut msg);
                    let _ = io::copy(&mut stderr, &mut io::sink());
                    msg
                })
                .map_err(failed)?,
        );
        Ok(Box::new(stream))
    }

    #[cfg(not(unix))]
    fn run(&self, _: Op, _: &[u8], _: usize, _: Duration) -> Result<Vec<u8>, ConvertError> {
        Err(ConvertError::Failed("no converter on this platform".into()))
    }
}

#[cfg(test)]
mod turn_tests {
    use super::*;

    /// Memory is limited, so a build of packages takes its turn; nothing is ever run.
    struct Limited;

    impl Converter for Limited {
        fn free_memory(&self) -> Result<Option<u64>, String> {
            Ok(Some(u64::MAX))
        }

        fn run(&self, _: Op, _: &[u8], _: usize, _: Duration) -> Result<Vec<u8>, ConvertError> {
            Err(ConvertError::Failed("not run".into()))
        }
    }

    #[test]
    fn a_build_waiting_for_its_turn_can_be_stopped() {
        let _before = BUILDING
            .take(Duration::from_secs(10), None)
            .expect("the turn is free");
        let dir = tempfile::tempdir().unwrap();
        let stop = AtomicBool::new(false);
        let start = Instant::now();
        let streamed = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                stop.store(true, Ordering::SeqCst);
            });
            Limited.bundle_measured(
                Box::new(io::empty()),
                BundleInput {
                    bytes: 1,
                    set_bytes: 1,
                },
                &dir.path().join("out"),
                &DiskSpace::default(),
                Duration::from_secs(5),
                Some(&stop),
            )
        });
        assert_eq!(streamed.result, Err(BundleError::Stopped));
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "{:?}",
            start.elapsed()
        );
    }
}
