//! The runtime actor: a dedicated OS thread owning a current-thread tokio runtime, a
//! `LocalSet` and the QuickJS [`Engine`]. Commands arrive over an mpsc channel and each one
//! runs as its own local task, so several calls can be in flight at once.
//!
//! The actor is poisoned when the CPU watchdog trips (in a command or in a job run by the
//! drive future), when the heap is found at its cap around a command (a caught or detached
//! OOM), when a command fails with `HeapExhausted`, or when a command task panics. The first command to observe a limit error reports it; every
//! other later or in-flight command returns [`RuntimeError::Poisoned`]. Callers must spawn a
//! new runtime. A dead actor thread reads as `Poisoned` too.

use std::cell::Cell;
use std::future::Future;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use tokio::sync::{mpsc, oneshot};
use tokio::task::LocalSet;

use super::quickjs::{Engine, Tripwire};
use super::{
    AgentRuntime, HostTable, LimitStats, Message, ModuleCode, ModuleSource, NoModules,
    RuntimeError, RuntimeLimits, Trust,
};

type Reply<T> = oneshot::Sender<Result<T, RuntimeError>>;

enum Command {
    Load {
        name: String,
        code: ModuleCode,
        trust: Trust,
        reply: Reply<()>,
    },
    Call {
        module: String,
        export: String,
        args: Message,
        reply: Reply<Message>,
    },
    /// Answered by the actor's receive loop on the actor thread, as soon as the thread is free.
    Ping(oneshot::Sender<()>),
    /// Stops the actor now, even while other handles or in-flight commands remain.
    Shutdown,
}

/// Handle to a runtime actor. Cloning shares the actor; it stops when every handle is dropped.
#[derive(Clone)]
pub struct RuntimeHandle {
    tx: mpsc::UnboundedSender<Command>,
    limits: RuntimeLimits,
    /// The actor thread, taken by the first [`RuntimeHandle::shutdown`].
    thread: Arc<Mutex<Option<JoinHandle<()>>>>,
    /// The actor's poisoned state, read by [`AgentRuntime::limit_culprit`].
    trip: Arc<Tripwire>,
}

impl RuntimeHandle {
    /// Starts the actor thread with [`NoModules`] and waits until the runtime and host
    /// functions are set up.
    pub fn spawn(limits: RuntimeLimits, host: HostTable) -> Result<Self, RuntimeError> {
        Self::spawn_with_modules(limits, host, Arc::new(NoModules))
    }

    /// Starts the actor thread with its imports served by `modules` and waits until the
    /// runtime and host functions are set up.
    pub fn spawn_with_modules(
        limits: RuntimeLimits,
        host: HostTable,
        modules: Arc<dyn ModuleSource>,
    ) -> Result<Self, RuntimeError> {
        Self::spawn_named("pidroid-js", limits, host, modules)
    }

    /// [`RuntimeHandle::spawn_with_modules`] on an actor thread named `thread`.
    pub fn spawn_named(
        thread: &str,
        limits: RuntimeLimits,
        host: HostTable,
        modules: Arc<dyn ModuleSource>,
    ) -> Result<Self, RuntimeError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let (init_tx, init_rx) = std::sync::mpsc::channel();
        let trip = Arc::new(Tripwire::default());
        let actor_trip = trip.clone();
        let thread = std::thread::Builder::new()
            .name(thread.into())
            .spawn(move || actor_main(limits, host, modules, actor_trip, rx, init_tx))
            .map_err(|e| RuntimeError::Js(format!("failed to start runtime thread: {e}")))?;
        init_rx.recv().map_err(|_| RuntimeError::Poisoned)??;
        Ok(Self {
            tx,
            limits,
            thread: Arc::new(Mutex::new(Some(thread))),
            trip,
        })
    }

    /// Stops the actor for every handle and waits until its thread has exited. It poisons the
    /// actor first, so running JS is interrupted at its next check (it may be resetting its CPU
    /// slice through host calls), and no host call starts. In-flight and later commands get
    /// [`RuntimeError::Poisoned`]. Once this returns, the engine and the
    /// host functions it held (and whatever they captured) have been dropped, and the actor's
    /// blocking tasks have finished. Only the first call (from any clone) waits; later calls
    /// return at once, even while that first wait is still in progress.
    pub async fn shutdown(&self) {
        self.trip.set();
        let _ = self.tx.send(Command::Shutdown);
        let thread = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(thread) = thread {
            // A panicked actor thread has exited too; nothing else to report.
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }
    }

    /// The limits this runtime was spawned with.
    pub fn limits(&self) -> RuntimeLimits {
        self.limits
    }

    /// Whether the heap cap refused any allocation of this engine, also one whose
    /// `out of memory` error JS caught.
    pub(crate) fn heap_refused(&self) -> bool {
        self.trip.heap_refusals() > 0
    }

    /// Declares and evaluates an ES module (awaiting top-level await) under `name`, as
    /// [`Trust::Untrusted`].
    pub async fn load_module(&self, name: &str, source: String) -> Result<(), RuntimeError> {
        self.load_module_with(name, source, Trust::Untrusted).await
    }

    /// Declares and evaluates an ES module under `name`. A [`Trust::Bundled`] load's slice
    /// gets [`RuntimeLimits::trusted_load_slice`] instead of [`RuntimeLimits::cpu_slice`].
    pub async fn load_module_with(
        &self,
        name: &str,
        source: String,
        trust: Trust,
    ) -> Result<(), RuntimeError> {
        self.load_code(name, ModuleCode::Source(source), trust)
            .await
    }

    /// Loads and evaluates a module from `'static` QuickJS bytecode (see
    /// [`AgentRuntime::load_bytecode`], which leaks its bytes and calls this).
    pub async fn load_static_bytecode(
        &self,
        name: &str,
        bytecode: &'static [u8],
        trust: Trust,
    ) -> Result<(), RuntimeError> {
        self.load_code(name, ModuleCode::Bytecode(bytecode), trust)
            .await
    }

    /// Checks `bytecode`'s header and leaks it into the `'static` slice the runtime keeps (see
    /// [`AgentRuntime::load_bytecode`]); bytes that fail the check are not leaked.
    pub fn leak_bytecode(bytecode: Vec<u8>) -> Result<&'static [u8], RuntimeError> {
        super::quickjs::check_bytecode_header(&bytecode).map_err(RuntimeError::Js)?;
        Ok(Box::leak(bytecode.into_boxed_slice()))
    }

    /// Compiles the bundle on a blocking thread (see [`AgentRuntime::compile_bundle`]); the
    /// actor thread is not used, so a long compile does not hold up its pings.
    pub async fn compile_bundle(
        &self,
        entry: &str,
        modules: &[(String, String)],
    ) -> Result<Vec<(String, Vec<u8>)>, RuntimeError> {
        let entry = entry.to_string();
        let modules = modules.to_vec();
        tokio::task::spawn_blocking(move || super::quickjs::compile_modules(&entry, &modules))
            .await
            .map_err(|e| RuntimeError::Js(format!("the compiler panicked: {e}")))?
            .map_err(RuntimeError::Js)
    }

    /// Loads and evaluates a module from `code`, source or (guarded) bytecode.
    pub(crate) async fn load_code(
        &self,
        name: &str,
        code: ModuleCode,
        trust: Trust,
    ) -> Result<(), RuntimeError> {
        self.request(|reply| Command::Load {
            name: name.to_string(),
            code,
            trust,
            reply,
        })
        .await
    }

    /// Calls export `export` of module `module`. `args.json` is a boundary-encoded JSON array,
    /// spread as arguments; the (awaited) return value comes back boundary-encoded.
    pub async fn call(
        &self,
        module: &str,
        export: &str,
        args: Message,
    ) -> Result<Message, RuntimeError> {
        self.request(|reply| Command::Call {
            module: module.to_string(),
            export: export.to_string(),
            args,
            reply,
        })
        .await
    }

    /// Waits until the actor thread is free to answer (no JS running on it); `false` once the
    /// actor is gone. A remote runtime's child pings while it has work in flight, so its core
    /// can tell a busy or waiting engine from a wedged one (`child::serve_runtime`).
    pub async fn ping(&self) -> bool {
        let (reply, rx) = oneshot::channel();
        self.tx.send(Command::Ping(reply)).is_ok() && rx.await.is_ok()
    }

    async fn request<T>(&self, cmd: impl FnOnce(Reply<T>) -> Command) -> Result<T, RuntimeError> {
        let (reply, rx) = oneshot::channel();
        // A closed channel or a dropped reply means the actor thread or command task died.
        self.tx
            .send(cmd(reply))
            .map_err(|_| RuntimeError::Poisoned)?;
        rx.await.map_err(|_| RuntimeError::Poisoned)?
    }
}

#[async_trait::async_trait]
impl AgentRuntime for RuntimeHandle {
    async fn load_module(
        &self,
        name: &str,
        source: String,
        trust: Trust,
    ) -> Result<(), RuntimeError> {
        RuntimeHandle::load_module_with(self, name, source, trust).await
    }

    async fn load_bytecode(
        &self,
        name: &str,
        bytecode: Vec<u8>,
        trust: Trust,
    ) -> Result<(), RuntimeError> {
        let bytecode = RuntimeHandle::leak_bytecode(bytecode)?;
        RuntimeHandle::load_static_bytecode(self, name, bytecode, trust).await
    }

    async fn compile_bundle(
        &self,
        entry: &str,
        modules: &[(String, String)],
    ) -> Result<Vec<(String, Vec<u8>)>, RuntimeError> {
        RuntimeHandle::compile_bundle(self, entry, modules).await
    }

    async fn call(
        &self,
        module: &str,
        export: &str,
        args: Message,
    ) -> Result<Message, RuntimeError> {
        RuntimeHandle::call(self, module, export, args).await
    }

    async fn shutdown(&self) {
        RuntimeHandle::shutdown(self).await
    }

    fn limits(&self) -> RuntimeLimits {
        RuntimeHandle::limits(self)
    }

    fn limit_culprit(&self) -> Option<Option<String>> {
        self.trip.limit_culprit()
    }

    fn limit_stats(&self) -> Option<LimitStats> {
        self.trip.limit_stats()
    }
}

fn actor_main(
    limits: RuntimeLimits,
    host: HostTable,
    modules: Arc<dyn ModuleSource>,
    trip: Arc<Tripwire>,
    mut rx: mpsc::UnboundedReceiver<Command>,
    init_tx: std::sync::mpsc::Sender<Result<(), RuntimeError>>,
) {
    let tokio_rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            let _ = init_tx.send(Err(RuntimeError::Js(format!(
                "failed to build tokio runtime: {e}"
            ))));
            return;
        }
    };
    let local = LocalSet::new();
    local.block_on(&tokio_rt, async move {
        let engine = match Engine::new(limits, host, modules, trip.clone()).await {
            Ok(engine) => Rc::new(engine),
            Err(e) => {
                let _ = init_tx.send(Err(e));
                return;
            }
        };
        let _ = init_tx.send(Ok(()));
        let poison = Rc::new(Poison {
            trip,
            reported: Cell::new(false),
        });

        // Keeps host futures and timers progressing while no command is running; every command
        // ends with `Engine::settle`, which flushes leftover jobs and re-wakes this future.
        let drive = engine.drive();
        let drive_guard = PoisonOnPanic(poison.trip.clone());
        let drive = tokio::task::spawn_local(async move {
            let _guard = drive_guard;
            drive.await;
        });

        while let Some(cmd) = rx.recv().await {
            let cmd = match cmd {
                Command::Shutdown => break,
                Command::Ping(reply) => {
                    let _ = reply.send(());
                    continue;
                }
                cmd => cmd,
            };
            let engine = engine.clone();
            let poison = poison.clone();
            tokio::task::spawn_local(async move {
                let _guard = PoisonOnPanic(poison.trip.clone());
                match cmd {
                    Command::Load {
                        name,
                        code,
                        trust,
                        reply,
                    } => {
                        let res = poison
                            .guard(&engine, async {
                                engine
                                    .settle(engine.load_module(name, code, trust).await)
                                    .await
                            })
                            .await;
                        let _ = reply.send(res);
                    }
                    Command::Call {
                        module,
                        export,
                        args,
                        reply,
                    } => {
                        let res = poison
                            .guard(&engine, async {
                                engine
                                    .settle(engine.call(&module, &export, args).await)
                                    .await
                            })
                            .await;
                        let _ = reply.send(res);
                    }
                    Command::Shutdown | Command::Ping(_) => {
                        unreachable!("handled by the receive loop")
                    }
                }
            });
        }

        // Every handle is gone or `shutdown` was called. Unfinished command tasks are dropped
        // with the `LocalSet` below, which drops their replies (read as `Poisoned`).
        drive.abort();
        engine.shutdown().await;
    });
    // Dropping the LocalSet drops any unfinished tasks (and their engine references)
    // before the tokio runtime goes away.
    drop(local);
}

/// The actor's poisoned state.
struct Poison {
    /// Shared with the engine's CPU watchdog, which sets it (with a CPU cause) when it trips.
    trip: Arc<Tripwire>,
    /// Whether a command has already reported the limit error that poisoned the actor.
    reported: Cell<bool>,
}

impl Poison {
    fn is_set(&self) -> bool {
        self.trip.is_set()
    }

    fn set(&self) {
        self.trip.set();
    }

    /// Poisons the actor for limit error `e`: the first command to report a limit gets `e`,
    /// any later one `Poisoned`.
    fn report(&self, e: RuntimeError) -> RuntimeError {
        if e == RuntimeError::HeapExhausted {
            self.trip.trip_heap();
        }
        self.set();
        if self.reported.replace(true) {
            RuntimeError::Poisoned
        } else {
            e
        }
    }

    /// The error for a command that finds the actor poisoned: `CpuBudgetExceeded` or
    /// `HeapExhausted` for the first command to observe a CPU trip, or a job that ran out of
    /// memory, nobody has reported yet (one detected outside any command's result, e.g. in a
    /// timer callback or at a slice start), `Poisoned` otherwise.
    fn poisoned_error(&self) -> RuntimeError {
        if self.trip.cpu_cause() && !self.reported.replace(true) {
            RuntimeError::CpuBudgetExceeded
        } else if self.trip.oom_in_job() && !self.reported.replace(true) {
            RuntimeError::HeapExhausted
        } else {
            RuntimeError::Poisoned
        }
    }

    /// Runs `op` unless the actor is poisoned (or the heap is already at its cap), and poisons
    /// it when `op` hits a limit or leaves the heap at its cap. The first command to see a
    /// limit error gets it (a CPU trip no command result carried is reported by
    /// [`Poison::poisoned_error`]); any other command finishing after the poisoning gets
    /// `Poisoned`.
    ///
    /// `op` is dropped as soon as the actor is poisoned: JS killed by an uncatchable error
    /// inside a promise job never settles the promise `op` awaits.
    async fn guard<T>(
        &self,
        engine: &Engine,
        op: impl Future<Output = Result<T, RuntimeError>>,
    ) -> Result<T, RuntimeError> {
        // Created before the check, so a poisoning after it is never missed.
        let poisoned = self.trip.notified();
        if self.is_set() {
            return Err(self.poisoned_error());
        }
        if engine.heap_at_cap().await {
            self.trip.trip_heap();
            return Err(self.poisoned_error());
        }
        let res = tokio::select! {
            biased;
            res = op => res,
            () = poisoned => return Err(self.poisoned_error()),
        };
        // Recorded before any await, so the command that hit the limit is the one to report it.
        if let Err(e @ (RuntimeError::HeapExhausted | RuntimeError::CpuBudgetExceeded)) = res {
            return Err(self.report(e));
        }
        if engine.heap_at_cap().await {
            return Err(self.report(RuntimeError::HeapExhausted));
        }
        if self.is_set() {
            return Err(self.poisoned_error());
        }
        res
    }
}

/// Poisons the actor if a command task, or the drive task, unwinds: the engine may be left
/// inconsistent.
struct PoisonOnPanic(Arc<Tripwire>);

impl Drop for PoisonOnPanic {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.set();
        }
    }
}
