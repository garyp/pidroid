//! The JS runtime in a child process (Phase 4, W1 and W4). Part A: [`ProcessSandbox`] runs each
//! sandbox job (an extension's tests) in a fresh `pidroid-runtime` child, which the core kills at
//! the job's wall and on any breach. Part B: [`RemoteFactory`] runs the agent's runtime in one
//! (its own module doc). The pattern is codemode's ([`crate::codemode`]):
//!
//! - **desktop, the CLI and tests:** [`DesktopSpawner`], the `pidroid-runtime` binary of the
//!   `pidroid-runtime` crate, which never depends on this one;
//! - **Android:** a fresh isolated `RuntimeService` process per child (Task 7, `jni/bridge.rs`
//!   `AndroidRuntimeSpawner`), killed by unbinding it.
//!
//! Every frame from the child is untrusted: one over a cap, one that does not parse, one out of
//! protocol (an unknown or reused id, a frame the protocol does not allow at that point) and
//! the end of its output before `Done` kill the child and fail the job with
//! [`STOPPED_UNEXPECTEDLY`].

mod desktop;
mod remote;

use std::fs::File;
use std::sync::Arc;

use pidroid_runtime::runtime::{
    Message, ModuleCode, ModuleSource, SandboxError, SandboxJob, SandboxRuntime,
};
use pidroid_runtime::wire::{
    read_message, write_message, SandboxChild, SandboxCore, WireModule, WireSandboxError,
};

pub(crate) use desktop::{beside_current_exe, spawn_capped};
pub use desktop::{DesktopSpawner, RUNTIME_CHILD_EXE, RUNTIME_CHILD_MEMORY_BYTES};
pub(crate) use remote::NO_CHILD;
pub use remote::{
    remote_wall, RemoteFactory, RemoteRuntime, MAX_CANCELLED, MAX_HOST_BYTES, MAX_HOST_CALLS,
    MAX_QUEUED_BYTES, MAX_QUEUED_FRAMES, MIN_REMOTE_WALL,
};

/// Why a sandbox job failed when its child broke the protocol or died.
pub const STOPPED_UNEXPECTEDLY: &str = "the sandbox stopped unexpectedly";
/// Why a sandbox job with host functions is refused: a child process gets none.
pub const NO_HOST_FUNCTIONS: &str = "a sandbox job in a child process takes no host functions";

/// What a child process runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChildKind {
    /// One sandbox job ([`ProcessSandbox`]).
    Sandbox,
    /// The agent's runtime ([`RemoteFactory`]).
    Runtime,
}

/// Starts a fresh `pidroid-runtime` child.
pub trait RuntimeSpawner: Send + Sync {
    /// A new process, never one used before, with its two pipe ends. Blocking (Android binds a
    /// service).
    fn spawn(&self, kind: ChildKind) -> Result<ChildProcess, String>;
}

/// One child process (a runtime's or a codemode script's): the pipe the core writes frames to,
/// the one it reads frames from, and how to kill it.
pub struct ChildProcess {
    pub(crate) to_child: File,
    pub(crate) from_child: File,
    pub(crate) killer: Killer,
}

impl ChildProcess {
    /// A child reached through `to_child` and `from_child`; `kill` ends it for good and reaps
    /// it (desktop: SIGKILL and wait; Android: unbind). `pid` is the process id, when this
    /// process can see it.
    pub fn new(
        to_child: File,
        from_child: File,
        pid: Option<u32>,
        kill: impl FnOnce() + Send + 'static,
    ) -> Self {
        Self {
            to_child,
            from_child,
            killer: Killer {
                pid,
                kill: Some(Box::new(kill)),
            },
        }
    }

    pub fn pid(&self) -> Option<u32> {
        self.killer.pid
    }

    /// Closes the core's write end (the child exits at the end of its input), then kills it.
    pub fn kill(self) {
        let Self {
            to_child,
            from_child,
            mut killer,
        } = self;
        drop(to_child);
        killer.kill();
        drop(from_child);
    }
}

/// Kills a child once; dropping it kills it too.
pub(crate) struct Killer {
    pub(crate) pid: Option<u32>,
    kill: Option<Box<dyn FnOnce() + Send>>,
}

impl Killer {
    pub(crate) fn kill(&mut self) {
        if let Some(kill) = self.kill.take() {
            kill();
        }
    }
}

impl Drop for Killer {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The sandbox in a child process: each job in a fresh `pidroid-runtime sandbox` child that
/// holds no host function. The core answers the child's imports from [`SandboxJob::modules`]
/// and kills the child at [`SandboxLimits::wall`](pidroid_runtime::runtime::SandboxLimits)
/// (counted from the spawn, which it covers), on any breach, and once it has its result.
pub struct ProcessSandbox {
    spawner: Arc<dyn RuntimeSpawner>,
    /// Test-only: the last child's pid ([`ProcessSandbox::last_pid`]).
    #[cfg(feature = "test-hooks")]
    last_pid: std::sync::Mutex<Option<u32>>,
}

impl ProcessSandbox {
    pub fn new(spawner: Arc<dyn RuntimeSpawner>) -> Self {
        Self {
            spawner,
            #[cfg(feature = "test-hooks")]
            last_pid: std::sync::Mutex::new(None),
        }
    }

    /// Test-only: the pid of the last child this started, when the spawner sees it.
    #[cfg(feature = "test-hooks")]
    pub fn last_pid(&self) -> Option<u32> {
        *self.last_pid.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A breach or the child's death: [`STOPPED_UNEXPECTEDLY`].
fn stopped() -> SandboxError {
    SandboxError::Start(STOPPED_UNEXPECTEDLY.into())
}

/// `modules`'s answer for `load(name)` as the wire carries it. Bytecode is named by the module
/// it was asked for: the child admits only bytecode the core loaded into it under that name.
fn wire_module(modules: &dyn ModuleSource, name: &str) -> Result<WireModule, String> {
    let load = std::panic::AssertUnwindSafe(|| modules.load(name));
    match std::panic::catch_unwind(load)
        .unwrap_or_else(|_| Err("module source failed".to_string()))?
    {
        ModuleCode::Source(s) => Ok(WireModule::Source(s)),
        ModuleCode::Bytecode(_) => Ok(WireModule::Bytecode {
            name: name.to_string(),
        }),
    }
}

/// Drives one job's child on a blocking thread: sends the job, answers its requests, and
/// returns its outcome. Any breach is [`stopped`]; the caller kills the child either way.
fn drive(
    mut to: File,
    mut from: File,
    job: SandboxCore,
    bufs: Vec<Vec<u8>>,
    modules: Arc<dyn ModuleSource>,
) -> Result<Message, SandboxError> {
    write_message(&mut to, job, &bufs).map_err(|_| stopped())?;
    let mut last_id = 0u64;
    loop {
        let (frame, bufs) = read_message::<SandboxChild>(&mut from).map_err(|_| stopped())?;
        let reply = match frame {
            SandboxChild::Done { result } => {
                return match result {
                    Ok(json) => Ok(Message { json, bufs }),
                    Err(_) if !bufs.is_empty() => Err(stopped()),
                    Err(WireSandboxError::Limit) => Err(SandboxError::Limit),
                    Err(WireSandboxError::TimedOut(s)) => Err(SandboxError::TimedOut(s)),
                    Err(WireSandboxError::Js(e)) => Err(SandboxError::Js(e)),
                };
            }
            // A request carries no buffers, and its id is new: each one larger than the last.
            _ if !bufs.is_empty() => return Err(stopped()),
            SandboxChild::Resolve { id, .. } | SandboxChild::Load { id, .. } if id <= last_id => {
                return Err(stopped())
            }
            SandboxChild::Resolve { id, base, name } => {
                last_id = id;
                let resolve = std::panic::AssertUnwindSafe(|| modules.resolve(&base, &name));
                let result = std::panic::catch_unwind(resolve)
                    .unwrap_or_else(|_| Err("module source failed".to_string()));
                SandboxCore::Resolved { id, result }
            }
            SandboxChild::Load { id, name } => {
                last_id = id;
                SandboxCore::ModuleReply {
                    id,
                    result: wire_module(modules.as_ref(), &name),
                }
            }
        };
        // A module too large for a frame is refused, not sent.
        if let Err(e) = write_message(&mut to, reply.clone(), &[]) {
            if e.kind() != std::io::ErrorKind::InvalidInput {
                return Err(stopped());
            }
            let SandboxCore::ModuleReply { id, .. } = reply else {
                return Err(stopped());
            };
            let refused = SandboxCore::ModuleReply {
                id,
                result: Err(format!("the module is too large to send: {e}")),
            };
            write_message(&mut to, refused, &[]).map_err(|_| stopped())?;
        }
    }
}

#[async_trait::async_trait]
impl SandboxRuntime for ProcessSandbox {
    async fn run(&self, job: SandboxJob) -> Result<Message, SandboxError> {
        let SandboxJob {
            host,
            modules,
            bundle,
            module,
            export,
            args,
            limits,
        } = job;
        if !host.is_empty() {
            return Err(SandboxError::Start(NO_HOST_FUNCTIONS.into()));
        }
        // The wall covers the spawn too: Android's spawn binds a service, which may never
        // connect. A child its spawn hands back after the wall is dropped with the abandoned
        // task's output, which kills it ([`Killer`]'s drop).
        let deadline = tokio::time::Instant::now() + limits.wall;
        let timed_out = || SandboxError::TimedOut(limits.wall.as_secs());
        let spawner = self.spawner.clone();
        let spawning = tokio::task::spawn_blocking(move || spawner.spawn(ChildKind::Sandbox));
        let child = tokio::time::timeout_at(deadline, spawning)
            .await
            .map_err(|_| timed_out())?
            .map_err(|e| SandboxError::Start(e.to_string()))?
            .map_err(SandboxError::Start)?;
        #[cfg(feature = "test-hooks")]
        {
            *self.last_pid.lock().unwrap_or_else(|e| e.into_inner()) = child.pid();
        }
        let ChildProcess {
            to_child,
            from_child,
            mut killer,
        } = child;
        let ms = |d: std::time::Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
        let frame = SandboxCore::Job {
            module,
            export,
            args_json: args.json,
            arg_bufs: u32::try_from(args.bufs.len()).map_err(|_| stopped())?,
            bundle: bundle
                .as_ref()
                .map(|b| b.chunks.iter().map(|(n, _)| n.clone()).collect()),
            heap_bytes: limits.runtime.heap_bytes as u64,
            cpu_slice_ms: ms(limits.runtime.cpu_slice),
            trusted_load_ms: ms(limits.runtime.trusted_load_slice),
        };
        // The arguments' buffers, then the bundle's bytecode: the entry's and each chunk's.
        let mut bufs = args.bufs;
        if let Some(b) = &bundle {
            bufs.push(b.entry.clone());
            bufs.extend(b.chunks.iter().map(|(_, bytes)| bytes.clone()));
        }
        let driving =
            tokio::task::spawn_blocking(move || drive(to_child, from_child, frame, bufs, modules));
        let res = match tokio::time::timeout_at(deadline, driving).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(stopped()),
            Err(_) => Err(timed_out()),
        };
        // Done, a breach or the wall: the child is never reused. Killing it also ends a driver
        // still blocked on its pipes.
        killer.kill();
        res
    }
}
