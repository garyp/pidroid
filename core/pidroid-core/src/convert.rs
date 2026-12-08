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

use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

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

/// Why a conversion gave no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConvertError {
    /// Not done by the deadline; the converter was killed.
    Timeout,
    /// The converter died (a signal, running out of memory, the service process gone).
    Crashed(String),
    /// The converter could not be run or reported an error.
    Failed(String),
    /// An earlier call held the converter until the deadline (Android's `ConvertClient` runs one
    /// call at a time); this one never started.
    Busy,
}

/// The message for a call that waited for the converter until its deadline ([`ConvertError::Busy`]).
pub const BUSY: &str = "PiDroid was busy converting another file; try again.";

impl std::fmt::Display for ConvertError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout => write!(f, "timed out"),
            Self::Crashed(e) => write!(f, "crashed: {e}"),
            Self::Failed(e) => write!(f, "failed: {e}"),
            Self::Busy => write!(f, "waited for an earlier conversion"),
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

impl Converter for ChildRunner {
    #[cfg(unix)]
    fn run(
        &self,
        op: Op,
        input: &[u8],
        read_limit: usize,
        timeout: Duration,
    ) -> Result<Vec<u8>, ConvertError> {
        use std::os::unix::process::{CommandExt, ExitStatusExt};
        use std::process::{Command, Stdio};
        use wait_timeout::ChildExt;

        let started = Instant::now();
        let memory = self.memory.unwrap_or(match op {
            Op::Html { .. } => CHILD_MEMORY_BYTES,
            Op::Image { .. } => IMAGE_CHILD_MEMORY_BYTES,
            Op::Transpile { .. } => TRANSPILE_CHILD_MEMORY_BYTES,
        });
        // The CPU backstop: the deadline plus a margin, in whole seconds.
        let cpu = timeout.as_secs() + 2;
        let (code, params) = op.encode();
        let mut cmd = Command::new(&self.exe);
        debug_assert_eq!(Op::code_of(op.name()), code);
        cmd.arg(op.name())
            .args(params.iter().map(i64::to_string))
            .env_clear()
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
                setrlimit(Resource::Cpu, cap(cpu))?;
                Ok(())
            });
        }
        let mut child = cmd.spawn().map_err(|e| {
            ConvertError::Failed(format!("cannot start {}: {e}", self.exe.display()))
        })?;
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
            if let Some(sig) = status.signal() {
                return Err(ConvertError::Crashed(format!("signal {sig}")));
            }
            if !status.success() {
                // The child has exited, so this read ends; it writes a line at most.
                let mut msg = String::new();
                let _ = (&mut stderr).take(1024).read_to_string(&mut msg);
                let msg = format!("{status}: {}", msg.trim());
                // Exits 2 and 3 are the converter's own errors (`child_main`); anything else (a
                // panic, 101, an allocation that failed under the cap) is a crash.
                return Err(if matches!(status.code(), Some(2 | 3)) {
                    ConvertError::Failed(msg)
                } else {
                    ConvertError::Crashed(msg)
                });
            }
            Ok(out)
        })
    }

    #[cfg(not(unix))]
    fn run(&self, _: Op, _: &[u8], _: usize, _: Duration) -> Result<Vec<u8>, ConvertError> {
        Err(ConvertError::Failed("no converter on this platform".into()))
    }
}
