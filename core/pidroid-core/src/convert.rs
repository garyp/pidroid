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
//!   system's low-memory killer bounds its memory (owner decision 2026-11-27).
//!
//! Every output ends in a status byte (`pidroid-convert-wire`): one without it is a crash.
//!
//! [`Converter::run`] holds the input and the output whole and ends at a deadline.
//! [`Converter::open`] streams both, so this process holds neither, and ends when no output
//! comes for a stated time: there the desktop child has its address space cap and no other.

use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub use pidroid_bundle::BuildOutput;
pub use pidroid_convert_wire::{ImageLimits, Op};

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
/// binary all count), so the cap has a factor of two over the passing value. On Android no cap
/// is added: the service process is already isolated.
pub const BUNDLE_CHILD_MEMORY_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// The most encoded output a bundle may return: 32 MiB, four times the base tree's 7.6 MB output.
pub const BUNDLE_MAX_OUTPUT_BYTES: usize = 32 << 20;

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
}

impl std::fmt::Display for BundleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(e) => f.write_str(e),
            Self::Unavailable(e) => write!(f, "the JS build did not run: {e}"),
            Self::Killed => write!(
                f,
                "the JS build was stopped (the converter ran out of memory or crashed)"
            ),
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

    /// PiDroid's JS build of the tree in `tree_tar` (`pidroid_bundle::Tree::to_tar`), Rolldown
    /// run in the converter, within about `timeout` ([`BUNDLE_DEADLINE`](pidroid_convert_wire::BUNDLE_DEADLINE)
    /// is the usual). Blocking. The tree's own failure is [`BundleError::Refused`].
    fn bundle(&self, tree_tar: &[u8], timeout: Duration) -> Result<BuildOutput, BundleError> {
        use pidroid_convert_wire::{bundle_read_limit, decode_bundle, WireError, BUNDLE_MAX_INPUT};
        if tree_tar.len() > BUNDLE_MAX_INPUT {
            return Err(BundleError::Refused(format!(
                "the tree is {} bytes; at most {BUNDLE_MAX_INPUT}",
                tree_tar.len()
            )));
        }
        let max_out = BUNDLE_MAX_OUTPUT_BYTES;
        let out = self
            .run(
                Op::Bundle { max_out },
                tree_tar,
                bundle_read_limit(max_out),
                timeout,
            )
            .map_err(|e| {
                log::warn!(target: "pidroid::jsbuild", "bundling {} bytes: {e}", tree_tar.len());
                match e {
                    // A panic is the build tool failing on this very tree: asking again gives
                    // the same answer, so it is a refusal, not a kill. A signal or another exit
                    // (the allocator aborting under the cap, the low-memory killer) may not
                    // repeat. On a child the exit code says so; on Android the JNI entry
                    // catches the panic and throws, which arrives as `Failed` (a refusal).
                    ConvertError::Panicked(m) => {
                        BundleError::Refused(format!(
                            "the JS build tool crashed on this source ({m}); editing the source is the only change that can help"
                        ))
                    }
                    ConvertError::Crashed(_) => BundleError::Killed,
                    ConvertError::Timeout => BundleError::Unavailable("timed out".into()),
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
            })?;
        match decode_bundle(out, max_out) {
            Ok(Ok(build)) => Ok(build),
            Ok(Err(text)) => Err(BundleError::Refused(text)),
            Err(WireError::Incomplete) => Err(BundleError::Killed),
            Err(e @ WireError::Invalid(_)) => Err(BundleError::Unavailable(e.to_string())),
        }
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
}

/// The converter binary's file name.
pub const CHILD_EXE: &str = "pidroid-convert";

impl ChildRunner {
    /// Runs `exe` (a `pidroid-convert` binary).
    pub fn new(exe: impl Into<PathBuf>) -> Self {
        Self {
            exe: exe.into(),
            memory: None,
        }
    }

    /// The same runner with an address space cap of `bytes` for every op.
    pub fn with_memory(mut self, bytes: u64) -> Self {
        self.memory = Some(bytes);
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
        // A crashed or killed child closes its end: the copy fails and the thread ends.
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
