//! The runtime actor: a dedicated OS thread owning a current-thread tokio runtime, a
//! `LocalSet` and the QuickJS [`Engine`]. Commands arrive over an mpsc channel and each one
//! runs as its own local task, so several calls can be in flight at once.
//!
//! Once a command fails with `HeapExhausted` or `CpuBudgetExceeded`, or a command task panics,
//! the actor is poisoned: every later command, and every call still in flight, returns
//! [`RuntimeError::Poisoned`]. Callers must spawn a new runtime. A dead actor thread reads as
//! `Poisoned` too.

use std::collections::HashMap;
use std::future::Future;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::sync::{mpsc, oneshot};
use tokio::task::LocalSet;

use super::quickjs::Engine;
use super::{HostFn, RuntimeError, RuntimeLimits};

type Reply<T> = oneshot::Sender<Result<T, RuntimeError>>;

enum Command {
    Load {
        name: String,
        source: String,
        reply: Reply<()>,
    },
    Call {
        module: String,
        export: String,
        args_json: String,
        reply: Reply<String>,
    },
}

/// Handle to a runtime actor. Cloning shares the actor; it stops when every handle is dropped.
#[derive(Clone)]
pub struct RuntimeHandle {
    tx: mpsc::UnboundedSender<Command>,
    limits: RuntimeLimits,
}

impl RuntimeHandle {
    /// Starts the actor thread and waits until the runtime and host functions are set up.
    pub fn spawn(
        limits: RuntimeLimits,
        host: HashMap<String, HostFn>,
    ) -> Result<Self, RuntimeError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let (init_tx, init_rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("pidroid-js".into())
            .spawn(move || actor_main(limits, host, rx, init_tx))
            .map_err(|e| RuntimeError::Js(format!("failed to start runtime thread: {e}")))?;
        init_rx.recv().map_err(|_| RuntimeError::Poisoned)??;
        Ok(Self { tx, limits })
    }

    /// The limits this runtime was spawned with.
    pub fn limits(&self) -> RuntimeLimits {
        self.limits
    }

    /// Declares and evaluates an ES module (awaiting top-level await) under `name`.
    pub async fn load_module(&self, name: &str, source: String) -> Result<(), RuntimeError> {
        self.request(|reply| Command::Load {
            name: name.to_string(),
            source,
            reply,
        })
        .await
    }

    /// Calls export `export` of module `module`. `args_json` is a boundary-encoded JSON array,
    /// spread as arguments; the (awaited) return value comes back boundary-encoded.
    pub async fn call(
        &self,
        module: &str,
        export: &str,
        args_json: String,
    ) -> Result<String, RuntimeError> {
        self.request(|reply| Command::Call {
            module: module.to_string(),
            export: export.to_string(),
            args_json,
            reply,
        })
        .await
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

fn actor_main(
    limits: RuntimeLimits,
    host: HashMap<String, HostFn>,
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
        let poisoned = Arc::new(AtomicBool::new(false));
        let engine = match Engine::new(limits, host, poisoned.clone()).await {
            Ok(engine) => Rc::new(engine),
            Err(e) => {
                let _ = init_tx.send(Err(e));
                return;
            }
        };
        let _ = init_tx.send(Ok(()));

        // Keeps host futures (and, from Task 4, timers) progressing while no call is running.
        let drive = tokio::task::spawn_local(engine.drive());

        while let Some(cmd) = rx.recv().await {
            let engine = engine.clone();
            let poisoned = poisoned.clone();
            tokio::task::spawn_local(async move {
                let _guard = PoisonOnPanic(poisoned.clone());
                match cmd {
                    Command::Load {
                        name,
                        source,
                        reply,
                    } => {
                        let res = guarded(&poisoned, engine.load_module(name, source)).await;
                        let _ = reply.send(res);
                    }
                    Command::Call {
                        module,
                        export,
                        args_json,
                        reply,
                    } => {
                        let res =
                            guarded(&poisoned, engine.call(&module, &export, args_json)).await;
                        let _ = reply.send(res);
                    }
                }
            });
        }

        // Every handle is gone, so nobody awaits outstanding replies.
        drive.abort();
        engine.shutdown().await;
    });
    // Dropping the LocalSet drops any unfinished tasks (and their engine references)
    // before the tokio runtime goes away.
    drop(local);
}

/// Runs `op` unless the actor is poisoned, and poisons it when `op` hits a runtime limit.
/// A command that finishes after the actor was poisoned (while it was in flight) reports
/// `Poisoned`, whatever it returned.
async fn guarded<T>(
    poisoned: &AtomicBool,
    op: impl Future<Output = Result<T, RuntimeError>>,
) -> Result<T, RuntimeError> {
    if poisoned.load(Ordering::Relaxed) {
        return Err(RuntimeError::Poisoned);
    }
    let res = op.await;
    if poisoned.load(Ordering::Relaxed) {
        return Err(RuntimeError::Poisoned);
    }
    if matches!(
        res,
        Err(RuntimeError::HeapExhausted | RuntimeError::CpuBudgetExceeded)
    ) {
        poisoned.store(true, Ordering::Relaxed);
    }
    res
}

/// Poisons the actor if a command task unwinds: the engine may be left inconsistent.
struct PoisonOnPanic(Arc<AtomicBool>);

impl Drop for PoisonOnPanic {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.store(true, Ordering::Relaxed);
        }
    }
}
