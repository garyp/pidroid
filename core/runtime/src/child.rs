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

use std::collections::HashMap;
use std::fs::File;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::FutureExt;

use crate::runtime::{
    AgentRuntime, HostFn, HostTable, Message, ModuleCode, ModuleSource, QuickJsSandbox,
    RuntimeError, RuntimeHandle, RuntimeLimits, SandboxError, SandboxJob, SandboxLimits,
    SandboxRuntime, Trust,
};
#[cfg(feature = "test-hooks")]
use crate::wire::write_frame;
use crate::wire::{
    check_message, read_message, read_runtime, write_message, write_runtime, RuntimeChild,
    RuntimeCore, SandboxChild, SandboxCore, WireModule, WireRuntimeError, WireSandboxError,
    MAX_COMPILE_FRAME_BYTES, MAX_COMPILE_MODULES, MAX_COMPILE_NAME_BYTES, MAX_HEADER_BYTES,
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

// ---------------------------------------------------------------------------------------------
// The agent's runtime in a child process (Part B).
// ---------------------------------------------------------------------------------------------

/// How often the child shows the core it is alive ([`RuntimeChild::Alive`]) while a request is
/// in flight. The core's wall (at least 10 s) counts silence from the last frame.
const HEARTBEAT: Duration = Duration::from_secs(1);

/// The runtime child's state shared by its threads: the output pipe, and the requests it has
/// made of the core and waits on.
struct RuntimeShared {
    output: Mutex<File>,
    /// Host calls waiting for their `HostReply`, by id.
    host_waiting: Mutex<HashMap<u64, HostWaiter>>,
    /// The one import request (the engine thread asks one at a time) waiting for its answer.
    module_waiting: Mutex<Option<(u64, std::sync::mpsc::SyncSender<RuntimeCore>)>>,
    /// The child's request ids: host calls and imports share one sequence.
    next_id: AtomicU64,
    /// Core requests not yet answered.
    in_flight: AtomicUsize,
    /// Whether [`RuntimeChild::Limit`] went out.
    limit_sent: AtomicBool,
    /// The bytecode the core loaded under a name other than `agent` ([`RuntimeCore::LoadBytecode`]),
    /// by name, for the imports (static or dynamic) that name it. The bytes are leaked: QuickJS
    /// points into them until the process exits.
    bytecode: Mutex<HashMap<String, &'static [u8]>>,
    /// Whether the core has sent any bytecode of its own (a `LoadBytecode` with a buffer). From
    /// then on a name nothing was loaded under is an error, never the embedded chunk, so a boot
    /// that mixes supplied and embedded modules cannot quietly run base code (transitional, with
    /// the fallback: Phase 7 Task 8 removes both).
    core_supplied: AtomicBool,
}

type HostWaiter = tokio::sync::oneshot::Sender<(Result<(), String>, Message)>;

impl RuntimeShared {
    /// Sends `msg` with `body`; a broken pipe ends the process.
    fn send(&self, msg: RuntimeChild, body: &Message) {
        let mut out = self.output.lock().unwrap_or_else(|e| e.into_inner());
        if write_runtime(&mut *out, msg, body).is_err() {
            exit_now();
        }
    }

    /// Answers core request `id` with `res`, after [`RuntimeChild::Limit`] if the runtime has hit
    /// a limit that was not reported yet. A result too large to send becomes a `Js` error.
    fn reply(&self, rt: &RuntimeHandle, id: u64, res: Result<Message, RuntimeError>) {
        let mut out = self.output.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(culprit) = AgentRuntime::limit_culprit(rt) {
            if !self.limit_sent.swap(true, Ordering::SeqCst)
                && write_runtime(
                    &mut *out,
                    RuntimeChild::Limit { culprit },
                    &Message::default(),
                )
                .is_err()
            {
                exit_now();
            }
        }
        let (result, body) = match res {
            Ok(m) => (Ok(()), m),
            Err(e) => (Err(wire_error(e)), Message::default()),
        };
        match write_runtime(&mut *out, RuntimeChild::CallReply { id, result }, &body) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {
                let too_big = RuntimeChild::CallReply {
                    id,
                    result: Err(WireRuntimeError::Js(bounded(format!(
                        "the result is too large to send: {e}"
                    )))),
                };
                if write_runtime(&mut *out, too_big, &Message::default()).is_err() {
                    exit_now();
                }
            }
            Err(_) => exit_now(),
        }
    }

    fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::SeqCst)
    }
}

fn wire_error(e: RuntimeError) -> WireRuntimeError {
    match e {
        RuntimeError::HeapExhausted => WireRuntimeError::HeapExhausted,
        RuntimeError::CpuBudgetExceeded => WireRuntimeError::CpuBudgetExceeded,
        RuntimeError::Poisoned => WireRuntimeError::Poisoned,
        RuntimeError::Js(e) => WireRuntimeError::Js(bounded(e)),
    }
}

/// The runtime's imports, asked of the core: each request waits on the engine thread for the
/// answer the input loop hands over. A broken pipe or a wrong answer ends the process.
struct CoreModules(Arc<RuntimeShared>);

impl CoreModules {
    fn ask(&self, ask: impl FnOnce(u64) -> RuntimeChild) -> RuntimeCore {
        let id = self.0.next_id();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        *self
            .0
            .module_waiting
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some((id, tx));
        self.0.send(ask(id), &Message::default());
        rx.recv().unwrap_or_else(|_| exit_now())
    }
}

impl ModuleSource for CoreModules {
    fn resolve(&self, base: &str, name: &str) -> Result<String, String> {
        check_names(base, name)?;
        match self.ask(|id| RuntimeChild::Resolve {
            id,
            base: base.to_string(),
            name: name.to_string(),
        }) {
            RuntimeCore::Resolved { result, .. } => result,
            _ => exit_now(),
        }
    }

    fn load(&self, name: &str) -> Result<ModuleCode, String> {
        check_names("", name)?;
        match self.ask(|id| RuntimeChild::Load {
            id,
            name: name.to_string(),
        }) {
            RuntimeCore::ModuleReply { result, .. } => match result? {
                WireModule::Source(s) => Ok(ModuleCode::Source(s)),
                WireModule::Bytecode { name } => self.0.loaded_bytecode(&name),
            },
            _ => exit_now(),
        }
    }
}

/// The host function `name` of the child's runtime: forwards each call to the core as a
/// [`RuntimeChild::HostCall`] and waits for its [`RuntimeCore::HostReply`]. A request over a
/// message cap is refused here, as the engine refuses one over its own.
fn remote_host_fn(shared: Arc<RuntimeShared>, name: String) -> HostFn {
    Arc::new(move |m: Message| {
        let shared = shared.clone();
        let name = name.clone();
        async move {
            let lens: Vec<usize> = m.bufs.iter().map(Vec::len).collect();
            check_message(m.json.len(), &lens)?;
            let id = shared.next_id();
            let (tx, rx) = tokio::sync::oneshot::channel();
            shared
                .host_waiting
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, tx);
            shared.send(RuntimeChild::HostCall { id, name }, &m);
            match rx.await {
                Ok((Ok(()), reply)) => Ok(reply),
                Ok((Err(e), _)) => Err(e),
                // The input loop is gone: the process is ending.
                Err(_) => Err("the core went away".to_string()),
            }
        }
        .boxed()
    })
}

/// The bytecode of module `name`, for an import the core answered with
/// [`WireModule::Bytecode`]: what the core loaded under that name, else (transitional, until the
/// core hands over every module, Phase 7 Task 8) the child's own embedded chunk.
impl RuntimeShared {
    fn loaded_bytecode(&self, name: &str) -> Result<ModuleCode, String> {
        let held = self
            .bytecode
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            .copied();
        match held {
            Some(bytes) => Ok(ModuleCode::Bytecode(bytes)),
            None if self.core_supplied.load(Ordering::SeqCst) => Err(format!(
                "no bytecode was loaded under {name}: the core supplied its own modules, so the embedded chunk is not used"
            )),
            None => chunk_bytecode(name),
        }
    }
}

/// Loads the bytecode of [`RuntimeCore::LoadBytecode`]. With no buffer (transitional, Phase 7
/// Task 8: the core's `load_embedded_bytecode`) it is the child's own embedded copy of module
/// `name`. `agent` is evaluated now; any other name
/// is checked (version byte, length) and kept for the imports that name it, which load and
/// evaluate it when the bundle first needs it (a chunk the bundle imports lazily may never be); the
/// name it was compiled as is checked then (QuickJS reads a module's imports before the name can be
/// compared, so a mismatch cannot be found without loading what it imports).
async fn load_bytecode(
    shared: Arc<RuntimeShared>,
    rt: RuntimeHandle,
    name: String,
    body: Message,
    trust: Trust,
) -> Result<Message, RuntimeError> {
    if !body.json.is_empty() || body.bufs.len() > 1 {
        return Err(RuntimeError::Js(
            "LoadBytecode carries exactly one buffer".into(),
        ));
    }
    let bytes: &'static [u8] = match body.bufs.into_iter().next() {
        Some(bytes) => {
            let bytes = RuntimeHandle::leak_bytecode(bytes)?;
            shared.core_supplied.store(true, Ordering::SeqCst);
            bytes
        }
        None => crate::bundle::embedded_bytecode(&name).ok_or_else(|| {
            RuntimeError::Js(format!(
                "the runtime child has no embedded bytecode named {name}"
            ))
        })?,
    };
    if name == crate::runtime::AGENT_MODULE {
        rt.load_static_bytecode(&name, bytes, trust).await?;
    } else {
        crate::runtime::check_bytecode_header(bytes).map_err(RuntimeError::Js)?;
        shared
            .bytecode
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(name, bytes);
    }
    Ok(Message::default())
}

/// Compiles the bundle of [`RuntimeCore::CompileBundle`]: the sources it carries (see there) to
/// bytecode, in the shape the reply documents.
async fn compile_bundle(rt: RuntimeHandle, body: Message) -> Result<Message, RuntimeError> {
    let js = |m: String| RuntimeError::Js(m);
    let names: Vec<String> = serde_json::from_str(&body.json).map_err(|e| {
        js(format!(
            "CompileBundle names are not a JSON array of strings: {e}"
        ))
    })?;
    if names.len() >= MAX_COMPILE_MODULES || body.bufs.len() != names.len() + 1 {
        return Err(js(format!(
            "CompileBundle: {} names and {} sources",
            names.len(),
            body.bufs.len()
        )));
    }
    if names.iter().any(|n| n.len() > MAX_COMPILE_NAME_BYTES) {
        return Err(js("CompileBundle: a module name is too long".into()));
    }
    if body.buf_bytes() > MAX_COMPILE_FRAME_BYTES {
        return Err(js("CompileBundle: the sources are over the cap".into()));
    }
    let mut sources = body.bufs.into_iter().map(|b| {
        String::from_utf8(b).map_err(|_| js("CompileBundle: a source is not UTF-8".into()))
    });
    let entry = sources.next().expect("the entry's source")?;
    let modules: Vec<(String, String)> = names
        .into_iter()
        .zip(sources)
        .map(|(n, s)| s.map(|s| (n, s)))
        .collect::<Result<_, _>>()?;
    let compiled = rt.compile_bundle(&entry, &modules).await?;
    if compiled.iter().map(|(_, b)| b.len()).sum::<usize>() > MAX_COMPILE_FRAME_BYTES {
        return Err(js("CompileBundle: the bytecode is over the cap".into()));
    }
    let names: Vec<&str> = compiled.iter().map(|(n, _)| n.as_str()).collect();
    let json = serde_json::to_string(&names).map_err(|e| js(e.to_string()))?;
    Ok(Message {
        json,
        bufs: compiled.into_iter().map(|(_, b)| b).collect(),
    })
}

fn trust(bundled: bool) -> Trust {
    if bundled {
        Trust::Bundled
    } else {
        Trust::Untrusted
    }
}

/// Serves the agent's runtime (Part B): reads [`RuntimeCore::Start`], starts one QuickJS runtime
/// ([`RuntimeHandle`], as `QuickJsFactory` does) whose host table holds one forwarding function
/// per name the core listed, answers `Start` as request 0, then serves the core's requests
/// concurrently until its input ends, [`RuntimeCore::Shutdown`] or a frame out of protocol, and
/// exits. Never returns.
///
/// - Loads and calls run as tasks; each ends with one [`RuntimeChild::CallReply`], after a
///   [`RuntimeChild::Limit`] once the runtime has hit a limit.
/// - Imports are asked of the core ([`CoreModules`]); a `Bytecode` answer names bytecode the
///   core loaded under that name ([`RuntimeCore::LoadBytecode`]).
/// - While a request is in flight, a thread pings the engine thread about once a second and
///   sends [`RuntimeChild::Alive`] when it answers, so the core's wall sees a wedged engine.
pub fn serve_runtime(input: File, output: File) -> ! {
    serve_runtime_ignoring(input, output, None)
}

/// Test hooks only: [`serve_runtime`] that never answers a `Call` of export `ignored` (and so
/// keeps heartbeating while it is in flight), as a taken-over child that ignores the core's Stop
/// (`pidroid-runtime hostile-runtime ignore-stop`, Phase 4b carry a).
#[cfg(feature = "test-hooks")]
pub fn serve_runtime_ignoring_export(input: File, output: File, ignored: &str) -> ! {
    serve_runtime_ignoring(input, output, Some(ignored))
}

fn serve_runtime_ignoring(input: File, output: File, ignored: Option<&str>) -> ! {
    std::panic::set_hook(Box::new(|info| {
        eprintln!("pidroid-runtime: {info}");
        exit_now();
    }));
    let mut input = input;
    let (limits, names) = match read_runtime::<RuntimeCore>(&mut input) {
        Ok((
            RuntimeCore::Start {
                heap_bytes,
                cpu_slice_ms,
                trusted_load_ms,
                host,
            },
            _,
        )) => (
            RuntimeLimits {
                heap_bytes: usize::try_from(heap_bytes).unwrap_or(usize::MAX),
                cpu_slice: Duration::from_millis(cpu_slice_ms),
                trusted_load_slice: Duration::from_millis(trusted_load_ms),
            },
            host,
        ),
        _ => exit_now(),
    };
    let shared = Arc::new(RuntimeShared {
        output: Mutex::new(output),
        host_waiting: Mutex::default(),
        module_waiting: Mutex::default(),
        next_id: AtomicU64::new(1),
        in_flight: AtomicUsize::new(0),
        limit_sent: AtomicBool::new(false),
        bytecode: Mutex::default(),
        core_supplied: AtomicBool::new(false),
    });
    let host: HostTable = names
        .into_iter()
        .map(|n| (n.clone(), remote_host_fn(shared.clone(), n)))
        .collect();
    let tasks = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(_) => exit_now(),
    };
    let modules: Arc<dyn ModuleSource> = Arc::new(CoreModules(shared.clone()));
    let rt = match RuntimeHandle::spawn_with_modules(limits, host, modules) {
        Ok(rt) => rt,
        Err(e) => {
            shared.reply_start(Err(e));
            exit_now()
        }
    };
    shared.reply_start(Ok(()));

    {
        let shared = shared.clone();
        let rt = rt.clone();
        let handle = tasks.handle().clone();
        let spawned = std::thread::Builder::new()
            .name("pidroid-alive".into())
            .spawn(move || loop {
                std::thread::sleep(HEARTBEAT);
                if shared.in_flight.load(Ordering::SeqCst) == 0 {
                    continue;
                }
                if !handle.block_on(rt.ping()) {
                    exit_now();
                }
                shared.send(RuntimeChild::Alive, &Message::default());
            });
        if spawned.is_err() {
            exit_now();
        }
    }

    let mut last_id = 0u64;
    loop {
        let (msg, body) = match read_runtime::<RuntimeCore>(&mut input) {
            Ok(frame) => frame,
            Err(_) => exit_now(),
        };
        let request = match &msg {
            RuntimeCore::LoadModule { id, .. }
            | RuntimeCore::LoadBytecode { id, .. }
            | RuntimeCore::CompileBundle { id, .. }
            | RuntimeCore::Call { id, .. } => Some(*id),
            _ => None,
        };
        if let Some(id) = request {
            if id <= last_id {
                exit_now();
            }
            last_id = id;
            shared.in_flight.fetch_add(1, Ordering::SeqCst);
        }
        let run =
            |id: u64, op: futures::future::BoxFuture<'static, Result<Message, RuntimeError>>| {
                let shared = shared.clone();
                let rt = rt.clone();
                tasks.spawn(async move {
                    let res = op.await;
                    shared.reply(&rt, id, res);
                    shared.in_flight.fetch_sub(1, Ordering::SeqCst);
                });
            };
        match msg {
            RuntimeCore::LoadModule {
                id,
                name,
                source,
                bundled,
            } => {
                let rt = rt.clone();
                run(
                    id,
                    async move {
                        rt.load_module_with(&name, source, trust(bundled))
                            .await
                            .map(|()| Message::default())
                    }
                    .boxed(),
                );
            }
            RuntimeCore::LoadBytecode { id, name, bundled } => {
                run(
                    id,
                    load_bytecode(shared.clone(), rt.clone(), name, body, trust(bundled)).boxed(),
                );
            }
            RuntimeCore::CompileBundle { id, .. } => {
                run(id, compile_bundle(rt.clone(), body).boxed());
            }
            // Never answered: in flight for good (test hooks only; `None` in a release).
            RuntimeCore::Call { export, .. } if ignored == Some(export.as_str()) => {}
            RuntimeCore::Call { id, module, export } => {
                let rt = rt.clone();
                run(
                    id,
                    async move { rt.call(&module, &export, body).await }.boxed(),
                );
            }
            RuntimeCore::HostReply { id, result } => {
                let waiter = shared
                    .host_waiting
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                match waiter {
                    Some(tx) => {
                        let _ = tx.send((result, body));
                    }
                    None => exit_now(),
                }
            }
            answer @ (RuntimeCore::ModuleReply { .. } | RuntimeCore::Resolved { .. }) => {
                let id = match &answer {
                    RuntimeCore::ModuleReply { id, .. } | RuntimeCore::Resolved { id, .. } => *id,
                    _ => unreachable!(),
                };
                let waiting = shared
                    .module_waiting
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();
                match waiting {
                    Some((want, tx)) if want == id => {
                        let _ = tx.send(answer);
                    }
                    _ => exit_now(),
                }
            }
            RuntimeCore::Start { .. } | RuntimeCore::Shutdown => exit_now(),
        }
    }
}

impl RuntimeShared {
    /// Answers `Start` (request 0): [`RuntimeChild::Started`] with this build's Durable version
    /// and interface version, or the error as `CallReply { id: 0 }`.
    fn reply_start(&self, res: Result<(), RuntimeError>) {
        let msg = match res {
            Ok(()) => started(),
            Err(e) => RuntimeChild::CallReply {
                id: 0,
                result: Err(wire_error(e)),
            },
        };
        let mut out = self.output.lock().unwrap_or_else(|e| e.into_inner());
        if write_runtime(&mut *out, msg, &Message::default()).is_err() {
            exit_now();
        }
    }
}

/// The answer to `Start` once the engine is up.
fn started() -> RuntimeChild {
    RuntimeChild::Started {
        durable: crate::bundle::DURABLE_VERSION.to_string(),
        interface: crate::bundle::INTERFACE_VERSION,
    }
}

/// Test hooks only: the hostile modes of `pidroid-runtime hostile-runtime <case>`. Each answers
/// `Start`, then breaks the runtime protocol in its own way once the core sends a `Call`.
#[cfg(feature = "test-hooks")]
pub fn serve_hostile_runtime(case: &str, input: File, output: File) -> ! {
    let mut input = input;
    let mut output = output;
    let host = match read_runtime::<RuntimeCore>(&mut input) {
        Ok((RuntimeCore::Start { host, .. }, _)) => host,
        _ => exit_now(),
    };
    fn send_to(output: &mut File, msg: RuntimeChild, body: Message) {
        if write_runtime(output, msg, &body).is_err() {
            exit_now();
        }
    }
    // `bad-start` refuses to start (its input stays open, so the core's writer stays up);
    // `wrong-build` starts with another Durable version than the core's.
    let answer = match case {
        "bad-start" => RuntimeChild::CallReply {
            id: 0,
            result: Err(WireRuntimeError::Js("no".into())),
        },
        "wrong-build" => RuntimeChild::Started {
            durable: "0.0.0-other".into(),
            interface: crate::bundle::INTERFACE_VERSION,
        },
        _ => started(),
    };
    send_to(&mut output, answer, Message::default());
    match case {
        // Closes its input and stays up, silent: the core's next write fails.
        "close-stdin" => {
            drop(input);
            // `input` is a copy: fd 0 is the pipe's other read end.
            // SAFETY: closes the process's own stdin, which nothing else here uses.
            unsafe { libc::close(0) };
            loop {
                std::thread::sleep(Duration::from_secs(60));
            }
        }
        // Leaves a grandchild holding its output (in its process group), then stays silent:
        // only a kill of the whole group ends that output.
        "fork-hold"
            if std::process::Command::new("/bin/sleep")
                .arg("1000")
                .stdin(std::process::Stdio::null())
                .spawn()
                .is_err() =>
        {
            exit_now();
        }
        _ => {}
    }
    let mut broke = false;
    loop {
        let Ok((msg, _)) = read_runtime::<RuntimeCore>(&mut input) else {
            exit_now()
        };
        let RuntimeCore::Call { id, .. } = msg else {
            continue;
        };
        if broke {
            continue;
        }
        broke = true;
        let mut send = |msg: RuntimeChild, body: Message| send_to(&mut output, msg, body);
        match case {
            // Never answers, never pings.
            "silent" => {}
            // A host function the core never listed.
            "unknown-host" => send(
                RuntimeChild::HostCall {
                    id: 1,
                    name: "no-such-host".into(),
                },
                Message::json("[]"),
            ),
            // A reply to a request the core never made.
            "reply-id-mismatch" => send(
                RuntimeChild::CallReply {
                    id: id + 1000,
                    result: Ok(()),
                },
                Message::json("null"),
            ),
            // The same host call id twice.
            "host-id-reuse" => {
                let name = host.first().cloned().unwrap_or_default();
                let call = || RuntimeChild::HostCall {
                    id: 1,
                    name: name.clone(),
                };
                send(call(), Message::json("[]"));
                send(call(), Message::json("[]"));
            }
            // A reply whose head lists more buffer bytes than one message may carry.
            "oversize-reply" => {
                let head = serde_json::json!({
                    "msg": {"Head": {"msg": {"CallReply": {"id": id, "result": {"Ok": null}}},
                                     "parts": [0, crate::runtime::MAX_CALL_BYTES + 1]}},
                    "bufs": []
                });
                let _ = write_frame(&mut output, &head["msg"], &[]);
            }
            // Host calls without end (`-big`: each with 8 MiB of buffers), never reading the
            // core's replies.
            "host-flood" | "host-flood-big" => {
                let name = host.first().cloned().unwrap_or_default();
                let bufs = if case == "host-flood-big" {
                    vec![vec![0u8; 8 << 20]]
                } else {
                    Vec::new()
                };
                for n in 1u64.. {
                    send(
                        RuntimeChild::HostCall {
                            id: n,
                            name: name.clone(),
                        },
                        Message {
                            json: "[]".into(),
                            bufs: bufs.clone(),
                        },
                    );
                }
            }
            // Blames an extension the core never loaded.
            "foreign-culprit" => {
                send(
                    RuntimeChild::Limit {
                        culprit: Some("ghost@1.0.0".into()),
                    },
                    Message::default(),
                );
                send(
                    RuntimeChild::CallReply {
                        id,
                        result: Err(WireRuntimeError::CpuBudgetExceeded),
                    },
                    Message::default(),
                );
            }
            // Never answers (after `close-stdin`/`fork-hold`'s set-up).
            "fork-hold" | "bad-start" => {}
            _ => exit_now(),
        }
    }
}
