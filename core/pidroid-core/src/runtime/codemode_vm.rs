//! The codemode VM (plan 2c, option A′): one script of upstream pi-codemode on a native rquickjs
//! runtime of its own, on its own `pidroid-codemode` thread.
//!
//! This is a port of pi-codemode 1.7.0's `dist/runtime/vm.js` (`startVm`, L122–292), with the
//! interrupt accounting of `dist/runtime/inline.js` (`inlineLauncher`, L15–53). The JS that runs
//! is upstream's own: `PRELUDE_SOURCE` (`dist/runtime/prelude-source.js`), byte for byte, whose
//! only native function is `bridge`. Messages are upstream's protocol
//! (`dist/runtime/protocol.d.ts`): [`VmStart`] is `VmStartData`, [`VmMessage`] is
//! `WorkerToHostMessage` and [`VmReply`] is the `result` of `HostToWorkerMessage`, with the same
//! JSON.
//!
//! Deterministic mode (`VmStart::deterministic`, which Durable's codemode tool always uses) is
//! upstream's (`vm.js` L23–36): a virtual clock that moves only with delivered results, a seeded
//! `Math.random`, UTC, no `WeakRef` or `FinalizationRegistry`, results applied in `seq` order,
//! and `started`/`idle` messages. quickjs-wasi gets the clock, randomness and timezone from WASI
//! hooks; native quickjs-ng reads the process's, so `codemode_layer.js` rebuilds them in JS
//! before the prelude freezes the built-ins, and `readNow` (a native closure over this run's
//! clock) is the layer's only way to the clock.
//!
//! Limits: the heap cap ([`CappedAllocator`]), QuickJS's stack guard, and an interrupt budget
//! counted in interrupt polls (QuickJS polls every 10,000 or so operations, and the drain polls
//! every [`JOBS_PER_POLL`] promise jobs). Past the budget the VM is `exhausted`
//! ([`VmSession::exhausted`]): as in `inline.js` L24–48 the flag lives outside the VM, and the
//! VM's own terminal message (a crash or a failed done) stays upstream's; the host reports the
//! budget as the cause.

use std::collections::BTreeMap;
use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use rquickjs::context::intrinsic;
use rquickjs::context::EvalOptions;
use rquickjs::function::{Rest, This};
use rquickjs::{qjs, Coerced, Context, Ctx, FromJs, Function, Object, Persistent, Runtime, Value};
use serde::{Deserialize, Serialize};

use super::quickjs::{CappedAllocator, Tripwire};

/// pi-codemode 1.7.0's `PRELUDE_SOURCE`, copied by `build.rs` from what `runtime-js/build.mjs`
/// wrote (`dist/codemode-prelude.js`).
pub const PRELUDE_SOURCE: &str = include_str!(env!("PIDROID_CODEMODE_PRELUDE"));
/// The determinism layer, evaluated before the prelude in deterministic mode.
pub const LAYER_SOURCE: &str = include_str!("codemode_layer.js");

/// Bumped whenever this module or the layer changes what a deterministic script observes beyond
/// what the fingerprint's other parts capture (upstream's `DETERMINISTIC_VERSION`, `vm.js` L44).
pub const PIDROID_DETERMINISTIC_VERSION: u32 = 1;
/// The rquickjs crate this VM runs on (pinned `=0.14.0` in the workspace).
pub const RQUICKJS_VERSION: &str = "0.14.0";

/// The VM's heap cap; a run may ask for less ([`VmStart::memory_limit_bytes`]), never more.
pub const CODEMODE_HEAP_BYTES: usize = 64 << 20;
/// QuickJS's stack guard.
pub const CODEMODE_STACK_BYTES: usize = 1 << 20;
/// The stack of the `pidroid-codemode` thread, well above the guard.
pub const CODEMODE_THREAD_STACK_BYTES: usize = 4 << 20;
/// Interrupt polls a script may use (upstream's `DEFAULT_INTERRUPT_BUDGET`, `inline.js` L3,
/// until plan 2c Task 11 measures the emulator).
pub const CODEMODE_INTERRUPT_BUDGET: u64 = 100_000;
/// VMs that may run at once.
pub const MAX_CODEMODE_VMS: usize = 2;
/// How long a run waits for a free VM before it fails.
pub const CODEMODE_ADMISSION_WAIT: Duration = Duration::from_secs(60);
/// Outputs buffered before they are flushed without waiting for a call (`remote.js` L5).
pub const CODEMODE_FLUSH_ITEMS: usize = 1_000;
/// Output characters buffered before they are flushed (`remote.js` L6).
pub const CODEMODE_FLUSH_CHARS: usize = 1 << 20;
/// Largest `codemode_reply` JSON; larger stops the run.
pub const MAX_CODEMODE_REPLY_BYTES: usize = 4 << 20;
/// Most UTF-8 bytes of one call's arguments, or of a script's return value or error, that the
/// VM hands the host. Upstream has no such cap (its output cap, prelude L295–309, covers only
/// `text()`/`image()`/`console`, which stay under it); on a phone the host is the app process.
pub const MAX_CODEMODE_MESSAGE_BYTES: usize = 1 << 20;
/// Most UTF-8 bytes of call arguments (tools and globals) one run hands the host in total.
pub const MAX_CODEMODE_CALL_BYTES_PER_RUN: usize = 16 << 20;
/// Most UTF-8 bytes of the store writes a finished run hands the host. Upstream bounds the live
/// store at 1,048,576 characters of keys and JSON (prelude L265–271). As writes JSON that is at
/// most 7.5 bytes per character, plus a few bytes for the brackets and the one empty key: the
/// worst entry is a one-character control-code key with JSON `0`, `["\u0001","0"],`, 15 bytes for
/// 2 characters. So 8 MiB holds every set of writes the prelude allows. Deletions are not
/// counted by upstream (prelude L245–248) and keys have no length limit (L237–239); this cap
/// bounds them.
pub const MAX_CODEMODE_WRITES_BYTES: usize = 8 << 20;
/// Promise jobs run between two interrupt polls while draining (`vm.js` L118).
pub const JOBS_PER_POLL: u64 = 50;

/// `VmStartData` (`protocol.d.ts` L12–36).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmStart {
    pub code: String,
    pub tools: Vec<VmTool>,
    pub globals: Vec<VmGlobal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_limit_bytes: Option<usize>,
    /// Snapshot for `load()`: key to JSON text.
    pub store: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deterministic: Option<Deterministic>,
}

/// A tool as the script sees it: `js_name` is its identifier, `description` is listed in
/// `ALL_TOOLS`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmTool {
    pub name: String,
    pub js_name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmGlobal {
    pub name: String,
    pub spread: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deterministic {
    /// The clock's start, in ms since the epoch.
    pub started_at: f64,
    pub seed: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VmCallTarget {
    Tool,
    Global,
}

/// `CodemodeOutputItem` as the VM posts it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum VmOutputItem {
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        console: Option<bool>,
    },
    #[serde(rename_all = "camelCase")]
    Image { data: String, mime_type: String },
}

/// `CodemodeDuring`: the result the VM was processing when the script finished (0: its first
/// run) and the calls issued by then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmDuring {
    pub seq: u32,
    pub issued: u32,
}

/// `WorkerToHostMessage` (`protocol.d.ts` L48–92).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum VmMessage {
    Call {
        id: u32,
        target: VmCallTarget,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        args: Option<String>,
    },
    Output {
        item: VmOutputItem,
    },
    /// `ok: true` carries `value` and `writes`; `ok: false` carries `error` (a JSON
    /// `{ name?, message, stack? }`).
    Done {
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        writes: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        during: Option<VmDuring>,
    },
    Crash {
        message: String,
    },
    Started {
        fingerprint: String,
    },
    Idle {
        seq: u32,
        issued: u32,
    },
}

/// `HostToWorkerMessage` (`protocol.d.ts` L93–107), `{"type": "result", ...}`: `payload` is the
/// JSON result when `ok`, otherwise the error message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "result", rename_all = "camelCase")]
pub struct VmReply {
    pub id: u32,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VmLimits {
    /// Interrupt polls before the VM is exhausted.
    pub interrupt_budget: u64,
    pub heap_bytes: usize,
    /// QuickJS's stack guard.
    pub stack_bytes: usize,
}

impl Default for VmLimits {
    fn default() -> Self {
        Self {
            interrupt_budget: CODEMODE_INTERRUPT_BUDGET,
            heap_bytes: CODEMODE_HEAP_BYTES,
            stack_bytes: CODEMODE_STACK_BYTES,
        }
    }
}

/// FNV-1a over UTF-16 code units, as 8 hex digits (`vm.js` L46–53).
fn fnv1a(text: &str) -> String {
    let mut hash: u32 = 0x811c_9dc5;
    for unit in text.encode_utf16() {
        hash ^= u32::from(unit);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    format!("{hash:08x}")
}

/// The prelude's hash, as upstream's fingerprint names it (`PRELUDE_HASH`, `vm.js` L54).
pub fn prelude_hash() -> String {
    fnv1a(PRELUDE_SOURCE)
}

/// The determinism layer's hash.
pub fn layer_hash() -> String {
    fnv1a(LAYER_SOURCE)
}

fn quickjs_version() -> String {
    // SAFETY: JS_GetVersion returns a pointer to a static NUL-terminated string.
    unsafe { CStr::from_ptr(qjs::JS_GetVersion()) }
        .to_string_lossy()
        .into_owned()
}

/// What a VM with these (effective) limits is, as its `started` message reports it: a replay
/// on a VM with another fingerprint is refused (`vm.js` L262–268).
pub fn fingerprint(limits: &VmLimits) -> String {
    format!(
        "pidroid-native rquickjs {RQUICKJS_VERSION}, quickjs-ng {}, prelude {}, layer {}, deterministic {PIDROID_DETERMINISTIC_VERSION}, stack {}, heap {}, budget {}",
        quickjs_version(),
        prelude_hash(),
        layer_hash(),
        limits.stack_bytes,
        limits.heap_bytes,
        limits.interrupt_budget,
    )
}

/// State shared by the VM thread and its [`VmSession`]: `inline.js` L15–31's flags.
struct Shared {
    stopped: AtomicBool,
    settled: AtomicBool,
    exhausted: AtomicBool,
    polls: AtomicU64,
    budget: u64,
}

impl Shared {
    /// `shouldInterrupt` (`inline.js` L24–31): polled by QuickJS while JS runs and by the drain.
    fn should_interrupt(&self) -> bool {
        if self.stopped.load(Ordering::Relaxed)
            || self.settled.load(Ordering::Relaxed)
            || self.exhausted.load(Ordering::Relaxed)
        {
            return true;
        }
        let polls = self.polls.fetch_add(1, Ordering::Relaxed) + 1;
        if polls <= self.budget {
            return false;
        }
        self.exhausted.store(true, Ordering::Relaxed);
        true
    }
}

/// Hands messages to the host (`inline.js` L32–52): nothing after a stop, and only the first
/// terminal message ("a crash caused by interrupting a settled VM is noise").
struct Poster {
    post: Box<dyn FnMut(VmMessage) + Send>,
    shared: Arc<Shared>,
}

impl Poster {
    fn post(&mut self, message: VmMessage) {
        if self.shared.stopped.load(Ordering::Relaxed) {
            return;
        }
        let terminal = matches!(message, VmMessage::Done { .. } | VmMessage::Crash { .. });
        if terminal && self.shared.settled.swap(true, Ordering::Relaxed) {
            return;
        }
        (self.post)(message);
    }
}

type SharedPoster = Arc<Mutex<Poster>>;

fn post(poster: &SharedPoster, message: VmMessage) {
    poster
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .post(message);
}

enum Command {
    Deliver(VmReply),
    Stop,
}

/// A running VM. Dropping it stops the VM.
pub struct VmSession {
    tx: Sender<Command>,
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl VmSession {
    /// Hands the VM a result (`session.deliver`, `vm.js` L159–186). Ignored once stopped.
    pub fn deliver(&self, reply: VmReply) {
        if !self.shared.stopped.load(Ordering::Relaxed) {
            let _ = self.tx.send(Command::Deliver(reply));
        }
    }

    /// Stops the VM: running JS is interrupted at its next poll, and nothing more is posted.
    /// Does not wait; [`VmSession::join`] does.
    pub fn stop(&self) {
        self.shared.stopped.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Command::Stop);
    }

    /// Whether the script used up its interrupt budget (`exhausted`, `inline.js` L18). Upstream's
    /// rule (`inline.js` L43–48): once this is set, the run's terminal message, whatever it is
    /// (a crash, or a done, `ok: true` included), is reported as the budget's `timeout` failure
    /// instead. Read it after receiving the terminal message: the flag is set on the VM's
    /// thread before that message is posted, and the channel that carried the message orders
    /// the two.
    ///
    /// The budget counts interrupt polls, not time: QuickJS polls about once per 10,000 jumps
    /// or calls of bytecode, and a built-in running in C (`JSON.stringify`, `indexOf`, `join`
    /// on a huge array) does not poll at all while it runs. A script whose loop body is native
    /// work can run for a long time on few polls, and a stop reaches it only at its next poll.
    pub fn exhausted(&self) -> bool {
        self.shared.exhausted.load(Ordering::Relaxed)
    }

    /// Interrupt polls counted so far, the one past the budget included.
    pub fn polls(&self) -> u64 {
        self.shared.polls.load(Ordering::Relaxed)
    }

    /// Waits until the VM's thread has ended (after a stop, or once the session is dropped).
    pub fn join(&self) {
        let handle = self
            .thread
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

impl Drop for VmSession {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Starts a VM for `start` on a `pidroid-codemode` thread and runs the script until it first
/// waits (`startVm`). Every message goes to `post`, on the VM's thread; `post` must not call
/// back into the session synchronously. Fails only when the VM cannot be created; any later
/// failure is a [`VmMessage::Crash`].
pub fn spawn_vm(
    start: VmStart,
    limits: VmLimits,
    post: Box<dyn FnMut(VmMessage) + Send>,
) -> Result<VmSession, String> {
    // A run may ask for a smaller heap, never a larger one.
    let limits = VmLimits {
        heap_bytes: start
            .memory_limit_bytes
            .map_or(limits.heap_bytes, |m| m.min(limits.heap_bytes)),
        ..limits
    };
    let shared = Arc::new(Shared {
        stopped: AtomicBool::new(false),
        settled: AtomicBool::new(false),
        exhausted: AtomicBool::new(false),
        polls: AtomicU64::new(0),
        budget: limits.interrupt_budget,
    });
    let poster = Arc::new(Mutex::new(Poster {
        post,
        shared: shared.clone(),
    }));
    let (tx, rx) = channel();
    let (ready_tx, ready_rx) = sync_channel(1);
    let thread_shared = shared.clone();
    let thread = std::thread::Builder::new()
        .name("pidroid-codemode".into())
        .stack_size(CODEMODE_THREAD_STACK_BYTES)
        .spawn(move || {
            let vm = match Vm::new(&start, &limits, thread_shared, poster) {
                Ok(vm) => {
                    let _ = ready_tx.send(Ok(()));
                    vm
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            vm.run(start, &limits, rx);
        })
        .map_err(|e| format!("cannot start the codemode thread: {e}"))?;
    match ready_rx.recv() {
        Ok(Ok(())) => Ok(VmSession {
            tx,
            shared,
            thread: Mutex::new(Some(thread)),
        }),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            let _ = thread.join();
            Err("the codemode thread ended before its VM was created".into())
        }
    }
}

/// The run's virtual clock (`clock.now`, `vm.js` L126–131), as f64 bits: the layer's `readNow`.
struct Clock(AtomicU64);

impl Clock {
    fn read(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::Relaxed))
    }

    fn advance(&self, now: f64) {
        // Never backwards: a resumed host's clock may be behind the one that started the run.
        if now.is_finite() && now > self.read() {
            self.0.store(now.to_bits(), Ordering::Relaxed);
        }
    }
}

/// The prelude's API (`settle`, `run`, `stalled`) kept across calls into the context.
struct Api {
    api: Persistent<Object<'static>>,
    settle: Persistent<Function<'static>>,
    stalled: Persistent<Function<'static>>,
}

/// One VM. Field order is drop order: the API's handles go before the context and runtime.
struct Vm {
    api: Option<Api>,
    ctx: Context,
    rt: Runtime,
    shared: Arc<Shared>,
    poster: SharedPoster,
    clock: Arc<Clock>,
    /// Calls the script has issued, tools and globals; reported with every `idle`.
    issued: Arc<AtomicU32>,
    /// The result being processed, 0 during the script's first run; reported with `done`.
    current: Arc<AtomicU32>,
}

impl Drop for Vm {
    fn drop(&mut self) {
        if let Some(api) = self.api.take() {
            self.ctx.with(|ctx| {
                let _ = api.api.restore(&ctx);
                let _ = api.settle.restore(&ctx);
                let _ = api.stalled.restore(&ctx);
            });
        }
    }
}

fn eval_options(filename: &str) -> EvalOptions {
    // `vm.evalCode(code, filename)`: global code, not forced strict.
    let mut options = EvalOptions::default();
    options.global = true;
    options.strict = false;
    options.filename = Some(filename.to_string());
    options
}

/// What quickjs-wasi's `JSException` reads off a thrown value (`name`, defaulting to "Error";
/// `message`, defaulting to the value as a string; `stack`).
fn exception_parts<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> (String, String, Option<String>) {
    let text = |v: Value<'js>| {
        Coerced::<String>::from_js(ctx, v)
            .map(|c| c.0)
            .unwrap_or_default()
    };
    let Some(object) = value.as_object() else {
        return ("Error".into(), text(value.clone()), None);
    };
    let prop = |key: &str| object.get::<_, Value>(key).ok().filter(|v| !v.is_undefined());
    let name = prop("name").map_or_else(|| "Error".into(), text);
    let message = prop("message").map_or_else(|| text(value.clone()), text);
    let stack = prop("stack").map(text);
    (name, message, stack)
}

/// `crashMessage` (`vm.js` L119–121) of a failed call into the context.
fn crash_text(ctx: &Ctx<'_>, error: rquickjs::Error) -> String {
    if error.is_exception() {
        let (name, message, _) = exception_parts(ctx, ctx.catch());
        format!("{name}: {message}")
    } else {
        format!("Error: {error}")
    }
}

/// `describeException` (`vm.js` L112–116): the JSON a failed `done` carries for a script that
/// does not compile.
fn describe_exception<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> String {
    let (name, message, stack) = exception_parts(ctx, value);
    let head = if message.is_empty() {
        name.clone()
    } else {
        format!("{name}: {message}")
    };
    let stack = stack
        .map(|s| s.trim_end().to_string())
        .filter(|s| !s.is_empty());
    let stack = match stack {
        Some(s) => format!("{head}\n{s}"),
        None => head,
    };
    serde_json::json!({ "name": name, "message": message, "stack": stack }).to_string()
}

fn text_of<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> rquickjs::Result<String> {
    Ok(Coerced::<String>::from_js(ctx, value.clone())?.0)
}

/// The UTF-8 text of `value` if it has at most `cap` bytes, else `Err(bytes)`. A JS string is
/// measured before anything is copied out of the VM: `JS_ToCStringLen` points into an ASCII
/// string, and builds any other in the VM's own capped heap. So the count is the same on
/// every run of the same script.
///
/// The measured `CString` is used for its length only, never `CString::as_str`: that is
/// `from_utf8_unchecked` (rquickjs-core 0.14.0 `value/string.rs` L90–95), and quickjs-ng keeps a
/// lone surrogate as a 3-byte sequence that is not UTF-8. The copy is made by
/// `String::to_string`, which checks the bytes with `str::from_utf8` and fails on such a
/// string. The prelude passes only `JSON.stringify` output, which escapes lone surrogates.
fn bounded_text<'js>(
    ctx: &Ctx<'js>,
    value: &Value<'js>,
    cap: usize,
) -> rquickjs::Result<Result<String, usize>> {
    let Some(string) = value.as_string() else {
        // The prelude passes strings only; anything else is coerced, then measured.
        let text = text_of(ctx, value)?;
        return Ok(if text.len() > cap {
            Err(text.len())
        } else {
            Ok(text)
        });
    };
    let bytes = string.clone().to_cstring()?.len();
    if bytes > cap {
        return Ok(Err(bytes));
    }
    let text = string.to_string()?;
    debug_assert_eq!(text.len(), bytes);
    Ok(Ok(text))
}

/// The crash that ends a run whose messages to the host went past a cap.
fn over_cap(what: String) -> VmMessage {
    VmMessage::Crash {
        message: format!("RangeError: the script sent the host too much: {what}"),
    }
}

/// The prelude's `bridge(kind, a, b, c)` (`vm.js` L214–256), called with primitives only.
///
/// Call arguments, return values and errors are measured before they leave the VM
/// ([`MAX_CODEMODE_MESSAGE_BYTES`], [`MAX_CODEMODE_CALL_BYTES_PER_RUN`]); past a cap the run
/// ends with a crash. Once the run has its terminal message or is stopped, the bridge copies
/// nothing more out.
fn bridge<'js>(
    ctx: &Ctx<'js>,
    poster: SharedPoster,
    shared: Arc<Shared>,
    issued: Arc<AtomicU32>,
    current: Arc<AtomicU32>,
    deterministic: bool,
) -> rquickjs::Result<Function<'js>> {
    // Call-argument bytes sent so far in this run.
    let sent = AtomicUsize::new(0);
    Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, args: Rest<Value<'js>>| -> rquickjs::Result<()> {
            if shared.settled.load(Ordering::Relaxed) || shared.stopped.load(Ordering::Relaxed) {
                return Ok(());
            }
            let arg = |i: usize| {
                args.0
                    .get(i)
                    .cloned()
                    .unwrap_or_else(|| Value::new_undefined(ctx.clone()))
            };
            let (a, b, c) = (arg(1), arg(2), arg(3));
            let message = match text_of(&ctx, &arg(0))?.as_str() {
                kind @ ("call" | "global") => {
                    let name = text_of(&ctx, &b)?;
                    let args = if c.is_undefined() {
                        None
                    } else {
                        match bounded_text(&ctx, &c, MAX_CODEMODE_MESSAGE_BYTES)? {
                            Ok(args) => Some(args),
                            Err(bytes) => {
                                post(&poster, over_cap(format!(
                                    "the arguments of a call to {name} are {bytes} bytes, more than the limit of {MAX_CODEMODE_MESSAGE_BYTES}"
                                )));
                                return Ok(());
                            }
                        }
                    };
                    let bytes = args.as_ref().map_or(0, String::len);
                    let total = sent.fetch_add(bytes, Ordering::Relaxed) + bytes;
                    if total > MAX_CODEMODE_CALL_BYTES_PER_RUN {
                        post(&poster, over_cap(format!(
                            "the arguments of its calls total more than {MAX_CODEMODE_CALL_BYTES_PER_RUN} bytes"
                        )));
                        return Ok(());
                    }
                    issued.fetch_add(1, Ordering::Relaxed);
                    VmMessage::Call {
                        id: Coerced::<f64>::from_js(&ctx, a)?.0 as u32,
                        target: if kind == "call" {
                            VmCallTarget::Tool
                        } else {
                            VmCallTarget::Global
                        },
                        name,
                        args,
                    }
                }
                "output" => VmMessage::Output {
                    item: match text_of(&ctx, &a)?.as_str() {
                        "image" => VmOutputItem::Image {
                            data: text_of(&ctx, &b)?,
                            mime_type: text_of(&ctx, &c)?,
                        },
                        "console" => VmOutputItem::Text {
                            text: text_of(&ctx, &b)?,
                            console: Some(true),
                        },
                        _ => VmOutputItem::Text {
                            text: text_of(&ctx, &b)?,
                            console: None,
                        },
                    },
                },
                "done" => {
                    // The host stops the VM on `done`, so the `idle` of this drain never
                    // arrives: report its numbers here.
                    let during = deterministic.then(|| VmDuring {
                        seq: current.load(Ordering::Relaxed),
                        issued: issued.load(Ordering::Relaxed),
                    });
                    let ok = Coerced::<bool>::from_js(&ctx, a)?.0;
                    let text = if b.is_undefined() {
                        None
                    } else {
                        match bounded_text(&ctx, &b, MAX_CODEMODE_MESSAGE_BYTES)? {
                            Ok(text) => Some(text),
                            Err(bytes) => {
                                let what = if ok { "return value" } else { "error" };
                                post(&poster, over_cap(format!(
                                    "its {what} is {bytes} bytes, more than the limit of {MAX_CODEMODE_MESSAGE_BYTES}"
                                )));
                                return Ok(());
                            }
                        }
                    };
                    if ok {
                        // The store's writes (`serializeWrites`, prelude L283–287), measured
                        // like the value before they are copied out.
                        let writes = if c.is_undefined() {
                            text_of(&ctx, &c)?
                        } else {
                            match bounded_text(&ctx, &c, MAX_CODEMODE_WRITES_BYTES)? {
                                Ok(writes) => writes,
                                Err(bytes) => {
                                    post(&poster, over_cap(format!(
                                        "its store writes are {bytes} bytes, more than the limit of {MAX_CODEMODE_WRITES_BYTES}"
                                    )));
                                    return Ok(());
                                }
                            }
                        };
                        VmMessage::Done {
                            ok: true,
                            value: text,
                            writes: Some(writes),
                            error: None,
                            during,
                        }
                    } else {
                        VmMessage::Done {
                            ok: false,
                            value: None,
                            writes: None,
                            error: Some(text.unwrap_or_default()),
                            during,
                        }
                    }
                }
                _ => return Ok(()),
            };
            post(&poster, message);
            Ok(())
        },
    )?
    .with_name("bridge")
}

impl Vm {
    /// The runtime and context (`QuickJS.create`, `vm.js` L132–141). Deterministic mode leaves
    /// out `WeakRef`/`FinalizationRegistry` (upstream: `Intrinsics.ALL & ~WEAK_REF`) and the
    /// real `performance`, which the layer defines on the virtual clock.
    fn new(
        start: &VmStart,
        limits: &VmLimits,
        shared: Arc<Shared>,
        poster: SharedPoster,
    ) -> Result<Vm, String> {
        let rt = Runtime::new_with_alloc(CappedAllocator::new(
            limits.heap_bytes,
            Arc::new(Tripwire::default()),
        ))
        .map_err(|e| format!("cannot create the codemode VM: {e}"))?;
        rt.set_max_stack_size(limits.stack_bytes);
        let polled = shared.clone();
        rt.set_interrupt_handler(Some(Box::new(move || polled.should_interrupt())));
        let ctx = if start.deterministic.is_some() {
            Context::custom::<(
                intrinsic::Date,
                intrinsic::Eval,
                intrinsic::RegExpCompiler,
                intrinsic::RegExp,
                intrinsic::Json,
                intrinsic::Proxy,
                intrinsic::MapSet,
                intrinsic::TypedArrays,
                intrinsic::Promise,
                intrinsic::DOMException,
            )>(&rt)
        } else {
            Context::custom::<(
                intrinsic::Date,
                intrinsic::Eval,
                intrinsic::RegExpCompiler,
                intrinsic::RegExp,
                intrinsic::Json,
                intrinsic::Proxy,
                intrinsic::MapSet,
                intrinsic::TypedArrays,
                intrinsic::Promise,
                intrinsic::Performance,
                intrinsic::WeakRef,
                intrinsic::DOMException,
            )>(&rt)
        }
        .map_err(|e| format!("cannot create the codemode VM: {e}"))?;
        // `atob`/`btoa`, which upstream's `Intrinsics.ALL` includes and rquickjs has no marker for.
        let atob = ctx.with(|ctx| {
            // SAFETY: the context is live and locked for the duration of `with`.
            unsafe { qjs::JS_AddIntrinsicAToB(ctx.as_raw().as_ptr()) }
        });
        if atob != 0 {
            return Err("cannot create the codemode VM: atob/btoa".into());
        }
        // quickjs-wasi is built without atomics, so upstream's VM has no `Atomics`; quickjs-ng's
        // base objects add it here. `SharedArrayBuffer` exists in both.
        ctx.with(|ctx| ctx.globals().remove("Atomics"))
            .map_err(|e| format!("cannot create the codemode VM: {e}"))?;
        let started_at = start.deterministic.map_or(0.0, |d| d.started_at);
        Ok(Vm {
            api: None,
            ctx,
            rt,
            shared,
            poster,
            clock: Arc::new(Clock(AtomicU64::new(started_at.to_bits()))),
            issued: Arc::new(AtomicU32::new(0)),
            current: Arc::new(AtomicU32::new(0)),
        })
    }

    fn post(&self, message: VmMessage) {
        post(&self.poster, message);
    }

    /// The rest of `startVm` (`vm.js` L212–291), then the session until it is stopped.
    fn run(mut self, start: VmStart, limits: &VmLimits, rx: Receiver<Command>) {
        if let Err(message) = self.begin(&start, limits) {
            self.post(VmMessage::Crash { message });
        }
        let deterministic = start.deterministic.is_some();
        let mut next_seq: u32 = 1;
        let mut early: BTreeMap<u32, VmReply> = BTreeMap::new();
        while let Ok(Command::Deliver(reply)) = rx.recv() {
            if self.shared.stopped.load(Ordering::Relaxed) {
                break;
            }
            if let Err(message) = self.deliver(reply, deterministic, &mut next_seq, &mut early) {
                self.post(VmMessage::Crash { message });
            }
        }
    }

    /// Layer, prelude, `started`, the script's first run and its drain.
    fn begin(&mut self, start: &VmStart, limits: &VmLimits) -> Result<(), String> {
        let deterministic = start.deterministic;
        let tools = serde_json::to_string(&start.tools).map_err(|e| e.to_string())?;
        let globals = serde_json::to_string(&start.globals).map_err(|e| e.to_string())?;
        let store = serde_json::to_string(&start.store).map_err(|e| e.to_string())?;
        let clock = self.clock.clone();
        let shared = self.shared.clone();
        let poster = self.poster.clone();
        let (issued, current) = (self.issued.clone(), self.current.clone());
        let api = self.ctx.with(|ctx| -> Result<Api, String> {
            let fail = |e: rquickjs::Error| crash_text(&ctx, e);
            if let Some(d) = deterministic {
                let layer: Function = ctx
                    .eval_with_options(LAYER_SOURCE, eval_options("codemode-layer.js"))
                    .map_err(fail)?;
                let read_now = Function::new(ctx.clone(), move || clock.read())
                    .and_then(|f| f.with_name("readNow"))
                    .map_err(fail)?;
                layer
                    .call::<_, ()>((d.started_at, d.seed, read_now))
                    .map_err(fail)?;
            }
            let bridge = bridge(&ctx, poster, shared, issued, current, deterministic.is_some())
                .map_err(fail)?;
            let prelude: Function = ctx
                .eval_with_options(PRELUDE_SOURCE, eval_options("codemode-prelude.js"))
                .map_err(fail)?;
            let api: Object = prelude
                .call((bridge, tools, globals, store))
                .map_err(fail)?;
            let settle: Function = api.get("settle").map_err(fail)?;
            let stalled: Function = api.get("stalled").map_err(fail)?;
            Ok(Api {
                api: Persistent::save(&ctx, api),
                settle: Persistent::save(&ctx, settle),
                stalled: Persistent::save(&ctx, stalled),
            })
        })?;
        self.api = Some(api);
        if deterministic.is_some() {
            self.post(VmMessage::Started {
                fingerprint: fingerprint(limits),
            });
        }
        // The prefix shares the first line with the script so reported line numbers match the
        // script as written (`vm.js` L270–274).
        let source = format!("(async (tools, console) => {{{}\n}})", start.code);
        let api = self.api.as_ref().map(|a| a.api.clone());
        let compiled = self.ctx.with(|ctx| -> Result<Option<String>, String> {
            let api = api.expect("api").restore(&ctx).map_err(|e| crash_text(&ctx, e))?;
            let script: Function = match ctx.eval_with_options(source, eval_options("codemode.js")) {
                Ok(f) => f,
                Err(e) if e.is_exception() => {
                    return Ok(Some(describe_exception(&ctx, ctx.catch())));
                }
                Err(e) => return Err(crash_text(&ctx, e)),
            };
            let run: Function = api.get("run").map_err(|e| crash_text(&ctx, e))?;
            run.call::<_, ()>((This(api), script))
                .map_err(|e| crash_text(&ctx, e))?;
            Ok(None)
        })?;
        if let Some(error) = compiled {
            self.post(VmMessage::Done {
                ok: false,
                value: None,
                writes: None,
                error: Some(error),
                during: None,
            });
            return Ok(());
        }
        self.drain()?;
        if deterministic.is_some() {
            self.post(VmMessage::Idle {
                seq: 0,
                issued: self.issued.load(Ordering::Relaxed),
            });
        }
        Ok(())
    }

    /// Runs queued jobs one at a time with an interrupt poll every [`JOBS_PER_POLL`], then
    /// fails a script that waits on nothing that can ever resume it (`drain`, `vm.js` L201–211).
    fn drain(&self) -> Result<(), String> {
        let mut jobs: u64 = 0;
        while self.rt.is_job_pending() {
            // A job only fails for uncatchable errors, such as an interrupt.
            if let Err(failed) = self.rt.execute_pending_job() {
                failed.0.with(|ctx| drop(ctx.catch()));
                return Err("Error: Promise job failed".into());
            }
            jobs += 1;
            if jobs.is_multiple_of(JOBS_PER_POLL) && self.shared.should_interrupt() {
                return Err("Error: Execution interrupted".into());
            }
        }
        let (api, stalled) = match &self.api {
            Some(a) => (a.api.clone(), a.stalled.clone()),
            None => return Ok(()),
        };
        self.ctx.with(|ctx| -> Result<(), String> {
            let api = api.restore(&ctx).map_err(|e| crash_text(&ctx, e))?;
            let stalled = stalled.restore(&ctx).map_err(|e| crash_text(&ctx, e))?;
            stalled
                .call::<_, Value>((This(api),))
                .map(drop)
                .map_err(|e| crash_text(&ctx, e))
        })
    }

    /// `apply` (`vm.js` L152–157): settles the call and runs the script until it waits again.
    fn apply(&self, reply: &VmReply) -> Result<(), String> {
        let (api, settle) = match &self.api {
            Some(a) => (a.api.clone(), a.settle.clone()),
            None => return Err("Error: the VM has no prelude".into()),
        };
        self.ctx.with(|ctx| -> Result<(), String> {
            let fail = |e| crash_text(&ctx, e);
            let api = api.restore(&ctx).map_err(fail)?;
            let settle = settle.restore(&ctx).map_err(fail)?;
            let undefined = || Value::new_undefined(ctx.clone());
            let text = |s: &Option<String>| -> rquickjs::Result<Value> {
                match s {
                    Some(s) => Ok(rquickjs::String::from_str(ctx.clone(), s)?.into_value()),
                    None => Ok(undefined()),
                }
            };
            let payload = text(&reply.payload).map_err(fail)?;
            let properties = text(&reply.properties).map_err(fail)?;
            settle
                .call::<_, Value>((This(api), reply.id, reply.ok, payload, properties))
                .map(drop)
                .map_err(fail)
        })?;
        self.drain()
    }

    /// `session.deliver` (`vm.js` L159–186).
    fn deliver(
        &self,
        reply: VmReply,
        deterministic: bool,
        next_seq: &mut u32,
        early: &mut BTreeMap<u32, VmReply>,
    ) -> Result<(), String> {
        if !deterministic {
            return self.apply(&reply);
        }
        let valid = reply
            .seq
            .is_some_and(|seq| seq >= *next_seq && !early.contains_key(&seq));
        let Some(seq) = reply.seq.filter(|_| valid) else {
            let seq = reply
                .seq
                .map_or_else(|| "undefined".to_string(), |s| s.to_string());
            return Err(format!(
                "Error: Result {} has sequence number {seq}, expected {next_seq} or later, once",
                reply.id
            ));
        };
        early.insert(seq, reply);
        while let Some(next) = early.remove(next_seq) {
            if let Some(now) = next.now {
                self.clock.advance(now);
            }
            self.current.store(*next_seq, Ordering::Relaxed);
            self.apply(&next)?;
            self.post(VmMessage::Idle {
                seq: *next_seq,
                issued: self.issued.load(Ordering::Relaxed),
            });
            *next_seq += 1;
        }
        Ok(())
    }
}
