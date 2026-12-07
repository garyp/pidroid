//! The child's side of a sandbox job (Phase 4, W1 Part A): one [`QuickJsSandbox`] job in a
//! process of its own, talking to the core over two pipes in [`crate::wire`] frames. The core
//! enforces the job's wall time by killing the process, and treats every frame from it as
//! hostile.
//!
//! The process is never reused: it reads one [`SandboxCore::Job`], runs it with an empty host
//! table and its imports asked of the core ([`RemoteModules`]), sends one
//! [`SandboxChild::Done`] and exits with `_exit`, which does not wait for the engine's thread.
//! It also exits at once when its input ends or breaks, on a frame it does not expect, when its
//! output breaks and on a panic: the core sees its output end without `Done`.

use std::fs::File;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::runtime::{
    HostTable, Message, ModuleCode, ModuleSource, QuickJsSandbox, RuntimeLimits, SandboxError,
    SandboxJob, SandboxLimits, SandboxRuntime,
};
use crate::wire::{
    read_message, write_message, SandboxChild, SandboxCore, WireModule, WireSandboxError,
    MAX_HEADER_BYTES,
};

/// The child's own wall for the job: the core kills it at the job's wall long before this.
const CHILD_WALL: Duration = Duration::from_secs(24 * 60 * 60);
/// Most bytes of a `Js` error's text the child sends (it must fit a frame's header).
const MAX_ERROR_BYTES: usize = MAX_HEADER_BYTES / 2;

/// Ends the process at once, without unwinding, flushing or joining any thread.
pub(crate) fn exit_now() -> ! {
    // SAFETY: `_exit` is always safe to call; it ends the process.
    unsafe { libc::_exit(0) }
}

/// The pipes to the core: one request and its answer at a time.
struct Pipes {
    input: File,
    output: File,
}

/// A [`ModuleSource`] that asks the core over frames: each `resolve` and `load` is a request
/// frame and waits for the core's answer to it. A broken pipe, or an answer that is not the
/// one asked for, ends the process.
struct RemoteModules {
    pipes: Arc<Mutex<Pipes>>,
    next_id: AtomicU64,
}

impl RemoteModules {
    fn ask(&self, ask: impl FnOnce(u64) -> SandboxChild) -> SandboxCore {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut pipes = self.pipes.lock().unwrap_or_else(|e| e.into_inner());
        if write_message(&mut pipes.output, ask(id), &[]).is_err() {
            exit_now();
        }
        match read_message::<SandboxCore>(&mut pipes.input) {
            Ok((answer, bufs)) if bufs.is_empty() => match &answer {
                SandboxCore::Resolved { id: got, .. }
                | SandboxCore::ModuleReply { id: got, .. }
                    if *got == id =>
                {
                    answer
                }
                _ => exit_now(),
            },
            _ => exit_now(),
        }
    }
}

/// The embedded bytecode of chunk `name`, or the refusal.
fn chunk_bytecode(name: &str) -> Result<ModuleCode, String> {
    crate::bundle::BUNDLE_CHUNKS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, b)| ModuleCode::Bytecode(b))
        .ok_or_else(|| format!("bytecode {name} names no agent chunk"))
}

/// Most bytes of the module names in one request: escaped as JSON (at most 6 bytes a byte), they
/// still fit a frame's header.
const MAX_NAME_BYTES: usize = MAX_HEADER_BYTES / 8;

/// Refuses names too long to ask the core about, rather than send it a frame over its cap.
fn check_names(base: &str, name: &str) -> Result<(), String> {
    if base.len() + name.len() > MAX_NAME_BYTES {
        return Err(format!(
            "a module name is too long: imports name at most {MAX_NAME_BYTES} bytes"
        ));
    }
    Ok(())
}

impl ModuleSource for RemoteModules {
    fn resolve(&self, base: &str, name: &str) -> Result<String, String> {
        check_names(base, name)?;
        let answer = self.ask(|id| SandboxChild::Resolve {
            id,
            base: base.to_string(),
            name: name.to_string(),
        });
        match answer {
            SandboxCore::Resolved { result, .. } => result,
            _ => exit_now(),
        }
    }

    fn load(&self, name: &str) -> Result<ModuleCode, String> {
        check_names("", name)?;
        let answer = self.ask(|id| SandboxChild::Load {
            id,
            name: name.to_string(),
        });
        match answer {
            SandboxCore::ModuleReply { result, .. } => match result? {
                WireModule::Source(s) => Ok(ModuleCode::Source(s)),
                WireModule::Bytecode { name } => chunk_bytecode(&name),
            },
            _ => exit_now(),
        }
    }
}

/// `text` cut to [`MAX_ERROR_BYTES`] at a character boundary.
fn bounded(mut text: String) -> String {
    if text.len() > MAX_ERROR_BYTES {
        let mut end = MAX_ERROR_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

/// Serves one sandbox job (module doc): reads the job from `input`, runs it, writes `Done` to
/// `output` and exits. Never returns.
///
/// A reply too large for a frame is sent as a `Js` error instead, so a compliant child never
/// sends the core a frame it must treat as a breach.
pub fn serve_sandbox(input: File, output: File) -> ! {
    std::panic::set_hook(Box::new(|info| {
        eprintln!("pidroid-runtime: {info}");
        exit_now();
    }));
    let mut input = input;
    let job = match read_message::<SandboxCore>(&mut input) {
        Ok((
            SandboxCore::Job {
                module,
                export,
                args_json,
                load_bundle,
                heap_bytes,
                cpu_slice_ms,
                trusted_load_ms,
            },
            bufs,
        )) => {
            let pipes = Arc::new(Mutex::new(Pipes { input, output }));
            let remote: Arc<dyn ModuleSource> = Arc::new(RemoteModules {
                pipes: pipes.clone(),
                next_id: AtomicU64::new(1),
            });
            // With `load_bundle`, `QuickJsSandbox` wraps it in `AgentChunks`, which serves
            // the bundle's chunks from the embedded bytecode and asks the core for nothing else.
            let modules = remote;
            let limits = SandboxLimits {
                runtime: RuntimeLimits {
                    heap_bytes: usize::try_from(heap_bytes).unwrap_or(usize::MAX),
                    cpu_slice: Duration::from_millis(cpu_slice_ms),
                    trusted_load_slice: Duration::from_millis(trusted_load_ms),
                },
                wall: CHILD_WALL,
            };
            (
                SandboxJob {
                    host: HostTable::new(),
                    modules,
                    load_bundle,
                    module,
                    export,
                    args: Message {
                        json: args_json,
                        bufs,
                    },
                    limits,
                },
                pipes,
            )
        }
        _ => exit_now(),
    };
    let (job, pipes) = job;
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
    {
        Ok(rt) => rt,
        Err(_) => exit_now(),
    };
    let res = rt.block_on(QuickJsSandbox.run(job));
    let (done, bufs) = match res {
        Ok(m) => (SandboxChild::Done { result: Ok(m.json) }, m.bufs),
        Err(e) => {
            let e = match e {
                SandboxError::Limit => WireSandboxError::Limit,
                SandboxError::TimedOut(s) => WireSandboxError::TimedOut(s),
                SandboxError::Js(e) => WireSandboxError::Js(bounded(e)),
                // The engine did not start: the core sees the process end without `Done`.
                SandboxError::Start(_) => exit_now(),
            };
            (SandboxChild::Done { result: Err(e) }, Vec::new())
        }
    };
    let mut pipes = pipes.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(e) = write_message(&mut pipes.output, done, &bufs) {
        if e.kind() == std::io::ErrorKind::InvalidInput {
            let too_big = SandboxChild::Done {
                result: Err(WireSandboxError::Js(format!(
                    "the job's result is too large to send: {e}"
                ))),
            };
            let _ = write_message(&mut pipes.output, too_big, &[]);
        }
    }
    exit_now()
}

/// Test hooks only: the hostile modes of `pidroid-runtime hostile <case>`, each sending the core
/// a frame it must treat as a breach (Review Focus 4). Never in a build without `test-hooks`.
#[cfg(feature = "test-hooks")]
pub fn serve_hostile(case: &str, input: File, output: File) -> ! {
    use std::io::Write;
    let mut input = input;
    let mut output = output;
    // Every case reads the job first, so the core is waiting on the child's frames.
    if read_message::<SandboxCore>(&mut input).is_err() {
        exit_now();
    }
    let stall = || loop {
        std::thread::sleep(Duration::from_secs(3600));
    };
    match case {
        // A frame's length and part of its header, then nothing.
        "stall-mid-frame" => {
            let _ = output.write_all(&[64, 0, 0, 0, 32, 0, 0, 0, b'{']);
            let _ = output.flush();
            stall()
        }
        // A frame's length and part of its header, then the end of the stream.
        "eof-mid-frame" => {
            let _ = output.write_all(&[64, 0, 0, 0, 32, 0, 0, 0, b'{']);
            let _ = output.flush();
            exit_now()
        }
        // A length over the frame cap, then nothing (the core must not wait for the rest).
        "oversize-frame" => {
            let _ = output.write_all(&(((16u32 << 20) + 1).to_le_bytes()));
            let _ = output.flush();
            stall()
        }
        // The same request id twice.
        "reused-id" => {
            let ask = |id| SandboxChild::Resolve {
                id,
                base: "m".into(),
                name: "x".into(),
            };
            let _ = write_message(&mut output, ask(1), &[]);
            let _ = read_message::<SandboxCore>(&mut input);
            let _ = write_message(&mut output, ask(1), &[]);
            stall()
        }
        // A request with buffers, which no request carries.
        "request-with-buffers" => {
            let ask = SandboxChild::Load {
                id: 1,
                name: "m".into(),
            };
            let _ = write_message(&mut output, ask, &[vec![0]]);
            stall()
        }
        _ => exit_now(),
    }
}
