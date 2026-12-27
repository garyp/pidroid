//! Part B: the agent's runtime in a child process. [`RemoteFactory`] starts a `pidroid-runtime`
//! child per runtime ([`ChildKind::Runtime`]) and hands the agent a [`RemoteRuntime`], which
//! speaks the runtime protocol ([`pidroid_runtime::wire::RuntimeCore`] and
//! [`pidroid_runtime::wire::RuntimeChild`]) over the child's pipes. The child holds QuickJS, the
//! shims and the bundle; the core keeps the host functions (and every secret behind them) and
//! the module source, and answers the child's host calls and imports.
//!
//! Every frame from the child is hostile input. A frame over a cap (`wire`'s frame caps,
//! `boundary.rs`'s message caps), one that does not parse, a reply to a request the core did not
//! make, a host call to a name the core did not list, a reused request id, and silence past the
//! core's own wall while a request is in flight each kill the child. The child's death (or the
//! kill) makes every request in flight, and every later one, fail [`RuntimeError::Poisoned`],
//! so the agent discards the runtime and reopens the Harness in a fresh one. There is no
//! fallback to an in-process runtime.
//!
//! The core's memory stays bounded whatever the child sends. Host calls in flight are capped
//! ([`MAX_HOST_CALLS`], [`MAX_HOST_BYTES`]) by backpressure: at a cap the core stops reading the
//! child's pipe until earlier host calls finish (one call always fits, so honest JS that sends
//! many large calls at once waits instead of failing). That stall is the core's own, so it does
//! not count as the child's silence. What waits to be written to the child is capped too
//! ([`MAX_QUEUED_FRAMES`], [`MAX_QUEUED_BYTES`]); over that cap the child, which is not reading,
//! is killed. Host calls start in the order the child sent them and run together on one task, as
//! they run on the engine thread in process.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use futures::stream::FuturesUnordered;
use futures::{FutureExt, StreamExt};
use pidroid_runtime::bundle::{DURABLE_VERSION, INTERFACE_VERSION, MAX_DURABLE_VERSION_BYTES};
use pidroid_runtime::runtime::{
    AgentRuntime, HostFn, HostTable, LimitStats, Message, ModuleSource, RuntimeError,
    RuntimeFactory, RuntimeLimits, Trust, AGENT_MODULE, MIN_BYTECODE_BYTES,
};
use pidroid_runtime::wire::{
    check_message, read_runtime, write_runtime, RuntimeChild, RuntimeCore, WireModule,
    WireRuntimeError, MAX_COMPILE_FRAME_BYTES, MAX_COMPILE_MODULES, MAX_COMPILE_NAME_BYTES,
};
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::{wire_module, ChildKind, ChildProcess, Killer, RuntimeSpawner};

/// The least wall the core allows a silent child while a request is in flight.
pub const MIN_REMOTE_WALL: Duration = Duration::from_secs(10);

/// The core's wall for a request whose JS runs in slices of `slice`: four slices, at least
/// [`MIN_REMOTE_WALL`]. A load of bundled code runs in [`RuntimeLimits::trusted_load_slice`]s,
/// everything else in [`RuntimeLimits::cpu_slice`]s.
pub fn remote_wall(slice: Duration) -> Duration {
    slice.saturating_mul(4).max(MIN_REMOTE_WALL)
}

/// Why a runtime could not start in a child.
pub(crate) const NO_CHILD: &str = "the runtime child could not start";
/// Most bytes of an error text the core sends the child.
const MAX_ERROR_BYTES: usize = 32 << 10;
/// Most bytes of a module or export name the core sends the child (it must fit a header).
const MAX_NAME_BYTES: usize = 4 << 10;
/// Most host calls of one child in flight at once; the core reads no more of the child's frames
/// until one finishes (backpressure).
pub const MAX_HOST_CALLS: usize = 256;
/// Most bytes of host-call arguments one child may have in flight (four messages at
/// `boundary.rs`'s caps); the core reads no more of the child's frames until enough finish
/// (backpressure). A call alone is always taken.
pub const MAX_HOST_BYTES: usize = 128 << 20;
/// How often the reader, held back by [`MAX_HOST_CALLS`] or [`MAX_HOST_BYTES`], checks that
/// the child is still wanted and notes the stall as its own (not the child's silence).
const HELD_BACK_TICK: Duration = Duration::from_millis(500);
/// Most cancelled requests whose reply is still awaited; one more kills the child.
pub const MAX_CANCELLED: usize = 4096;
/// Most frames waiting to be written to one child; one more kills the child.
pub const MAX_QUEUED_FRAMES: usize = 1024;
/// Most bytes waiting to be written to one child; more kills the child (it is not reading).
pub const MAX_QUEUED_BYTES: usize = 128 << 20;

/// A frame for the writer thread, with the bytes it counts against [`MAX_QUEUED_BYTES`].
type Frame = (RuntimeCore, Message, usize);

/// A host call for the dispatcher: its id, the function, the arguments and their size.
struct HostJob {
    id: u64,
    f: HostFn,
    body: Message,
    bytes: usize,
}

/// Makes runtimes that run in a child process each ([`RemoteRuntime`]). Set it on
/// `AgentConfig::runtime_factory`; a spawn that fails fails the agent's start (or restart):
/// there is no fallback to an in-process runtime.
pub struct RemoteFactory {
    spawner: Arc<dyn RuntimeSpawner>,
    /// Test-only: the last runtime this started.
    #[cfg(feature = "test-hooks")]
    last: Mutex<std::sync::Weak<Inner>>,
    /// Test-only: the pid of the last runtime's child, kept after that runtime is released (a
    /// failed start can release it before the caller asks).
    #[cfg(feature = "test-hooks")]
    last_pid: Mutex<Option<u32>>,
    /// Test-only: a pause inside a cancellation, given to the runtimes this starts.
    #[cfg(feature = "test-hooks")]
    cancel_delay: Mutex<Duration>,
}

impl RemoteFactory {
    pub fn new(spawner: Arc<dyn RuntimeSpawner>) -> Self {
        Self {
            spawner,
            #[cfg(feature = "test-hooks")]
            last: Mutex::default(),
            #[cfg(feature = "test-hooks")]
            last_pid: Mutex::default(),
            #[cfg(feature = "test-hooks")]
            cancel_delay: Mutex::default(),
        }
    }

    /// Test-only: kills the child of the last runtime this started, as a crash would end it;
    /// `false` if that runtime is gone.
    #[cfg(feature = "test-hooks")]
    pub fn kill_runtime_child(&self) -> bool {
        let last = self
            .last
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .upgrade();
        match last {
            Some(inner) => {
                let killer = inner
                    .killer
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();
                match killer {
                    Some(mut k) => {
                        k.kill();
                        true
                    }
                    None => false,
                }
            }
            None => false,
        }
    }

    /// Test-only: runtimes started from now on pause `delay` inside each cancellation, between
    /// taking the request out of those in flight and recording it as cancelled (a reply that
    /// comes in that pause must still find it).
    #[cfg(feature = "test-hooks")]
    pub fn debug_cancel_delay(&self, delay: Duration) {
        *self.cancel_delay.lock().unwrap_or_else(|e| e.into_inner()) = delay;
    }

    /// Test-only: whether everything of the last runtime this started (or failed to start) is
    /// gone.
    #[cfg(feature = "test-hooks")]
    pub fn last_released(&self) -> bool {
        self.last
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .strong_count()
            == 0
    }

    /// Test-only: the pid of the last runtime's child, when the spawner knows it, even after
    /// that runtime is released.
    #[cfg(feature = "test-hooks")]
    pub fn last_pid(&self) -> Option<u32> {
        *self.last_pid.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl RuntimeFactory for RemoteFactory {
    /// The child imports a chunk by name from the bytes the core sent it ([`AgentRuntime::load_bytecode`]).
    fn chunks_in_core(&self) -> bool {
        false
    }

    fn spawn(
        &self,
        limits: RuntimeLimits,
        host: HostTable,
        modules: Arc<dyn ModuleSource>,
    ) -> Result<Arc<dyn AgentRuntime>, RuntimeError> {
        let tasks = tokio::runtime::Handle::try_current()
            .map_err(|_| RuntimeError::Js(format!("{NO_CHILD}: no async runtime")))?;
        let wall = remote_wall(limits.cpu_slice);
        // The spawn and the child's answer to `Start` share one wall (Android binds a service,
        // which may never connect). A child its spawner hands back late is dropped, which kills
        // it ([`Killer`]'s drop).
        let deadline = std::time::Instant::now() + wall;
        let (tx, rx) = std::sync::mpsc::channel();
        let spawner = self.spawner.clone();
        std::thread::Builder::new()
            .name("pidroid-rt-spawn".into())
            .spawn(move || {
                let _ = tx.send(spawner.spawn(ChildKind::Runtime));
            })
            .map_err(|e| RuntimeError::Js(format!("{NO_CHILD}: {e}")))?;
        let child = rx
            .recv_timeout(wall)
            .map_err(|_| RuntimeError::Js(format!("{NO_CHILD}: it did not start within {wall:?}")))?
            .map_err(|e| RuntimeError::Js(format!("{NO_CHILD}: {e}")))?;
        let ChildProcess {
            to_child,
            from_child,
            killer,
        } = child;
        let mut names: Vec<String> = host.keys().cloned().collect();
        names.sort();
        let ms = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
        let start = RuntimeCore::Start {
            heap_bytes: limits.heap_bytes as u64,
            cpu_slice_ms: ms(limits.cpu_slice),
            trusted_load_ms: ms(limits.trusted_load_slice),
            host: names,
        };
        let (out_tx, out_rx) = std::sync::mpsc::channel::<Frame>();
        let (jobs_tx, jobs_rx) = tokio::sync::mpsc::unbounded_channel();
        let inner = Arc::new(Inner {
            out: Mutex::new(Some(out_tx)),
            queued_frames: AtomicUsize::new(0),
            queued_bytes: AtomicUsize::new(0),
            pending: Mutex::default(),
            cancelled: Mutex::default(),
            next_id: AtomicU64::new(1),
            dead: AtomicBool::new(false),
            died: tokio::sync::watch::Sender::new(false),
            culprit: Mutex::new(None),
            pid: killer.pid,
            killer: Mutex::new(Some(killer)),
            last_seen: Mutex::new(Instant::now()),
            host: Mutex::new(Some(host)),
            jobs: Mutex::new(Some(jobs_tx)),
            host_held: Mutex::new((0, 0)),
            host_room: Condvar::new(),
            host_tasks: Mutex::new(tokio::task::JoinSet::new()),
            extensions: Mutex::default(),
            modules,
            tasks,
            limits,
            threads: Mutex::default(),
            #[cfg(feature = "test-hooks")]
            cancel_delay: *self.cancel_delay.lock().unwrap_or_else(|e| e.into_inner()),
        });
        // Until the runtime is handed out, a failed start releases everything: the threads and
        // the dispatcher hold `inner` and wait on senders it holds.
        let mut guard = StartGuard(Some(inner.clone()));
        #[cfg(feature = "test-hooks")]
        {
            *self.last.lock().unwrap_or_else(|e| e.into_inner()) = Arc::downgrade(&inner);
            *self.last_pid.lock().unwrap_or_else(|e| e.into_inner()) = inner.pid;
        }
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let writer = {
            let inner = inner.clone();
            std::thread::Builder::new()
                .name("pidroid-rt-out".into())
                .spawn(move || write_loop(&inner, to_child, out_rx))
        };
        let reader = {
            let inner = inner.clone();
            std::thread::Builder::new()
                .name("pidroid-rt-in".into())
                .spawn(move || read_loop(&inner, from_child, started_tx))
        };
        let (writer, reader) = match (writer, reader) {
            (Ok(w), Ok(r)) => (w, r),
            (writer, reader) => {
                // The guard releases `inner`; a thread that did start ends with it.
                drop((writer, reader));
                return Err(RuntimeError::Js(format!("{NO_CHILD}: no thread")));
            }
        };
        *inner.threads.lock().unwrap_or_else(|e| e.into_inner()) = vec![writer, reader];
        inner
            .host_tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .spawn_on(dispatch(inner.clone(), jobs_rx), &inner.tasks);
        let _ = inner.send(start, Message::default());
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let started = match started_rx.recv_timeout(left) {
            Ok(res) => res,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(RuntimeError::Js(format!(
                "{NO_CHILD}: it stopped or sent an unreadable answer"
            ))),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(RuntimeError::Js(format!(
                "{NO_CHILD}: it did not answer within {wall:?}"
            ))),
        };
        if let Err(e) = started {
            return Err(match e {
                RuntimeError::Js(e) if e.starts_with(NO_CHILD) => RuntimeError::Js(e),
                e => RuntimeError::Js(format!("{NO_CHILD}: {e}")),
            });
        }
        guard.0 = None;
        Ok(Arc::new(RemoteRuntime { inner }))
    }
}

/// Releases a runtime whose start failed ([`Inner::release`]).
struct StartGuard(Option<Arc<Inner>>);

impl Drop for StartGuard {
    fn drop(&mut self) {
        if let Some(inner) = self.0.take() {
            inner.release();
        }
    }
}

/// A request in flight: where its reply goes, and the wall it allows the child.
struct Pending {
    reply: oneshot::Sender<Result<Message, RuntimeError>>,
    wall: Duration,
}

/// What a [`RemoteRuntime`] shares with its reader thread.
struct Inner {
    /// Frames for the writer thread; `None` once shut down. Held while a request takes its id
    /// and is queued, so requests reach the child in id order.
    out: Mutex<Option<std::sync::mpsc::Sender<Frame>>>,
    /// Frames and bytes queued for the writer and not yet written.
    queued_frames: AtomicUsize,
    queued_bytes: AtomicUsize,
    pending: Mutex<HashMap<u64, Pending>>,
    /// Requests dropped before their reply: a later reply to one is dropped, not a breach.
    cancelled: Mutex<HashSet<u64>>,
    /// The core's request ids; `Start` is 0.
    next_id: AtomicU64,
    /// Set once the child is dead or killed: every request fails `Poisoned`.
    dead: AtomicBool,
    /// Turns `true` with `dead` ([`AgentRuntime::death`]): the agent restarts a runtime that
    /// died while nothing called it.
    died: tokio::sync::watch::Sender<bool>,
    /// What [`RuntimeChild::Limit`] held, once the child sent one.
    culprit: Mutex<Option<(Option<String>, LimitStats)>>,
    /// The child's pid, when the spawner knows it (test evidence only).
    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    pid: Option<u32>,
    killer: Mutex<Option<Killer>>,
    /// When the last frame came from the child.
    last_seen: Mutex<Instant>,
    /// The host functions; taken at shutdown, so they go with the runtime.
    host: Mutex<Option<HostTable>>,
    /// Host calls for the dispatcher; `None` once shut down.
    jobs: Mutex<Option<tokio::sync::mpsc::UnboundedSender<HostJob>>>,
    /// Host calls in flight (queued or running) and the bytes of their arguments.
    host_held: Mutex<(usize, usize)>,
    /// Notified when a host call finishes or the child dies: wakes a reader held back at the
    /// caps.
    host_room: Condvar,
    /// The dispatcher, which runs the child's host calls.
    host_tasks: Mutex<tokio::task::JoinSet<()>>,
    /// The installed extensions (`name@version`) whose modules this runtime loaded: the only
    /// culprits the child may name.
    extensions: Mutex<HashSet<String>>,
    modules: Arc<dyn ModuleSource>,
    /// Where host calls run.
    tasks: tokio::runtime::Handle,
    limits: RuntimeLimits,
    /// The writer and reader threads, joined at shutdown.
    threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
    /// Test-only: [`RemoteFactory::debug_cancel_delay`].
    #[cfg(feature = "test-hooks")]
    cancel_delay: Duration,
}

impl Inner {
    /// Queues a frame for the child (dropped once shut down); `false` when the queue is over
    /// its caps, and the caller kills the child.
    #[must_use]
    fn send(&self, msg: RuntimeCore, body: Message) -> bool {
        match self.out.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            Some(out) => self.enqueue(out, msg, body),
            None => true,
        }
    }

    fn enqueue(
        &self,
        out: &std::sync::mpsc::Sender<Frame>,
        msg: RuntimeCore,
        body: Message,
    ) -> bool {
        let bytes = frame_bytes(&msg, &body);
        let frames = self.queued_frames.fetch_add(1, Ordering::SeqCst) + 1;
        let queued = self.queued_bytes.fetch_add(bytes, Ordering::SeqCst) + bytes;
        if frames > MAX_QUEUED_FRAMES || queued > MAX_QUEUED_BYTES {
            self.queued_frames.fetch_sub(1, Ordering::SeqCst);
            self.queued_bytes.fetch_sub(bytes, Ordering::SeqCst);
            log::warn!(target: "pidroid::runtime", "the runtime child is not reading ({frames} frames, {queued} bytes queued); killing it");
            return false;
        }
        let _ = out.send((msg, body, bytes));
        true
    }

    /// Kills the child (once) and fails every request in flight with `Poisoned`. Blocking:
    /// desktop reaps the process, Android unbinds the service.
    fn die(&self) {
        if self.dead.swap(true, Ordering::SeqCst) {
            return;
        }
        let killer = self.killer.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(mut k) = killer {
            k.kill();
        }
        // Dropping the reply senders fails their requests with `Poisoned`.
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.cancelled
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.died.send_replace(true);
        self.host_room.notify_all();
    }

    /// Ends everything the runtime holds, so nothing keeps `self` alive: closes the queues
    /// (ending the writer and the dispatcher), kills the child (ending the reader), drops the
    /// host functions and aborts the host calls.
    fn release(&self) {
        self.out.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.die();
        self.host.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.host_tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .abort_all();
    }

    /// [`Inner::die`] off the async threads.
    async fn die_async(self: &Arc<Self>) {
        let inner = self.clone();
        let _ = tokio::task::spawn_blocking(move || inner.die()).await;
    }

    fn touch(&self) {
        *self.last_seen.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
    }

    /// Sends request `msg` (made by `make` from a fresh id) and waits for its reply, killing the
    /// child when it stays silent past the wall of every request in flight.
    async fn request(
        self: &Arc<Self>,
        wall: Duration,
        body: Message,
        make: impl FnOnce(u64) -> RuntimeCore,
    ) -> Result<Message, RuntimeError> {
        if self.dead.load(Ordering::SeqCst) {
            return Err(RuntimeError::Poisoned);
        }
        let lens: Vec<usize> = body.bufs.iter().map(Vec::len).collect();
        check_message(body.json.len(), &lens).map_err(RuntimeError::Js)?;
        let (tx, mut rx) = oneshot::channel();
        // The id is taken and the frame queued under `out`'s lock: ids reach the child in order.
        let (id, queued) = {
            let out = self.out.lock().unwrap_or_else(|e| e.into_inner());
            let Some(out) = out.as_ref() else {
                return Err(RuntimeError::Poisoned);
            };
            let id = {
                let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
                if self.dead.load(Ordering::SeqCst) {
                    return Err(RuntimeError::Poisoned);
                }
                let id = self.next_id.fetch_add(1, Ordering::SeqCst);
                pending.insert(id, Pending { reply: tx, wall });
                id
            };
            (id, self.enqueue(out, make(id), body))
        };
        // A request dropped before its reply leaves nothing in flight.
        let _guard = PendingGuard {
            inner: self.clone(),
            id,
        };
        if !queued {
            self.die_async().await;
            return Err(RuntimeError::Poisoned);
        }
        let sent = Instant::now();
        // Silence counts from the last frame, or from this request if it came later; the wall
        // is the longest of the requests in flight (a bundled load may hold the engine for its
        // whole slice while a shorter request waits).
        let deadline = || {
            let seen = *self.last_seen.lock().unwrap_or_else(|e| e.into_inner());
            let longest = self
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .values()
                .map(|p| p.wall)
                .fold(wall, Duration::max);
            seen.max(sent) + longest
        };
        loop {
            tokio::select! {
                res = &mut rx => return res.unwrap_or(Err(RuntimeError::Poisoned)),
                () = tokio::time::sleep_until(deadline()) => {
                    if Instant::now() >= deadline() {
                        log::warn!(target: "pidroid::runtime", "the runtime child was silent past its wall; killing it");
                        self.die_async().await;
                        return Err(RuntimeError::Poisoned);
                    }
                }
            }
        }
    }

    /// Handles one frame from the child; `Err` is a breach.
    fn handle(
        self: &Arc<Self>,
        msg: RuntimeChild,
        body: Message,
        last_id: &mut u64,
    ) -> Result<(), String> {
        match msg {
            RuntimeChild::CallReply { id, result } => {
                // `pending` is held while `cancelled` is checked (lock order: `pending`, then
                // `cancelled`, as in [`PendingGuard`]): a request moves between them atomically.
                let pending = {
                    let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
                    match pending.remove(&id) {
                        Some(p) => p,
                        None => {
                            if self
                                .cancelled
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .remove(&id)
                            {
                                return Ok(());
                            }
                            return Err(format!("a reply to request {id}, which is not in flight"));
                        }
                    }
                };
                let res = result.map(|()| body).map_err(|e| match e {
                    WireRuntimeError::HeapExhausted => RuntimeError::HeapExhausted,
                    WireRuntimeError::CpuBudgetExceeded => RuntimeError::CpuBudgetExceeded,
                    WireRuntimeError::Poisoned => RuntimeError::Poisoned,
                    WireRuntimeError::Js(e) => RuntimeError::Js(e),
                });
                let _ = pending.reply.send(res);
            }
            RuntimeChild::HostCall { id, name } => {
                next_child_id(last_id, id)?;
                let f = self
                    .host
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .map(|host| host.get(&name).cloned().ok_or(name));
                let f = match f {
                    // Shutting down: nothing more runs.
                    None => return Ok(()),
                    Some(Err(name)) => {
                        return Err(format!(
                            "a call to host function {name:?}, which is not listed"
                        ))
                    }
                    Some(Ok(f)) => f,
                };
                let bytes = body.json.len() + body.bufs.iter().map(Vec::len).sum::<usize>();
                {
                    // Backpressure: over a cap, read nothing more from the child until earlier
                    // calls finish. The stall is the core's, not the child's silence.
                    let mut held = self.host_held.lock().unwrap_or_else(|e| e.into_inner());
                    while held.0 > 0
                        && (held.0 + 1 > MAX_HOST_CALLS || held.1 + bytes > MAX_HOST_BYTES)
                    {
                        if self.dead.load(Ordering::SeqCst) {
                            return Ok(());
                        }
                        self.touch();
                        held = self
                            .host_room
                            .wait_timeout(held, HELD_BACK_TICK)
                            .unwrap_or_else(|e| e.into_inner())
                            .0;
                    }
                    self.touch();
                    held.0 += 1;
                    held.1 += bytes;
                }
                if let Some(jobs) = self.jobs.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                    let _ = jobs.send(HostJob { id, f, body, bytes });
                }
            }
            RuntimeChild::Resolve { id, base, name } => {
                next_child_id(last_id, id)?;
                let resolve = AssertUnwindSafe(|| self.modules.resolve(&base, &name));
                let result = match std::panic::catch_unwind(resolve) {
                    Ok(Ok(name)) if name.len() > MAX_NAME_BYTES => {
                        Err(format!("the resolved name is over {MAX_NAME_BYTES} bytes"))
                    }
                    Ok(res) => res.map_err(bounded),
                    Err(_) => Err("module source failed".to_string()),
                };
                if !self.send(RuntimeCore::Resolved { id, result }, Message::default()) {
                    return Err("the reply queue is over its caps".into());
                }
            }
            RuntimeChild::Load { id, name } => {
                next_child_id(last_id, id)?;
                let mut result = wire_module(self.modules.as_ref(), &name).map_err(bounded);
                if let Ok(WireModule::Source(s)) = &result {
                    if let Err(e) = check_message(s.len(), &[]) {
                        result = Err(bounded(format!("the module is too large to send: {e}")));
                    }
                }
                if result.is_ok() {
                    self.loaded(&name);
                }
                if !self.send(RuntimeCore::ModuleReply { id, result }, Message::default()) {
                    return Err("the reply queue is over its caps".into());
                }
            }
            RuntimeChild::Limit {
                culprit,
                cpu,
                heap_used,
            } => {
                // Only an extension this runtime loaded can be the culprit.
                let culprit = culprit.filter(|c| {
                    self.extensions
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .contains(c)
                });
                *self.culprit.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some((culprit, LimitStats { cpu, heap_used }));
            }
            RuntimeChild::Alive => {}
            RuntimeChild::Started { .. } => return Err("a second answer to Start".into()),
        }
        Ok(())
    }
}

impl Inner {
    /// Notes module `name` as loaded: an installed extension's (`ext:<name>@<version>/…`) makes
    /// `<name>@<version>` a culprit the child may name.
    fn loaded(&self, name: &str) {
        if let Some(key) = name
            .strip_prefix("ext:")
            .and_then(|rest| rest.split_once('/'))
            .map(|(key, _)| key)
        {
            self.extensions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(key.to_string());
        }
    }

    /// One host call done: its share of the caps is free again.
    fn host_done(&self, bytes: usize) {
        let mut held = self.host_held.lock().unwrap_or_else(|e| e.into_inner());
        held.0 = held.0.saturating_sub(1);
        held.1 = held.1.saturating_sub(bytes);
        self.host_room.notify_all();
    }
}

/// When its request is dropped before the reply (cancelled), moves it from the requests in
/// flight (whose walls count) to the cancelled ones (whose reply is dropped), under both locks.
/// Past [`MAX_CANCELLED`] the child is killed (off the async threads).
struct PendingGuard {
    inner: Arc<Inner>,
    id: u64,
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        let mut pending = self.inner.pending.lock().unwrap_or_else(|e| e.into_inner());
        if pending.remove(&self.id).is_none() || self.inner.dead.load(Ordering::SeqCst) {
            return;
        }
        #[cfg(feature = "test-hooks")]
        std::thread::sleep(self.inner.cancel_delay);
        // Still under `pending`'s lock (then `cancelled`'s, the reader's order): a reply sees
        // the request in one of the two.
        let full = !note_cancelled(
            &mut self
                .inner
                .cancelled
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
            self.id,
        );
        drop(pending);
        if full {
            log::warn!(target: "pidroid::runtime", "over {MAX_CANCELLED} cancelled requests await the runtime child; killing it");
            let inner = self.inner.clone();
            inner.tasks.clone().spawn_blocking(move || inner.die());
        }
    }
}

/// Records cancelled request `id`; `false` when the set is full (the child is then killed).
fn note_cancelled(cancelled: &mut HashSet<u64>, id: u64) -> bool {
    if cancelled.len() >= MAX_CANCELLED {
        return false;
    }
    cancelled.insert(id);
    true
}

/// The bytes a frame carries (its body and text), counted against [`MAX_QUEUED_BYTES`].
fn frame_bytes(msg: &RuntimeCore, body: &Message) -> usize {
    let text = match msg {
        RuntimeCore::LoadModule { source, .. } => source.len(),
        RuntimeCore::ModuleReply {
            result: Ok(WireModule::Source(s)),
            ..
        } => s.len(),
        _ => 0,
    };
    body.json.len() + body.bufs.iter().map(Vec::len).sum::<usize>() + text
}

/// Runs the child's host calls: each starts in the order the child sent it, and they run
/// together on this one task (as on the engine thread in process). A host function that panics
/// answers an error. A reply the queue cannot take kills the child.
async fn dispatch(inner: Arc<Inner>, mut jobs: tokio::sync::mpsc::UnboundedReceiver<HostJob>) {
    let mut running = FuturesUnordered::new();
    loop {
        tokio::select! {
            biased;
            job = jobs.recv() => match job {
                Some(job) => running.push(run_host(job)),
                None => return,
            },
            Some((id, bytes, res)) = running.next(), if !running.is_empty() => {
                inner.host_done(bytes);
                let (result, reply) = match res {
                    Ok(m) => {
                        let lens: Vec<usize> = m.bufs.iter().map(Vec::len).collect();
                        match check_message(m.json.len(), &lens) {
                            Ok(()) => (Ok(()), m),
                            Err(e) => (Err(e), Message::default()),
                        }
                    }
                    Err(e) => (Err(bounded(e)), Message::default()),
                };
                if !inner.send(RuntimeCore::HostReply { id, result }, reply) {
                    inner.die_async().await;
                    return;
                }
            }
        }
    }
}

/// One host call; a panic in the function is an error answer.
async fn run_host(job: HostJob) -> (u64, usize, Result<Message, String>) {
    const FAILED: &str = "the host function failed";
    let HostJob { id, f, body, bytes } = job;
    let res = match std::panic::catch_unwind(AssertUnwindSafe(|| f(body))) {
        Ok(fut) => AssertUnwindSafe(fut)
            .catch_unwind()
            .await
            .unwrap_or_else(|_| Err(FAILED.to_string())),
        Err(_) => Err(FAILED.to_string()),
    };
    (id, bytes, res)
}

/// A child request id must be new: each larger than the last.
fn next_child_id(last: &mut u64, id: u64) -> Result<(), String> {
    if id <= *last {
        return Err(format!("request id {id} after {last}"));
    }
    *last = id;
    Ok(())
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

/// Writes the queued frames to the child until the queue closes; a write that fails kills the
/// child.
fn write_loop(inner: &Inner, mut to: File, frames: std::sync::mpsc::Receiver<Frame>) {
    for (msg, body, bytes) in frames {
        let res = write_runtime(&mut to, msg, &body);
        inner.queued_frames.fetch_sub(1, Ordering::SeqCst);
        inner.queued_bytes.fetch_sub(bytes, Ordering::SeqCst);
        if let Err(e) = res {
            if !inner.dead.load(Ordering::SeqCst) {
                log::warn!(target: "pidroid::runtime", "cannot write to the runtime child: {e}; killing it");
            }
            inner.die();
            return;
        }
    }
}

/// Reads the child's frames: the answer to `Start` first (to `started`), then everything else,
/// until the child's output ends or breaks the protocol; then kills it.
fn read_loop(
    inner: &Arc<Inner>,
    mut from: File,
    started: std::sync::mpsc::Sender<Result<(), RuntimeError>>,
) {
    let mut started = Some(started);
    let mut last_id = 0u64;
    loop {
        let (msg, body) = match read_runtime::<RuntimeChild>(&mut from) {
            Ok(frame) => frame,
            Err(e) => {
                if !inner.dead.load(Ordering::SeqCst) {
                    log::warn!(target: "pidroid::runtime", "the runtime child stopped: {e}");
                }
                break;
            }
        };
        inner.touch();
        if let Some(tx) = started.take() {
            let res = match msg {
                RuntimeChild::Started { durable, interface } => check_started(&durable, interface),
                RuntimeChild::CallReply { id: 0, result } => match result {
                    Err(WireRuntimeError::Js(e)) => Err(RuntimeError::Js(e)),
                    Err(e) => Err(RuntimeError::Js(format!("{e:?}"))),
                    Ok(()) => Err(RuntimeError::Js(
                        "the child answered Start without its build".into(),
                    )),
                },
                _ => Err(RuntimeError::Js("the child broke the protocol".into())),
            };
            let ok = res.is_ok();
            let _ = tx.send(res);
            if ok {
                continue;
            }
            break;
        }
        if let Err(e) = inner.handle(msg, body, &mut last_id) {
            log::warn!(target: "pidroid::runtime", "the runtime child broke the protocol: {e}; killing it");
            break;
        }
    }
    inner.die();
}

/// Checks a child's [`RuntimeChild::Started`] against this core's own build: the same Pi
/// Durable version ([`DURABLE_VERSION`]) and interface version ([`INTERFACE_VERSION`]). A
/// difference (an APK whose libraries come from two builds) refuses the start; there is no
/// retry. The values are compared only, never used otherwise: the backup before an upgrade keys
/// on the core's own version ([`crate::backup`]), so a hostile child cannot choose it. The
/// Durable text quoted in the error is cut to its cap.
pub(crate) fn check_started(durable: &str, interface: u32) -> Result<(), RuntimeError> {
    if interface != INTERFACE_VERSION {
        return Err(RuntimeError::Js(format!(
            "the runtime child speaks interface {interface}, but this core {INTERFACE_VERSION}; \
             reinstall PiDroid"
        )));
    }
    if durable == DURABLE_VERSION {
        return Ok(());
    }
    let cut = |s: &str, max: usize| -> String {
        if s.len() <= max {
            return s.escape_debug().to_string();
        }
        let mut end = max;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", s[..end].escape_debug())
    };
    Err(RuntimeError::Js(format!(
        "the runtime was built with Pi Durable {}, but this core with {DURABLE_VERSION}; \
         reinstall PiDroid",
        cut(durable, MAX_DURABLE_VERSION_BYTES),
    )))
}

/// A runtime child's answer to `CompileBundle`, checked before anyone reads it (the child is
/// untrusted): the names must be exactly `agent` then `asked`, in order, each with one buffer of
/// at least [`MIN_BYTECODE_BYTES`], the buffers within [`MAX_COMPILE_FRAME_BYTES`] in all.
/// Anything else is an error, and nothing in it is loaded.
fn check_compile_reply(
    asked: &[&str],
    reply: Message,
) -> Result<Vec<(String, Vec<u8>)>, RuntimeError> {
    let bad = |why: &str| RuntimeError::Js(format!("the runtime child's compile answer {why}"));
    let got: Vec<String> =
        serde_json::from_str(&reply.json).map_err(|_| bad("names are not a JSON array"))?;
    let want = std::iter::once(AGENT_MODULE).chain(asked.iter().copied());
    if got.len() != asked.len() + 1 || !got.iter().map(String::as_str).eq(want) {
        return Err(bad("names are not the ones asked for"));
    }
    if reply.bufs.len() != got.len() {
        return Err(bad("has a buffer count that is not its name count"));
    }
    if reply.buf_bytes() > MAX_COMPILE_FRAME_BYTES {
        return Err(bad("is over the size cap"));
    }
    if reply.bufs.iter().any(|b| b.len() < MIN_BYTECODE_BYTES) {
        return Err(bad("holds a module too short to be bytecode"));
    }
    Ok(got.into_iter().zip(reply.bufs).collect())
}

/// An agent runtime in a child process ([`RemoteFactory`]).
pub struct RemoteRuntime {
    inner: Arc<Inner>,
}

/// Refuses a name too long to send in a frame's header.
fn short(name: &str) -> Result<String, RuntimeError> {
    if name.len() > MAX_NAME_BYTES {
        return Err(RuntimeError::Js(format!(
            "a module or export name is over {MAX_NAME_BYTES} bytes"
        )));
    }
    Ok(name.to_string())
}

impl RemoteRuntime {
    fn wall(&self, trust: Trust) -> Duration {
        remote_wall(match trust {
            Trust::Bundled => self.inner.limits.trusted_load_slice,
            Trust::Untrusted => self.inner.limits.cpu_slice,
        })
    }
}

#[async_trait::async_trait]
impl AgentRuntime for RemoteRuntime {
    async fn load_module(
        &self,
        name: &str,
        source: String,
        trust: Trust,
    ) -> Result<(), RuntimeError> {
        let name = short(name)?;
        let bundled = trust == Trust::Bundled;
        if let Err(e) = check_message(source.len(), &[]) {
            return Err(RuntimeError::Js(e));
        }
        self.inner.loaded(&name);
        self.inner
            .request(self.wall(trust), Message::default(), move |id| {
                RuntimeCore::LoadModule {
                    id,
                    name,
                    source,
                    bundled,
                }
            })
            .await
            .map(|_| ())
    }

    /// Sends `bytecode` as the frame's message: the child evaluates `agent` and keeps any other
    /// name's bytes for the imports that name it (`RuntimeCore::LoadBytecode`). QuickJS does not
    /// verify bytecode, so the bytes must be the child's own compiler's output
    /// ([`AgentRuntime::compile_bundle`]), which the core caches by what it was built from.
    async fn load_bytecode(
        &self,
        name: &str,
        bytecode: Vec<u8>,
        trust: Trust,
    ) -> Result<(), RuntimeError> {
        let name = short(name)?;
        let bundled = trust == Trust::Bundled;
        if bytecode.len() > MAX_COMPILE_FRAME_BYTES {
            return Err(RuntimeError::Js(format!(
                "bytecode of {} bytes is over the {MAX_COMPILE_FRAME_BYTES}-byte cap",
                bytecode.len()
            )));
        }
        self.inner
            .request(
                self.wall(trust),
                Message {
                    json: String::new(),
                    bufs: vec![bytecode],
                },
                move |id| RuntimeCore::LoadBytecode { id, name, bundled },
            )
            .await
            .map(|_| ())
    }

    /// Sends the sources (`RuntimeCore::CompileBundle`) and returns the child's bytecode. The
    /// child is untrusted, so its answer is checked before anyone reads it: the names must be
    /// exactly `agent` and the names asked for, in order, one non-empty buffer each, within
    /// [`MAX_COMPILE_FRAME_BYTES`]; anything else is an error here (the bytes are never loaded).
    async fn compile_bundle(
        &self,
        entry: &str,
        modules: &[(String, String)],
    ) -> Result<Vec<(String, Vec<u8>)>, RuntimeError> {
        let js = |m: String| RuntimeError::Js(m);
        if modules.len() + 1 > MAX_COMPILE_MODULES {
            return Err(js(format!(
                "{} modules; one compile takes at most {MAX_COMPILE_MODULES}",
                modules.len() + 1
            )));
        }
        if modules
            .iter()
            .any(|(n, _)| n.len() > MAX_COMPILE_NAME_BYTES)
        {
            return Err(js(format!(
                "a module name is over {MAX_COMPILE_NAME_BYTES} bytes"
            )));
        }
        let bytes = modules.iter().fold(entry.len(), |n, (_, s)| n + s.len());
        if bytes > MAX_COMPILE_FRAME_BYTES {
            return Err(js(format!(
                "{bytes} bytes of source; one compile takes at most {MAX_COMPILE_FRAME_BYTES}"
            )));
        }
        let names: Vec<&str> = modules.iter().map(|(n, _)| n.as_str()).collect();
        let body = Message {
            json: serde_json::to_string(&names).map_err(|e| js(e.to_string()))?,
            bufs: std::iter::once(entry)
                .chain(modules.iter().map(|(_, s)| s.as_str()))
                .map(|s| s.as_bytes().to_vec())
                .collect(),
        };
        let reply = self
            .inner
            .request(self.wall(Trust::Bundled), body, |id| {
                RuntimeCore::CompileBundle { id, bundled: true }
            })
            .await?;
        check_compile_reply(&names, reply)
    }

    async fn call(
        &self,
        module: &str,
        export: &str,
        args: Message,
    ) -> Result<Message, RuntimeError> {
        let module = short(module)?;
        let export = short(export)?;
        self.inner
            .request(self.wall(Trust::Untrusted), args, move |id| {
                RuntimeCore::Call { id, module, export }
            })
            .await
    }

    /// Stops the child (asks, then kills it), joins its threads, and drops the host functions
    /// and every host call still running, so nothing the runtime held outlives it.
    async fn shutdown(&self) {
        let inner = self.inner.clone();
        let _ = inner.send(RuntimeCore::Shutdown, Message::default());
        // Closing the queue ends the writer once it has written what is queued.
        inner.out.lock().unwrap_or_else(|e| e.into_inner()).take();
        inner.die_async().await;
        let threads = std::mem::take(&mut *inner.threads.lock().unwrap_or_else(|e| e.into_inner()));
        let _ = tokio::task::spawn_blocking(move || {
            for t in threads {
                let _ = t.join();
            }
        })
        .await;
        let host = inner.host.lock().unwrap_or_else(|e| e.into_inner()).take();
        drop(host);
        inner.jobs.lock().unwrap_or_else(|e| e.into_inner()).take();
        let mut tasks =
            std::mem::take(&mut *inner.host_tasks.lock().unwrap_or_else(|e| e.into_inner()));
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }

    fn limits(&self) -> RuntimeLimits {
        self.inner.limits
    }

    fn limit_culprit(&self) -> Option<Option<String>> {
        let hit = self.inner.culprit.lock().unwrap_or_else(|e| e.into_inner());
        hit.as_ref().map(|(culprit, _)| culprit.clone())
    }

    fn limit_stats(&self) -> Option<LimitStats> {
        let hit = self.inner.culprit.lock().unwrap_or_else(|e| e.into_inner());
        hit.as_ref().map(|(_, stats)| *stats)
    }

    /// Turns `true` once the child is dead: it exited or crashed, broke the protocol, stayed
    /// silent past the wall, or was killed (by [`AgentRuntime::shutdown`] too).
    fn death(&self) -> Option<tokio::sync::watch::Receiver<bool>> {
        Some(self.inner.died.subscribe())
    }
}

impl Drop for RemoteRuntime {
    /// The last handle gone: the child is killed, and the host calls still running end.
    fn drop(&mut self) {
        self.inner.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_started_accepts_matching_and_refuses_other() {
        assert!(check_started(DURABLE_VERSION, INTERFACE_VERSION).is_ok());
        let e = check_started(DURABLE_VERSION, INTERFACE_VERSION + 1).unwrap_err();
        assert!(
            e.to_string().ends_with(&format!(
                "the runtime child speaks interface {}, but this core {INTERFACE_VERSION}; reinstall PiDroid",
                INTERFACE_VERSION + 1
            )),
            "{e}"
        );
        assert!(check_started("0.0.0-other", INTERFACE_VERSION).is_err());
    }

    fn reply(names: &[&str], sizes: &[usize]) -> Message {
        Message {
            json: serde_json::to_string(names).unwrap(),
            bufs: sizes.iter().map(|n| vec![28; *n]).collect(),
        }
    }

    #[test]
    fn compile_reply_is_checked() {
        let asked = ["chunks/a.mjs", "chunks/b.mjs"];
        let good = reply(&["agent", "chunks/a.mjs", "chunks/b.mjs"], &[10, 10, 10]);
        let out = check_compile_reply(&asked, good).unwrap();
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].0, "agent");
        let refused = |m: Message, why: &str| {
            let e = check_compile_reply(&asked, m).unwrap_err().to_string();
            assert!(e.contains(why), "{e}");
        };
        refused(Message::json("not json"), "not a JSON array");
        refused(Message::json("[1,2,3]"), "not a JSON array");
        // Other names, other order, missing or extra modules, a renamed entry.
        refused(
            reply(&["agent", "chunks/b.mjs", "chunks/a.mjs"], &[10, 10, 10]),
            "not the ones asked for",
        );
        refused(
            reply(&["agent", "chunks/a.mjs", "evil"], &[10, 10, 10]),
            "not the ones asked for",
        );
        refused(
            reply(&["agent", "chunks/a.mjs"], &[10, 10]),
            "not the ones asked for",
        );
        refused(
            reply(&["main", "chunks/a.mjs", "chunks/b.mjs"], &[10, 10, 10]),
            "not the ones asked for",
        );
        // Buffers that do not match the names, are too short, or are over the cap.
        refused(
            reply(&["agent", "chunks/a.mjs", "chunks/b.mjs"], &[10, 10]),
            "buffer count",
        );
        refused(
            reply(&["agent", "chunks/a.mjs", "chunks/b.mjs"], &[10, 0, 10]),
            "too short",
        );
        refused(
            reply(
                &["agent", "chunks/a.mjs", "chunks/b.mjs"],
                &[MAX_COMPILE_FRAME_BYTES, 10, 10],
            ),
            "over the size cap",
        );
    }

    /// Serves the base's chunks to the imports of a loaded entry: relative names resolve against
    /// the importer, and every chunk loads as the bytecode the core handed the child.
    #[cfg(all(feature = "test-hooks", feature = "convert-child"))]
    struct Chunks(Vec<String>);

    #[cfg(all(feature = "test-hooks", feature = "convert-child"))]
    impl ModuleSource for Chunks {
        fn resolve(&self, base: &str, name: &str) -> Result<String, String> {
            if !(name.starts_with("./") || name.starts_with("../")) {
                return Ok(name.to_string());
            }
            let mut parts: Vec<&str> = base.split('/').collect();
            parts.pop();
            for seg in name.split('/') {
                match seg {
                    "." => {}
                    ".." => {
                        parts.pop();
                    }
                    s => parts.push(s),
                }
            }
            Ok(parts.join("/"))
        }

        fn load(&self, name: &str) -> Result<pidroid_runtime::runtime::ModuleCode, String> {
            // Only the name crosses (`WireModule::Bytecode`): the child holds the bytes.
            if self.0.iter().any(|n| n == name) {
                Ok(pidroid_runtime::runtime::ModuleCode::Bytecode(&[]))
            } else {
                Err(format!("no module {name}"))
            }
        }
    }

    /// Through a real runtime child: the sources go in, bytecode comes back under the names
    /// asked for, every module loads from those bytes (the chunks kept for the entry's imports),
    /// the entry boots and answers `interfaceVersion`. `RemoteFactory::spawn` has already run
    /// `check_started`. Needs the child binary built with test hooks:
    /// `cargo build -p pidroid-runtime --bins --features pidroid-runtime/test-hooks`.
    #[cfg(all(feature = "test-hooks", feature = "convert-child"))]
    #[tokio::test(flavor = "multi_thread")]
    async fn compile_then_load_through_the_pipe() {
        let Some((entry, chunks)) = crate::jsbuild::test_support::base_sources() else {
            return;
        };
        let spawner = crate::runtime_child::DesktopSpawner::beside_current_exe();
        assert!(
            spawner.exe().is_file(),
            "{} is missing: build it with `cargo build -p pidroid-runtime --bins --features pidroid-runtime/test-hooks`",
            spawner.exe().display()
        );
        let names: Vec<String> = chunks.iter().map(|(n, _)| n.clone()).collect();
        let rt = RemoteFactory::new(Arc::new(spawner))
            .spawn(
                RuntimeLimits::default(),
                HostTable::new(),
                Arc::new(Chunks(names.clone())),
            )
            .expect("the child starts");
        let compiled = rt.compile_bundle(&entry, &chunks).await.expect("compiles");
        assert_eq!(compiled[0].0, AGENT_MODULE);
        assert_eq!(
            compiled[1..]
                .iter()
                .map(|(n, _)| n.clone())
                .collect::<Vec<_>>(),
            names
        );
        // The chunks first (kept for the imports), then the entry (evaluated).
        for (name, bytes) in compiled[1..].iter().cloned().chain([compiled[0].clone()]) {
            rt.load_bytecode(&name, bytes, Trust::Bundled)
                .await
                .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        }
        let version = rt
            .call(AGENT_MODULE, "interfaceVersion", Message::json("[]"))
            .await
            .expect("interfaceVersion");
        assert_eq!(version.json, INTERFACE_VERSION.to_string());
        rt.shutdown().await;
    }

    #[test]
    fn cancelled_set_is_capped() {
        let mut set = HashSet::new();
        for id in 0..MAX_CANCELLED as u64 {
            assert!(note_cancelled(&mut set, id));
        }
        assert!(!note_cancelled(&mut set, u64::MAX));
        assert_eq!(set.len(), MAX_CANCELLED);
        assert!(!set.contains(&u64::MAX));
    }
}
