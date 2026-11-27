//! HTML to plain text for the `web_fetch` built-in (plan 1d Tasks 8 and 8b), outside the
//! security boundary: the conversion (html2text over html5ever's tree builder, the
//! `pidroid-html-text` crate) runs in a process this core can kill, never in this one.
//!
//! html5ever and html2text have no depth, size or time limits, and hostile markup makes them
//! quadratic in time (one tag with 100k attributes; 100k nested `<div>`s) or memory (deep quotes
//! around `pre` line breaks). Rather than bounding the markup before it reaches them (Task 8's
//! outline, now gone), the whole fetched body (up to `web_fetch`'s `maxBytes`, at most
//! [`MAX_HTML_BYTES`]) goes to an [`HtmlTextRunner`], which gives up after [`CONVERT_TIMEOUT`]:
//! - desktop, the CLI and tests: [`ChildRunner`], a child process (`pidroid-html-text`, this
//!   package's binary, which links only the converter crate) with HTML on stdin and text on
//!   stdout, killed at the deadline, its address space capped at [`CHILD_MEMORY_BYTES`] and its
//!   CPU time at the deadline plus a margin (`RLIMIT_AS`, `RLIMIT_CPU`);
//! - Android: Kotlin's isolated `HtmlTextService` (`android:isolatedProcess`), reached through
//!   `HostBridge.htmlText` (`jni/bridge.rs`); its process is killed at the deadline, and the
//!   system's low-memory killer bounds its memory (owner decision 2026-11-27).
//!
//! A conversion that times out, crashes (out of memory included) or fails reaches the model as
//! a short message ([`TOO_COMPLEX`], [`NOT_CONVERTED`]); the runtime never sees the cause.
//!
//! Host function:
//!
//! | Function | Arguments | Result |
//! |---|---|---|
//! | `html_text` | `{html: {$buf}, maxBytes}` | `{text, cut}` or `{error}` |
//!
//! `cut` is true when the text was longer than `maxBytes` (at most [`MAX_TEXT_BYTES`]; cut at a
//! character boundary); `error` is the message for the model.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::FutureExt;
use serde_json::{json, Value};

pub use pidroid_html_wire::Text;
use pidroid_html_wire::WireError;

use crate::runtime::{HostFn, HostTable, Message};

/// The most HTML converted: `web_fetch`'s largest `maxBytes` (4 MiB). The JS tool never sends
/// more; a larger buffer is refused.
pub const MAX_HTML_BYTES: usize = 4 * 1024 * 1024;
/// The most text returned.
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;
/// How long one conversion may take, process start (or service bind) and data transfer included.
/// Measured (task-8b-report.md): real 4 MiB pages take at most 0.4 s on a desktop (release) and
/// 0.6 s on the run.cloud emulator with a cold service bind; a dense synthetic 4 MiB article
/// 0.8 s and 1.5 s. 3 s leaves a 2x margin over the emulator's worst ordinary case for slower
/// phones, while a hostile page costs at most 3 s of one core.
pub const CONVERT_TIMEOUT: Duration = Duration::from_secs(3);
/// The child process's address space cap (`RLIMIT_AS`, desktop). Real 4 MiB pages peak at about
/// 160 MB of address space and the densest synthetic 4 MiB page measured at about 350 MB
/// (task-8b-report.md); hostile ones grow without bound and are stopped here.
pub const CHILD_MEMORY_BYTES: u64 = 512 * 1024 * 1024;
/// The message for a page whose conversion timed out or crashed.
pub const TOO_COMPLEX: &str = "This page is too complex to convert to text.";
/// The message for a conversion that failed otherwise.
pub const NOT_CONVERTED: &str = "This page could not be converted to text.";

/// Why a conversion gave no text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConvertError {
    /// Not done by the deadline; the converter was killed.
    Timeout,
    /// The converter died (a signal, running out of memory, the service process gone).
    Crashed(String),
    /// The converter could not be run or reported an error.
    Failed(String),
}

impl std::fmt::Display for ConvertError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout => write!(f, "timed out"),
            Self::Crashed(e) => write!(f, "crashed: {e}"),
            Self::Failed(e) => write!(f, "failed: {e}"),
        }
    }
}

/// Runs the HTML converter where it can be killed. Blocking; called on a blocking thread.
pub trait HtmlTextRunner: Send + Sync {
    /// `html` as text, at most `max_out` bytes, or why not, within about `timeout`.
    fn convert(&self, html: &[u8], max_out: usize, timeout: Duration) -> Result<Text, ConvertError>;
}

/// The converter in a child process (desktop, the CLI and tests).
#[derive(Debug, Clone)]
pub struct ChildRunner {
    exe: PathBuf,
    memory: u64,
}

/// The converter binary's file name.
pub const CHILD_EXE: &str = "pidroid-html-text";

impl ChildRunner {
    /// Runs `exe` (a `pidroid-html-text` binary) with [`CHILD_MEMORY_BYTES`].
    pub fn new(exe: impl Into<PathBuf>) -> Self {
        Self {
            exe: exe.into(),
            memory: CHILD_MEMORY_BYTES,
        }
    }

    /// The same runner with an address space cap of `bytes`.
    pub fn with_memory(mut self, bytes: u64) -> Self {
        self.memory = bytes;
        self
    }

    /// `pidroid-html-text` next to the running executable (the CLI), or, for a test binary in
    /// `target/<profile>/deps`, in `target/<profile>`. Always an absolute path (never a bare name
    /// looked up on `PATH`); missing, every conversion fails `Failed`.
    pub fn beside_current_exe() -> Self {
        let exe = std::env::current_exe().ok();
        let dir = exe.as_deref().and_then(|e| e.parent());
        let mut candidates: Vec<PathBuf> = dir.iter().map(|d| d.join(CHILD_EXE)).collect();
        if let Some(d) = dir.filter(|d| d.file_name().is_some_and(|n| n == "deps")) {
            candidates.extend(d.parent().map(|p| p.join(CHILD_EXE)));
        }
        let found = candidates.iter().find(|c| c.is_file()).or(candidates.first()).cloned();
        // No executable path at all: an empty path, which never starts.
        Self::new(found.unwrap_or_default())
    }

    /// The binary this runner starts.
    pub fn exe(&self) -> &std::path::Path {
        &self.exe
    }
}

impl HtmlTextRunner for ChildRunner {
    #[cfg(unix)]
    fn convert(&self, html: &[u8], max_out: usize, timeout: Duration) -> Result<Text, ConvertError> {
        use std::os::unix::process::{CommandExt, ExitStatusExt};
        use std::process::{Command, Stdio};
        use wait_timeout::ChildExt;

        let started = Instant::now();
        let memory = self.memory;
        // The CPU backstop: the deadline plus a margin, in whole seconds.
        let cpu = timeout.as_secs() + 2;
        let mut cmd = Command::new(&self.exe);
        cmd.arg(max_out.to_string())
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
                let _ = stdin.write_all(html);
            });
            let reader = s.spawn(move || {
                let mut out = Vec::new();
                let _ = (&mut stdout).take(max_out as u64 + 1).read_to_end(&mut out);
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
                return Err(ConvertError::Failed(format!("{status}: {}", msg.trim())));
            }
            decode(out, max_out)
        })
    }

    #[cfg(not(unix))]
    fn convert(&self, _: &[u8], _: usize, _: Duration) -> Result<Text, ConvertError> {
        Err(ConvertError::Failed("no HTML converter on this platform".into()))
    }
}

/// Reads the converter's output: a stream without its status byte (a converter that died or was
/// killed part way, whatever its exit status) is `Crashed`.
pub fn decode(out: Vec<u8>, max_out: usize) -> Result<Text, ConvertError> {
    pidroid_html_wire::decode(out, max_out).map_err(|e| match e {
        WireError::Incomplete => ConvertError::Crashed(e.to_string()),
        WireError::Invalid(_) => ConvertError::Failed(e.to_string()),
    })
}

/// The `html_text` host function over `runner`.
pub fn host_fns(runner: Arc<dyn HtmlTextRunner>) -> HostTable {
    let f: HostFn = Arc::new(move |m: Message| {
        let runner = runner.clone();
        async move {
            let args: Value = serde_json::from_str(&m.json)
                .map_err(|e| format!("BadHandle: bad html_text arguments: {e}"))?;
            let idx = args["html"]["$buf"]
                .as_u64()
                .ok_or("BadHandle: html_text takes {html: bytes, maxBytes}")?;
            let max = args["maxBytes"]
                .as_u64()
                .map_or(MAX_TEXT_BYTES, |n| (n as usize).min(MAX_TEXT_BYTES));
            let mut bufs = m.bufs;
            if idx as usize >= bufs.len() {
                return Err("BadHandle: html_text: no such buffer".to_string());
            }
            let html = std::mem::take(&mut bufs[idx as usize]);
            if html.len() > MAX_HTML_BYTES {
                return Err(format!(
                    "BadHandle: html_text takes at most {MAX_HTML_BYTES} bytes, not {}",
                    html.len()
                ));
            }
            let started = Instant::now();
            let len = html.len();
            let res = tokio::task::spawn_blocking(move || {
                runner.convert(&html, max, CONVERT_TIMEOUT)
            })
            .await
            .map_err(|e| format!("BadHandle: html_text panicked: {e}"))?;
            let reply = match res {
                Ok(t) => json!({ "text": t.text, "cut": t.cut }),
                Err(e) => {
                    log::warn!(
                        target: "pidroid::html_text",
                        "converting {len} bytes of HTML {e} after {} ms",
                        started.elapsed().as_millis()
                    );
                    let msg = match e {
                        ConvertError::Timeout | ConvertError::Crashed(_) => TOO_COMPLEX,
                        ConvertError::Failed(_) => NOT_CONVERTED,
                    };
                    json!({ "error": msg })
                }
            };
            Ok(Message::json(reply.to_string()))
        }
        .boxed()
    });
    HostTable::from([("html_text".to_string(), f)])
}
