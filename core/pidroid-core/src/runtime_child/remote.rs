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

use std::collections::HashMap;
use std::fs::File;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pidroid_runtime::runtime::{
    AgentRuntime, HostTable, Message, ModuleSource, RuntimeError, RuntimeFactory, RuntimeLimits,
    Trust,
};
use pidroid_runtime::wire::{
    check_message, read_runtime, write_runtime, RuntimeChild, RuntimeCore, WireRuntimeError,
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
const NO_CHILD: &str = "the runtime child could not start";
/// Most bytes of an error text the core sends the child.
const MAX_ERROR_BYTES: usize = 32 << 10;

/// Makes runtimes that run in a child process each ([`RemoteRuntime`]). Set it on
/// `AgentConfig::runtime_factory`; a spawn that fails fails the agent's start (or restart):
/// there is no fallback to an in-process runtime.
pub struct RemoteFactory {
    spawner: Arc<dyn RuntimeSpawner>,
    /// Test-only: the last runtime this started.
    #[cfg(feature = "test-hooks")]
    last: Mutex<std::sync::Weak<Inner>>,
}

impl RemoteFactory {
    pub fn new(spawner: Arc<dyn RuntimeSpawner>) -> Self {
        Self {
            spawner,
            #[cfg(feature = "test-hooks")]
            last: Mutex::default(),
        }
    }

    /// Test-only: kills the child of the last runtime this started, as a crash would end it;
    /// `false` if that runtime is gone.
    #[cfg(feature = "test-hooks")]
    pub fn kill_runtime_child(&self) -> bool {
        let last = self.last.lock().unwrap_or_else(|e| e.into_inner()).upgrade();
        match last {
            Some(inner) => {
                let killer = inner.killer.lock().unwrap_or_else(|e| e.into_inner()).take();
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

    /// Test-only: the pid of the last runtime's child, when the spawner knows it.
    #[cfg(feature = "test-hooks")]
    pub fn last_pid(&self) -> Option<u32> {
        let last = self.last.lock().unwrap_or_else(|e| e.into_inner()).upgrade();
        last.and_then(|inner| inner.pid)
    }
}

impl RuntimeFactory for RemoteFactory {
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
        let (out_tx, out_rx) = std::sync::mpsc::channel::<(RuntimeCore, Message)>();
        let inner = Arc::new(Inner {
            out: Mutex::new(Some(out_tx)),
            pending: Mutex::default(),
            next_id: AtomicU64::new(1),
            dead: AtomicBool::new(false),
            culprit: Mutex::new(None),
            pid: killer.pid,
            killer: Mutex::new(Some(killer)),
            last_seen: Mutex::new(Instant::now()),
            host: Mutex::new(Some(host)),
            host_tasks: Mutex::new(tokio::task::JoinSet::new()),
            modules,
            tasks,
            limits,
            threads: Mutex::default(),
        });
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let writer = std::thread::Builder::new()
            .name("pidroid-rt-out".into())
            .spawn(move || write_loop(to_child, out_rx));
        let reader = {
            let inner = inner.clone();
            std::thread::Builder::new()
                .name("pidroid-rt-in".into())
                .spawn(move || read_loop(&inner, from_child, started_tx))
        };
        let (writer, reader) = match (writer, reader) {
            (Ok(w), Ok(r)) => (w, r),
            _ => {
                inner.die();
                return Err(RuntimeError::Js(format!("{NO_CHILD}: no thread")));
            }
        };
        *inner.threads.lock().unwrap_or_else(|e| e.into_inner()) = vec![writer, reader];
        inner.send(start, Message::default());
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let started = match started_rx.recv_timeout(left) {
            Ok(res) => res,
            Err(_) => Err(RuntimeError::Js(format!(
                "{NO_CHILD}: it did not answer within {wall:?}"
            ))),
        };
        if let Err(e) = started {
            inner.die();
            return Err(match e {
                RuntimeError::Js(e) if e.starts_with(NO_CHILD) => RuntimeError::Js(e),
                e => RuntimeError::Js(format!("{NO_CHILD}: {e}")),
            });
        }
        #[cfg(feature = "test-hooks")]
        {
            *self.last.lock().unwrap_or_else(|e| e.into_inner()) = Arc::downgrade(&inner);
        }
        Ok(Arc::new(RemoteRuntime { inner }))
    }
}

/// A request in flight: where its reply goes, and the wall it allows the child.
struct Pending {
    reply: oneshot::Sender<Result<Message, RuntimeError>>,
    wall: Duration,
}

/// What a [`RemoteRuntime`] shares with its reader thread.
struct Inner {
    /// Frames for the writer thread; `None` once shut down.
    out: Mutex<Option<std::sync::mpsc::Sender<(RuntimeCore, Message)>>>,
    pending: Mutex<HashMap<u64, Pending>>,
    /// The core's request ids; `Start` is 0.
    next_id: AtomicU64,
    /// Set once the child is dead or killed: every request fails `Poisoned`.
    dead: AtomicBool,
    /// [`RuntimeChild::Limit`]'s culprit, once the child sent one.
    culprit: Mutex<Option<Option<String>>>,
    pid: Option<u32>,
    killer: Mutex<Option<Killer>>,
    /// When the last frame came from the child.
    last_seen: Mutex<Instant>,
    /// The host functions; taken at shutdown, so they go with the runtime.
    host: Mutex<Option<HostTable>>,
    /// The host calls running for the child.
    host_tasks: Mutex<tokio::task::JoinSet<()>>,
    modules: Arc<dyn ModuleSource>,
    /// Where host calls run.
    tasks: tokio::runtime::Handle,
    limits: RuntimeLimits,
    /// The writer and reader threads, joined at shutdown.
    threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
}

impl Inner {
    /// Queues a frame for the child; dropped once shut down or dead.
    fn send(&self, msg: RuntimeCore, body: Message) {
        if let Some(out) = self.out.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = out.send((msg, body));
        }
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
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).clear();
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
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, mut rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            if self.dead.load(Ordering::SeqCst) {
                return Err(RuntimeError::Poisoned);
            }
            pending.insert(id, Pending { reply: tx, wall });
        }
        let sent = Instant::now();
        self.send(make(id), body);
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
    fn handle(self: &Arc<Self>, msg: RuntimeChild, body: Message, last_id: &mut u64) -> Result<(), String> {
        match msg {
            RuntimeChild::CallReply { id, result } => {
                let pending = self
                    .pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id)
                    .ok_or_else(|| format!("a reply to request {id}, which is not in flight"))?;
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
                    Some(Err(name)) => return Err(format!("a call to host function {name:?}, which is not listed")),
                    Some(Ok(f)) => f,
                };
                let inner = self.clone();
                let mut tasks = self.host_tasks.lock().unwrap_or_else(|e| e.into_inner());
                while tasks.try_join_next().is_some() {}
                tasks.spawn_on(
                    async move {
                        let res = f(body).await;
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
                        inner.send(RuntimeCore::HostReply { id, result }, reply);
                    },
                    &self.tasks,
                );
            }
            RuntimeChild::Resolve { id, base, name } => {
                next_child_id(last_id, id)?;
                let resolve = std::panic::AssertUnwindSafe(|| self.modules.resolve(&base, &name));
                let result = std::panic::catch_unwind(resolve)
                    .unwrap_or_else(|_| Err("module source failed".to_string()));
                self.send(RuntimeCore::Resolved { id, result }, Message::default());
            }
            RuntimeChild::Load { id, name } => {
                next_child_id(last_id, id)?;
                let mut result = wire_module(self.modules.as_ref(), &name);
                if let Ok(pidroid_runtime::wire::WireModule::Source(s)) = &result {
                    if let Err(e) = check_message(s.len(), &[]) {
                        result = Err(format!("the module is too large to send: {e}"));
                    }
                }
                self.send(RuntimeCore::ModuleReply { id, result }, Message::default());
            }
            RuntimeChild::Limit { culprit } => {
                *self.culprit.lock().unwrap_or_else(|e| e.into_inner()) = Some(culprit);
            }
            RuntimeChild::Alive => {}
        }
        Ok(())
    }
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

/// Writes the queued frames to the child until the queue closes or the pipe breaks (the reader
/// sees the child's end and kills it).
fn write_loop(mut to: File, frames: std::sync::mpsc::Receiver<(RuntimeCore, Message)>) {
    for (msg, body) in frames {
        if write_runtime(&mut to, msg, &body).is_err() {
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
                RuntimeChild::CallReply { id: 0, result } => result.map_err(|e| match e {
                    WireRuntimeError::Js(e) => RuntimeError::Js(e),
                    e => RuntimeError::Js(format!("{e:?}")),
                }),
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

/// An agent runtime in a child process ([`RemoteFactory`]).
pub struct RemoteRuntime {
    inner: Arc<Inner>,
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
        let name = name.to_string();
        let bundled = trust == Trust::Bundled;
        if let Err(e) = check_message(source.len(), &[]) {
            return Err(RuntimeError::Js(e));
        }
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

    /// Sends only `name`: the child loads its own embedded bytecode of that name (the agent
    /// bundle as `agent`, a chunk under its manifest name) or refuses. `bytecode` stays here.
    async fn load_bytecode(
        &self,
        name: &str,
        _bytecode: &'static [u8],
        trust: Trust,
    ) -> Result<(), RuntimeError> {
        let name = name.to_string();
        let bundled = trust == Trust::Bundled;
        self.inner
            .request(self.wall(trust), Message::default(), move |id| {
                RuntimeCore::LoadBytecode { id, name, bundled }
            })
            .await
            .map(|_| ())
    }

    async fn call(
        &self,
        module: &str,
        export: &str,
        args: Message,
    ) -> Result<Message, RuntimeError> {
        let module = module.to_string();
        let export = export.to_string();
        self.inner
            .request(self.wall(Trust::Untrusted), args, move |id| RuntimeCore::Call {
                id,
                module,
                export,
            })
            .await
    }

    /// Stops the child (asks, then kills it), joins its threads, and drops the host functions
    /// and every host call still running, so nothing the runtime held outlives it.
    async fn shutdown(&self) {
        let inner = self.inner.clone();
        inner.send(RuntimeCore::Shutdown, Message::default());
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
        let mut tasks = std::mem::take(&mut *inner.host_tasks.lock().unwrap_or_else(|e| e.into_inner()));
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }

    fn limits(&self) -> RuntimeLimits {
        self.inner.limits
    }

    fn limit_culprit(&self) -> Option<Option<String>> {
        self.inner.culprit.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Drop for RemoteRuntime {
    /// The last handle gone: the child is killed, and the host calls still running end.
    fn drop(&mut self) {
        self.inner.out.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.inner.die();
        self.inner.host.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.inner
            .host_tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .abort_all();
    }
}
