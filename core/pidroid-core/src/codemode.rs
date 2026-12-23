//! Codemode (plan 2c). Every script's VM runs in a process of its own (owner answer 9), which
//! the core kills outright ([`CodemodeProcess`], Task 1b). QuickJS polls for interrupts only
//! between bytecode jumps and calls, so a C built-in such as `JSON.stringify` or `join` on a huge
//! array cannot be stopped from another thread (spike record P5), and a thread cannot be killed.
//! [`CodemodeHost`] (Task 2) serves upstream's `RemoteCodemodeSandbox` over those processes, as
//! four host functions.
//!
//! The pattern is the isolated converter's ([`crate::convert`]):
//! - **desktop, the CLI and tests:** [`ChildSpawner`], the `pidroid-codemode` binary of the
//!   `pidroid-codemode` crate, which never depends on this one;
//! - **Android:** the isolated `CodemodeService` (`android:isolatedProcess`, `:codemode`), one
//!   instance and so one process per script, reached through `HostBridge.codemodeSpawn` and
//!   `codemodeKill` (`jni/bridge.rs`).
//!
//! Unlike the converter, a child lives for one whole script and is never reused: the two pipes
//! carry [`wire`] frames both ways ([`CodemodeProcess`]). Every frame from the child is
//! untrusted: one over [`wire::MAX_FRAME_BYTES`], one that does not parse, one out of protocol
//! and one past a cap the child should have enforced (a message, call arguments per run, store
//! writes, output) kill the child and fail the run with `kind: "sandbox"`; nothing past a cap is
//! forwarded.

mod child;
#[cfg(feature = "test-hooks")]
pub mod probe;

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::runtime::{json_host_fn, HostFn, HostTable};
/// A script's child process: the runtime child's, re-used ([`crate::runtime_child`]).
pub use crate::runtime_child::ChildProcess;
use crate::runtime_child::Killer;

pub use child::{ChildSpawner, CHILD_EXE};
/// The frames and the VM's message types (the `pidroid-codemode` crate's, without its VM).
pub use pidroid_codemode::wire;

use wire::{
    compute_timeout_message, encode_frame, read_frame, ChildFrame, FrameError, HostFrame,
    StartFrame, VmCallTarget, VmLimits, VmMessage, VmOutputItem, VmReply, VmStart,
    CODEMODE_ADMISSION_WAIT, CODEMODE_FLUSH_CHARS, CODEMODE_FLUSH_ITEMS, CODEMODE_IMAGE_TYPES,
    MAX_CODEMODE_CALL_BYTES_PER_RUN, MAX_CODEMODE_FINGERPRINT_BYTES, MAX_CODEMODE_MESSAGE_BYTES,
    MAX_CODEMODE_RECORD_BYTES, MAX_CODEMODE_REPLY_BYTES, MAX_CODEMODE_WRITES_BYTES,
    MAX_FRAME_BYTES,
};

/// Most characters (UTF-16 code units, JavaScript's `length`) of `text()`, `image()` and
/// `console` output in one run (prelude L292–309).
pub const MAX_CODEMODE_OUTPUT_CHARS: usize = 16_777_216;
/// Most `text()`, `image()` and `console` calls in one run (prelude L292–309).
pub const MAX_CODEMODE_OUTPUT_ITEMS: usize = 100_000;

/// Longest name of a pending namespace's tool a script may call: no tool was declared under it
/// for the core to compare with.
const MAX_PENDING_TOOL_NAME_BYTES: usize = 256;

/// Why a run failed with `kind: "sandbox"` when its child died without the core killing it
/// twice, or once with no re-run possible, or when the re-run differed.
pub const STOPPED_UNEXPECTEDLY: &str = "the script's process stopped unexpectedly";

/// Starts a fresh child for one script.
pub trait CodemodeSpawner: Send + Sync {
    /// A new process, never one used before, with its two pipe ends. Blocking (Android binds a
    /// service).
    fn spawn(&self) -> Result<ChildProcess, String>;
}

/// What a run gives its caller, in order: the VM's messages, then one [`ProcessEvent::End`].
#[derive(Debug, Clone, PartialEq)]
pub enum ProcessEvent {
    /// A message of the VM that is not terminal (each one once, a re-run's repeats dropped).
    Message(VmMessage),
    /// The run is over and its child reaped; nothing follows.
    End(RunEnd),
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq)]
pub enum RunEnd {
    /// The VM's terminal message (`done` or `crash`) and the child's report: when `exhausted`,
    /// the run used up its interrupt budget, and the terminal message, whatever it is, is
    /// reported as the budget's timeout (`VmSession::exhausted`, `inline.js` L43–48).
    Finished {
        message: VmMessage,
        exhausted: bool,
        polls: u64,
    },
    /// The run used up its compute time and the child was killed: `kind: "timeout"` with
    /// `message` ([`wire::compute_timeout_message`]).
    Timeout { message: String },
    /// The child broke the protocol or a cap, died twice, or could not be re-run:
    /// `kind: "sandbox"` with `message`.
    Sandbox { message: String },
    /// [`CodemodeProcess::stop`] (or dropping the process) killed the child.
    Stopped,
}

enum WriteCmd {
    Frame(Arc<Vec<u8>>),
    /// A fresh child's write end (a re-run).
    Switch(File),
    /// Close the write end.
    Close,
}

/// One script's VM in a child process (module doc). Created by [`CodemodeProcess::start`];
/// dropping it stops the run.
///
/// - **Compute time.** The run's compute time is counted as the child counts it: from the start,
///   or from a delivered result, until the VM's next `idle` (a run is computing while it has
///   had fewer `idle`s than its start plus its results), summed over the run. Waits on tools or
///   cards are excluded. At the limit the child is killed and the run ends
///   [`RunEnd::Timeout`]. The VM sends `idle` only in deterministic mode (`vm.rs`), so a run
///   without [`wire::Deterministic`] (execute mode) counts its waits too: wall time from the
///   start. Durable runs are always deterministic.
/// - **An unexplained death** (the child's output ends without `exited` and the core did not
///   kill it: the low-memory killer, a crash) is re-run once in a fresh child: it gets the same
///   `start`, then the recorded results in order. Each message the fresh child sends is
///   compared with the one already received in its place and dropped when equal (deterministic
///   mode); the clock pauses until it has caught up. A difference, a second death, or a record
///   over [`MAX_CODEMODE_RECORD_BYTES`] fails the run with [`STOPPED_UNEXPECTEDLY`].
pub struct CodemodeProcess {
    inner: Arc<Inner>,
    events: Mutex<Receiver<ProcessEvent>>,
    notify: Arc<tokio::sync::Notify>,
    /// Set once [`ProcessEvent::End`] was handed out: nothing follows it.
    over: AtomicBool,
}

struct Inner {
    state: Mutex<State>,
    /// Woken on every change of the clock and at the end.
    changed: Condvar,
    spawner: Arc<dyn CodemodeSpawner>,
    compute_ms: u64,
    events: Sender<ProcessEvent>,
    notify: Arc<tokio::sync::Notify>,
    writer: Sender<WriteCmd>,
}

struct State {
    ended: bool,
    killer: Option<Killer>,
    // The compute clock.
    used: Duration,
    since: Option<Instant>,
    /// The start plus the delivered results, less the `idle`s received.
    outstanding: u64,
    // What a re-run needs.
    start: Arc<Vec<u8>>,
    replies: Vec<Arc<Vec<u8>>>,
    record_bytes: usize,
    /// False once the record went over [`MAX_CODEMODE_RECORD_BYTES`] (and was dropped).
    recorded: bool,
    respawned: bool,
    /// A hash of every message received so far, in order (the held terminal one included).
    seen: Vec<[u8; 32]>,
    /// Messages the current child has sent: below `seen.len()`, it is replaying.
    child_index: usize,
    calls: HashSet<u32>,
    /// The terminal message, held until `exited`.
    terminal: Option<VmMessage>,
    // The caps the child enforces, counted again here: the child is not trusted.
    call_bytes: usize,
    output_chars: usize,
    output_items: usize,
    /// The start's tool and global names: the only names a call may carry, besides a tool of
    /// a pending namespace.
    tool_names: HashSet<String>,
    global_names: HashSet<String>,
    /// The start's pending namespaces: a tool call may also name `<namespace>__<tool>`.
    pending_namespaces: Vec<String>,
    /// Run once the run has ended and its child is reaped ([`CodemodeProcess::on_end`]).
    on_end: Option<Box<dyn FnOnce() + Send>>,
}

impl State {
    fn catching_up(&self) -> bool {
        self.child_index < self.seen.len()
    }

    /// Starts or stops the clock to match the run's state.
    fn retime(&mut self) {
        // Paused while a fresh child is started (no killer) and while it catches up.
        let computing =
            !self.ended && self.killer.is_some() && !self.catching_up() && self.outstanding > 0;
        match (computing, self.since) {
            (true, None) => self.since = Some(Instant::now()),
            (false, Some(since)) => {
                self.used += since.elapsed();
                self.since = None;
            }
            _ => {}
        }
    }

    fn compute_used(&self) -> Duration {
        self.used + self.since.map_or(Duration::ZERO, |s| s.elapsed())
    }
}

/// Why a message from the child ends the run.
enum Refused {
    /// Out of protocol, or past a cap.
    Breach(String),
    /// A re-run's message differs from the one received in its place.
    Diverged,
}

/// `Err` when `text` is longer than `cap` bytes.
fn within(what: &str, text: Option<&String>, cap: usize) -> Result<(), Refused> {
    match text.map_or(0, String::len) {
        n if n > cap => Err(Refused::Breach(format!(
            "its {what} is {n} bytes, more than the limit of {cap}"
        ))),
        _ => Ok(()),
    }
}

impl State {
    /// Checks again the caps the child enforces on `message` (`vm.rs` `bridge`, prelude
    /// L292–309), and counts it toward the run's. The child is not trusted: a breach kills it.
    fn check_caps(&mut self, message: &VmMessage) -> Result<(), Refused> {
        match message {
            VmMessage::Call {
                target, name, args, ..
            } => {
                let names = match target {
                    VmCallTarget::Tool => &self.tool_names,
                    VmCallTarget::Global => &self.global_names,
                };
                let pending = *target == VmCallTarget::Tool
                    && name.len() <= MAX_PENDING_TOOL_NAME_BYTES
                    && self.pending_namespaces.iter().any(|namespace| {
                        name.strip_prefix(namespace.as_str())
                            .is_some_and(|rest| rest.starts_with("__"))
                    });
                if !names.contains(name) && !pending {
                    // Not echoed: the name may be huge.
                    return Err(Refused::Breach(format!(
                        "a call to a {target:?} the script was not given ({} bytes)",
                        name.len()
                    )));
                }
                within(
                    "call's arguments",
                    args.as_ref(),
                    MAX_CODEMODE_MESSAGE_BYTES,
                )?;
                self.call_bytes += args.as_ref().map_or(0, String::len);
                if self.call_bytes > MAX_CODEMODE_CALL_BYTES_PER_RUN {
                    return Err(Refused::Breach(format!(
                        "its calls' arguments total more than {MAX_CODEMODE_CALL_BYTES_PER_RUN} bytes"
                    )));
                }
            }
            VmMessage::Done {
                value,
                writes,
                error,
                ..
            } => {
                within("return value", value.as_ref(), MAX_CODEMODE_MESSAGE_BYTES)?;
                within("error", error.as_ref(), MAX_CODEMODE_MESSAGE_BYTES)?;
                within("store writes", writes.as_ref(), MAX_CODEMODE_WRITES_BYTES)?;
            }
            VmMessage::Output { item } => {
                let data = match item {
                    VmOutputItem::Text { text, .. } => text,
                    VmOutputItem::Image { data, mime_type } => {
                        // The prelude sends only the types it detected (`IMAGE_SIGNATURES`).
                        if !CODEMODE_IMAGE_TYPES.contains(&mime_type.as_str()) {
                            return Err(Refused::Breach(format!(
                                "an image whose type is not one of {CODEMODE_IMAGE_TYPES:?} ({} bytes)",
                                mime_type.len()
                            )));
                        }
                        data
                    }
                };
                self.output_chars += data.encode_utf16().count();
                self.output_items += 1;
                if self.output_chars > MAX_CODEMODE_OUTPUT_CHARS
                    || self.output_items > MAX_CODEMODE_OUTPUT_ITEMS
                {
                    return Err(Refused::Breach(format!(
                        "its output is more than {MAX_CODEMODE_OUTPUT_CHARS} characters or {MAX_CODEMODE_OUTPUT_ITEMS} items"
                    )));
                }
            }
            // Each comes once at most (`started` first, a crash last); the child truncates its
            // crash texts to the message cap, and the VM's fingerprint is about 200 bytes.
            VmMessage::Crash { message } => {
                within("crash message", Some(message), MAX_CODEMODE_MESSAGE_BYTES)?;
            }
            VmMessage::Started { fingerprint } => {
                within(
                    "fingerprint",
                    Some(fingerprint),
                    MAX_CODEMODE_FINGERPRINT_BYTES,
                )?;
            }
            VmMessage::Idle { .. } => {}
        }
        Ok(())
    }
}

fn digest(message: &VmMessage) -> [u8; 32] {
    let json = serde_json::to_vec(message).expect("messages always serialize");
    Sha256::digest(&json).into()
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn emit(&self, event: ProcessEvent) {
        let _ = self.events.send(event);
        self.notify.notify_one();
    }

    /// Ends the run once: closes the write end, kills and reaps the child, then emits `end`.
    fn finish(&self, st: &mut State, end: RunEnd) {
        if st.ended {
            return;
        }
        st.ended = true;
        st.retime();
        let _ = self.writer.send(WriteCmd::Close);
        if let Some(mut killer) = st.killer.take() {
            killer.kill();
        }
        if let Some(on_end) = st.on_end.take() {
            on_end();
        }
        self.emit(ProcessEvent::End(end));
        self.changed.notify_all();
    }

    fn breach(&self, st: &mut State, why: impl std::fmt::Display) {
        self.finish(
            st,
            RunEnd::Sandbox {
                message: format!("the script's process broke the protocol: {why}"),
            },
        );
    }

    /// A message from the child: compared and dropped while it replays, checked and forwarded
    /// (or, when terminal, held until `exited`) otherwise. `Err` is a breach.
    fn on_message(&self, st: &mut State, message: VmMessage) -> Result<(), Refused> {
        let hash = digest(&message);
        if st.catching_up() {
            if st.seen[st.child_index] != hash {
                return Err(Refused::Diverged);
            }
            st.child_index += 1;
            st.retime();
            self.changed.notify_all();
            return Ok(());
        }
        if st.terminal.is_some() {
            return Err(Refused::Breach("a message after the run's last".into()));
        }
        // Before it is recorded or forwarded: nothing past a cap reaches the caller.
        st.check_caps(&message)?;
        let terminal = match &message {
            VmMessage::Started { .. } if !st.seen.is_empty() => {
                return Err(Refused::Breach("`started` after another message".into()));
            }
            VmMessage::Call { id, .. } if !st.calls.insert(*id) => {
                return Err(Refused::Breach(format!("call {id} twice")));
            }
            VmMessage::Idle { .. } if st.outstanding == 0 => {
                return Err(Refused::Breach("`idle` while not computing".into()));
            }
            VmMessage::Idle { .. } => {
                st.outstanding -= 1;
                false
            }
            VmMessage::Done { .. } | VmMessage::Crash { .. } => true,
            _ => false,
        };
        st.seen.push(hash);
        st.child_index += 1;
        if terminal {
            st.terminal = Some(message);
            // The run computes no more.
            st.outstanding = 0;
        } else {
            self.emit(ProcessEvent::Message(message));
        }
        st.retime();
        self.changed.notify_all();
        Ok(())
    }

    /// The current child's output ended without `exited`, and the core did not kill it.
    /// Returns the fresh child's output when the run goes on in one.
    fn on_death(&self, mut st: MutexGuard<'_, State>) -> Option<File> {
        if st.compute_used() >= Duration::from_millis(self.compute_ms) {
            // The child's own watchdog, past the limit this clock had not acted on yet.
            let message = compute_timeout_message(self.compute_ms);
            self.finish(&mut st, RunEnd::Timeout { message });
            return None;
        }
        if st.respawned || !st.recorded {
            self.finish(
                &mut st,
                RunEnd::Sandbox {
                    message: STOPPED_UNEXPECTEDLY.into(),
                },
            );
            return None;
        }
        st.respawned = true;
        if let Some(mut dead) = st.killer.take() {
            // Reaps it.
            dead.kill();
        }
        st.child_index = 0;
        // Stops the clock until the fresh child is up (no killer).
        st.retime();
        // The fresh child's watchdog counts the replay, which the clock here does not: its
        // limit is the run's plus the compute already used, so the clock here stays the first
        // to act and the run still ends as a timeout (`computeMs + used`, not minus).
        let used_ms = u64::try_from(st.used.as_millis()).unwrap_or(u64::MAX);
        let start = st.start.clone();
        drop(st);
        let restart = restart_frame(&start, self.compute_ms.saturating_add(used_ms));
        let fresh = self.spawner.spawn();
        let mut st = self.lock();
        if st.ended {
            // Stopped meanwhile; dropping the child kills it.
            return None;
        }
        let (Ok(fresh), Some(restart)) = (fresh, restart) else {
            self.finish(
                &mut st,
                RunEnd::Sandbox {
                    message: STOPPED_UNEXPECTEDLY.into(),
                },
            );
            return None;
        };
        let ChildProcess {
            to_child,
            from_child,
            killer,
        } = fresh;
        st.killer = Some(killer);
        // Under the lock, so a result delivered meanwhile goes after the recorded ones.
        let _ = self.writer.send(WriteCmd::Switch(to_child));
        let _ = self.writer.send(WriteCmd::Frame(Arc::new(restart)));
        for reply in &st.replies {
            let _ = self.writer.send(WriteCmd::Frame(reply.clone()));
        }
        st.retime();
        self.changed.notify_all();
        Some(from_child)
    }

    /// Reads the child's frames until the run ends.
    fn read_loop(&self, mut from: File) {
        loop {
            let frame = read_frame::<ChildFrame>(&mut from);
            let mut st = self.lock();
            if st.ended {
                return;
            }
            match frame {
                Ok(Some(ChildFrame::Msg(message))) => match self.on_message(&mut st, message) {
                    Ok(()) => {}
                    Err(Refused::Breach(why)) => return self.breach(&mut st, why),
                    Err(Refused::Diverged) => {
                        return self.finish(
                            &mut st,
                            RunEnd::Sandbox {
                                message: STOPPED_UNEXPECTEDLY.into(),
                            },
                        )
                    }
                },
                Ok(Some(ChildFrame::Exited { exhausted, polls })) => {
                    if st.catching_up() {
                        return self.finish(
                            &mut st,
                            RunEnd::Sandbox {
                                message: STOPPED_UNEXPECTEDLY.into(),
                            },
                        );
                    }
                    let Some(message) = st.terminal.take() else {
                        return self.breach(&mut st, "`exited` before the run's last message");
                    };
                    return self.finish(
                        &mut st,
                        RunEnd::Finished {
                            message,
                            exhausted,
                            polls,
                        },
                    );
                }
                Ok(None) | Err(FrameError::Io(_)) => match self.on_death(st) {
                    Some(fresh) => from = fresh,
                    None => return,
                },
                Err(e @ (FrameError::TooLarge(_) | FrameError::Bad(_))) => {
                    return self.breach(&mut st, e)
                }
            }
        }
    }

    /// Kills the child once the run's compute time passes the limit.
    fn clock_loop(&self) {
        let limit = Duration::from_millis(self.compute_ms);
        let mut st = self.lock();
        loop {
            if st.ended {
                return;
            }
            st = match st.since {
                Some(_) => {
                    let used = st.compute_used();
                    if used >= limit {
                        let message = compute_timeout_message(self.compute_ms);
                        return self.finish(&mut st, RunEnd::Timeout { message });
                    }
                    self.changed
                        .wait_timeout(st, limit - used)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
                None => self.changed.wait(st).unwrap_or_else(|e| e.into_inner()),
            };
        }
    }
}

/// The start frame `start` with a compute limit of `compute_ms`; `None` if it no longer fits a
/// frame.
fn restart_frame(start: &[u8], compute_ms: u64) -> Option<Vec<u8>> {
    let mut frame: HostFrame = serde_json::from_slice(start.get(4..)?).ok()?;
    if let HostFrame::Start(s) = &mut frame {
        s.compute_ms = compute_ms;
    }
    encode_frame(&frame).ok()
}

/// Writes frames to the current child until the run ends. A failed write is left to the reader,
/// which sees the child's death.
fn write_loop(rx: Receiver<WriteCmd>, mut to: Option<File>) {
    for cmd in rx {
        match cmd {
            WriteCmd::Frame(bytes) => {
                if let Some(file) = to.as_mut() {
                    if file.write_all(&bytes).is_err() {
                        to = None;
                    }
                }
            }
            WriteCmd::Switch(file) => to = Some(file),
            WriteCmd::Close => to = None,
        }
    }
}

fn thread(name: &str, f: impl FnOnce() + Send + 'static) -> Result<(), String> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(f)
        .map(drop)
        .map_err(|e| format!("cannot start the {name} thread: {e}"))
}

impl CodemodeProcess {
    /// Starts `start` in a fresh child from `spawner`, under `limits` and a compute time of
    /// `compute_ms` ([`wire::CODEMODE_COMPUTE_MS`] in production). Blocking (the spawn).
    pub fn start(
        spawner: Arc<dyn CodemodeSpawner>,
        start: VmStart,
        limits: VmLimits,
        compute_ms: u64,
    ) -> Result<Self, String> {
        let tool_names = start.tools.iter().map(|t| t.name.clone()).collect();
        let global_names = start.globals.iter().map(|g| g.name.clone()).collect();
        let pending_namespaces = start.pending_namespaces.clone();
        let frame = encode_frame(&HostFrame::Start(StartFrame {
            start,
            limits,
            compute_ms,
        }))
        .map_err(|n| {
            format!("the script's start is {n} bytes, more than the limit of {MAX_FRAME_BYTES}")
        })?;
        let child = spawner.spawn()?;
        let ChildProcess {
            to_child,
            from_child,
            killer,
        } = child;
        let (events_tx, events_rx) = channel();
        let (writer_tx, writer_rx) = channel();
        let notify = Arc::new(tokio::sync::Notify::new());
        let start = Arc::new(frame);
        let inner = Arc::new(Inner {
            state: Mutex::new(State {
                ended: false,
                killer: Some(killer),
                used: Duration::ZERO,
                since: None,
                outstanding: 1,
                record_bytes: start.len(),
                start: start.clone(),
                replies: Vec::new(),
                recorded: start.len() <= MAX_CODEMODE_RECORD_BYTES,
                respawned: false,
                seen: Vec::new(),
                child_index: 0,
                calls: HashSet::new(),
                terminal: None,
                call_bytes: 0,
                output_chars: 0,
                output_items: 0,
                tool_names,
                global_names,
                pending_namespaces,
                on_end: None,
            }),
            changed: Condvar::new(),
            spawner,
            compute_ms,
            events: events_tx,
            notify: notify.clone(),
            writer: writer_tx,
        });
        let _ = inner.writer.send(WriteCmd::Frame(start));
        let fail = |e: String| {
            let mut st = inner.lock();
            st.ended = true;
            if let Some(mut killer) = st.killer.take() {
                killer.kill();
            }
            e
        };
        thread("codemode-write", move || {
            write_loop(writer_rx, Some(to_child))
        })
        .map_err(fail)?;
        let reading = inner.clone();
        thread("codemode-read", move || reading.read_loop(from_child)).map_err(fail)?;
        let clocking = inner.clone();
        thread("codemode-clock", move || clocking.clock_loop()).map_err(fail)?;
        {
            let mut st = inner.lock();
            st.retime();
            inner.changed.notify_all();
        }
        Ok(Self {
            inner,
            events: Mutex::new(events_rx),
            notify,
            over: AtomicBool::new(false),
        })
    }

    /// Hands the VM a result. Recorded for a re-run. A result too large for a frame ends the
    /// run ([`RunEnd::Sandbox`]); after the end it is ignored.
    pub fn deliver(&self, reply: VmReply) {
        let inner = &self.inner;
        let frame = encode_frame(&HostFrame::Reply(reply));
        let mut st = inner.lock();
        if st.ended {
            return;
        }
        let frame = match frame {
            Ok(frame) => Arc::new(frame),
            Err(n) => {
                let message =
                    format!("a result of {n} bytes is more than the limit of {MAX_FRAME_BYTES}");
                return inner.finish(&mut st, RunEnd::Sandbox { message });
            }
        };
        st.outstanding += 1;
        if st.recorded {
            st.record_bytes += frame.len();
            if st.record_bytes > MAX_CODEMODE_RECORD_BYTES {
                st.recorded = false;
                st.replies = Vec::new();
            } else {
                st.replies.push(frame.clone());
            }
        }
        let _ = inner.writer.send(WriteCmd::Frame(frame));
        st.retime();
        inner.changed.notify_all();
    }

    /// Stops the run: sends `stop`, then kills and reaps the child; the run ends
    /// [`RunEnd::Stopped`]. Nothing happens once it has ended.
    pub fn stop(&self) {
        self.halt();
    }

    /// [`CodemodeProcess::stop`]: true when the run was still going (and so ends
    /// [`RunEnd::Stopped`]), false when it had already ended.
    fn halt(&self) -> bool {
        let inner = &self.inner;
        let mut st = inner.lock();
        if st.ended {
            return false;
        }
        if let Ok(stop) = encode_frame(&HostFrame::Stop {}) {
            let _ = inner.writer.send(WriteCmd::Frame(Arc::new(stop)));
        }
        inner.finish(&mut st, RunEnd::Stopped);
        true
    }

    /// Runs `f` once, when the run has ended and its child has been reaped (before its
    /// [`ProcessEvent::End`] is handed out, whether or not anyone takes it); at once if it
    /// already has. A second call replaces the first's `f`.
    pub fn on_end(&self, f: impl FnOnce() + Send + 'static) {
        let mut st = self.inner.lock();
        if st.ended {
            drop(st);
            f();
        } else {
            st.on_end = Some(Box::new(f));
        }
    }

    /// The current child's process id, when the spawner knows it (desktop); `None` after the
    /// end and while a fresh child is being started.
    pub fn pid(&self) -> Option<u32> {
        self.inner.lock().killer.as_ref().and_then(|k| k.pid)
    }

    fn taken(&self, event: ProcessEvent) -> ProcessEvent {
        if matches!(event, ProcessEvent::End(_)) {
            self.over.store(true, Ordering::Relaxed);
        }
        event
    }

    /// The next event if one is waiting.
    pub fn try_next(&self) -> Option<ProcessEvent> {
        let events = self.events.lock().unwrap_or_else(|e| e.into_inner());
        events.try_recv().ok().map(|e| self.taken(e))
    }

    /// The next event, waiting up to `timeout` (blocking); `None` at once after the end.
    pub fn next_timeout(&self, timeout: Duration) -> Option<ProcessEvent> {
        if self.over.load(Ordering::Relaxed) {
            return None;
        }
        let events = self.events.lock().unwrap_or_else(|e| e.into_inner());
        events.recv_timeout(timeout).ok().map(|e| self.taken(e))
    }

    /// The next event; `None` once the run's [`ProcessEvent::End`] was taken.
    pub async fn next(&self) -> Option<ProcessEvent> {
        loop {
            if self.over.load(Ordering::Relaxed) {
                return None;
            }
            let notified = self.notify.notified();
            if let Some(event) = self.try_next() {
                return Some(event);
            }
            notified.await;
        }
    }
}

impl Drop for CodemodeProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

// ---- The remote: `CodemodeHost` and its host functions (plan 2c Task 2) ----

/// Why a run got no VM: every one of the host's `max_vms` was busy for
/// [`CODEMODE_ADMISSION_WAIT`] (plan 2c, "Caps and values").
pub fn admission_timeout_message(wait: Duration) -> String {
    format!(
        "No codemode worker became free within {} s. Every worker is held by another script, \
         often one waiting for the user to answer an approval card. Do not retry now: wait until \
         the user has answered, or ask the user to answer the pending approvals. You can still \
         call tools directly.",
        wait.as_secs()
    )
}

/// The failure a budget trip becomes, as `inline.js` L43–48 reports it.
pub fn budget_timeout_message(budget: u64) -> String {
    format!("Execution exceeded its interrupt budget of {budget}")
}

/// The remote side of upstream's `RemoteCodemodeSandbox` (pi-codemode 1.8.0
/// `dist/runtime/remote.js`): a port of `serveCodemodeRemote` (L12–98) over
/// [`CodemodeProcess`], reached by the agent bundle's `CodemodeRemote` adapter
/// (`runtime-js/src/codemode-remote.ts`) through four host functions:
///
/// - **`codemode_execute({ request, ticket? })` → `{ run } | { cancelled: true }`.** `request` is upstream's
///   `CodemodeRemoteRequest`. The run waits up to [`CODEMODE_ADMISSION_WAIT`] for one of
///   `max_vms` slots, caps its interrupt budget and heap at the host's limits as `serveCodemodeRemote`
///   L13–21 does, and starts a [`CodemodeProcess`]. A run that gets no slot, or whose child does not
///   start, reports `failure` kind `sandbox`, as upstream's failed launch does (L96).
/// - **`codemode_next({ run })` → `{ batch, messages } | { end: true }`.** The next batch of
///   upstream `CodemodeRemoteMessage`s, cut as `remote.js` L59–83 cuts the `exchange` calls: outputs
///   and `started` are buffered and go with the next `call` or `idle`, or alone at
///   [`CODEMODE_FLUSH_ITEMS`] items or [`CODEMODE_FLUSH_CHARS`] characters; the terminal message goes
///   with what is buffered. A budget trip ([`RunEnd::Finished`] with `exhausted`, `inline.js` L43–48)
///   and the compute limit become `failure` kind `timeout`; a broken, dead or refused child becomes
///   `failure` kind `sandbox`, as a rejected RPC does upstream (`remote.d.ts` L38–39). A stopped run
///   ends with no terminal message, as `end(undefined)` does (L36–46). After the last batch, `end`.
/// - **`codemode_reply({ run, batch, reply })` → `{}`.** The client's `CodemodeRemoteReply` to that
///   batch: `null` is ignored (L48); a `result` goes to the VM; `stop` kills the child at once.
///   Upstream stops a remote VM only at its next exchange (`remote.d.ts` L31–36); the kill is
///   PiDroid's stricter version. A reply that does not parse, is over
///   [`MAX_CODEMODE_REPLY_BYTES`], or answers no call waiting in its batch stops the run with
///   `failure` kind `sandbox`. Replies are applied in the order the host functions are called.
/// - **`codemode_stop({ run })` → `{ stopped }`.** Kills the run's child at once, whatever it is
///   doing, and ends the run as a `stop` reply does; `stopped` is false when the run had already
///   ended. **`codemode_stop({ ticket })`** cancels an execution still waiting for a slot, named by
///   the `ticket` its `codemode_execute` carried: that call then returns `{ cancelled: true }`, with
///   no slot taken and no child started; `stopped` is false once the admission has ended. The bundle calls it when the execution's abort signal fires (the tool call's Stop),
///   because a script that computes without calling a tool has no pending exchange for upstream's
///   `stop` reply to reach (Task 2 review M1). Not upstream protocol: `CodemodeRemote.execute`
///   gets no signal (`remote.d.ts` L67–69).
///
/// A run's slot is released when its child has been reaped, whether or not its end was read. An
/// unknown run is refused (`BadHandle`), which rejects the adapter's `execute` and so fails the
/// execution as `kind: "sandbox"` (`remote.js` L142–145). Run ids are this host's own, and each
/// runtime has its own host, so a runtime can name only its own runs. Dropping the host (with the
/// runtime that holds its host functions) stops every run.
pub struct CodemodeHost {
    slots: Arc<tokio::sync::Semaphore>,
    limits: VmLimits,
    compute_ms: u64,
    spawner: Arc<dyn CodemodeSpawner>,
    admission_wait: Duration,
    runs: Mutex<HashMap<u64, Arc<Run>>>,
    last_run: AtomicU64,
    /// Admissions still waiting for a slot, by ticket: sending cancels one.
    queued: Mutex<HashMap<u64, tokio::sync::oneshot::Sender<()>>>,
}

/// `CodemodeRemoteRequest` (`remote.d.ts` L45–49).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteRequest {
    data: VmStart,
    #[serde(default)]
    interrupt_budget: Option<f64>,
}

#[derive(Deserialize)]
struct ExecuteArgs {
    request: RemoteRequest,
    /// The bundle's number for this admission, which `codemode_stop({ ticket })` cancels while
    /// the run waits for a slot.
    #[serde(default)]
    ticket: Option<u64>,
}

#[derive(Deserialize)]
struct NextArgs {
    run: u64,
}

/// Exactly one of `run` (a started run) and `ticket` (an admission still waiting for a slot).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StopArgs {
    #[serde(default)]
    run: Option<u64>,
    #[serde(default)]
    ticket: Option<u64>,
}

#[derive(Deserialize)]
struct ReplyArgs {
    run: u64,
    batch: u64,
    reply: Value,
}

/// `codemode_execute`'s arguments, its ticket registered.
struct Admission {
    request: RemoteRequest,
    cancel: Option<(u64, tokio::sync::oneshot::Receiver<()>)>,
}

/// One execution on the remote.
struct Run {
    /// `None` when the run got no slot or its child did not start (`control.failed` says why).
    process: Option<CodemodeProcess>,
    /// The run's interrupt budget, after the host's cap.
    budget: u64,
    /// Deterministic mode: the VM's first message must be `started`.
    deterministic: bool,
    control: Mutex<Control>,
    reader: tokio::sync::Mutex<Reader>,
}

#[derive(Default)]
struct Control {
    /// Why the host ended the run: reported as its `failure` kind `sandbox`.
    failed: Option<String>,
    /// The client said `stop`: nothing more is reported (`end(undefined)`).
    stopping: bool,
    /// Batches holding a call, by number, with the call's id: each takes one result.
    waiting: HashMap<u64, u32>,
}

#[derive(Default)]
struct Reader {
    buffered: Vec<Value>,
    /// Characters (UTF-16 code units) of the buffered outputs (`remote.js` L66).
    chars: usize,
    batches: u64,
    /// Whether a message of the VM was seen.
    seen: bool,
    /// The last batch, or the end, was handed out.
    over: bool,
}

fn failure(kind: &str, message: impl Into<String>) -> Value {
    json!({ "type": "failure", "error": { "kind": kind, "message": message.into() } })
}

fn end_value() -> Value {
    json!({ "end": true })
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

impl Run {
    fn without_process(why: String) -> Self {
        Self {
            process: None,
            budget: 0,
            deterministic: false,
            control: Mutex::new(Control {
                failed: Some(why),
                ..Control::default()
            }),
            reader: tokio::sync::Mutex::new(Reader::default()),
        }
    }

    fn control(&self) -> MutexGuard<'_, Control> {
        self.control.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ends the run as a `sandbox` failure with `why`, unless it has already ended or stopped:
    /// then its own end stands.
    fn fail(&self, why: String) {
        let Some(process) = &self.process else {
            return;
        };
        // Held across the stop: `next` reads `failed` only after the end, under this lock.
        let mut control = self.control();
        if control.failed.is_some() || control.stopping {
            return;
        }
        control.failed = Some(why);
        if !process.halt() {
            control.failed = None;
        }
    }

    /// The batch of everything buffered; `call` is the id of the call it carries.
    fn batch(&self, reader: &mut Reader, call: Option<u32>) -> Value {
        reader.batches += 1;
        let batch = reader.batches;
        if let Some(id) = call {
            self.control().waiting.insert(batch, id);
        }
        reader.chars = 0;
        let messages = std::mem::take(&mut reader.buffered);
        json!({ "batch": batch, "messages": messages })
    }

    /// The run's next batch, or its end (`remote.js` L59–83).
    async fn next(&self) -> Value {
        let mut reader = self.reader.lock().await;
        loop {
            if reader.over {
                return end_value();
            }
            let event = match &self.process {
                Some(process) => process.next().await,
                None => None,
            };
            let message = match event {
                Some(ProcessEvent::Message(message)) => message,
                Some(ProcessEvent::End(end)) => return self.last(&mut reader, Some(end)),
                None => return self.last(&mut reader, None),
            };
            if self.control().stopping {
                continue;
            }
            let first = !reader.seen;
            reader.seen = true;
            if first && self.deterministic && !matches!(message, VmMessage::Started { .. }) {
                // `vm.js` L262–268 posts the fingerprint before anything else in deterministic
                // mode; a host replaying the script compares it first.
                self.fail(
                    "the script's process broke the protocol: its first message is not `started`"
                        .into(),
                );
                continue;
            }
            let value = serde_json::to_value(&message).expect("messages always serialize");
            match &message {
                VmMessage::Output { item } => {
                    reader.chars += match item {
                        VmOutputItem::Text { text, .. } => utf16_len(text),
                        VmOutputItem::Image { data, .. } => utf16_len(data),
                    };
                    reader.buffered.push(value);
                    if reader.buffered.len() >= CODEMODE_FLUSH_ITEMS
                        || reader.chars >= CODEMODE_FLUSH_CHARS
                    {
                        return self.batch(&mut reader, None);
                    }
                }
                // Sent at once: a host replaying a script waits for it (`remote.js` L75–79).
                VmMessage::Call { id, .. } => {
                    reader.buffered.push(value);
                    return self.batch(&mut reader, Some(*id));
                }
                VmMessage::Idle { .. } => {
                    reader.buffered.push(value);
                    return self.batch(&mut reader, None);
                }
                // `started`; a terminal message comes only with the end ([`RunEnd::Finished`]).
                _ => reader.buffered.push(value),
            }
        }
    }

    /// The last batch, holding the run's terminal message, or `end` when it has none.
    fn last(&self, reader: &mut Reader, end: Option<RunEnd>) -> Value {
        reader.over = true;
        let failed = self.control().failed.take();
        let terminal = match (failed, end) {
            (Some(why), _) => Some(failure("sandbox", why)),
            (None, None | Some(RunEnd::Stopped)) => None,
            // Whatever the VM said last, a run past its budget was interrupted (`inline.js`
            // L42–48).
            (
                None,
                Some(RunEnd::Finished {
                    exhausted: true, ..
                }),
            ) => Some(failure("timeout", budget_timeout_message(self.budget))),
            (None, Some(RunEnd::Finished { message, .. })) => {
                Some(serde_json::to_value(&message).expect("messages always serialize"))
            }
            (None, Some(RunEnd::Timeout { message })) => Some(failure("timeout", message)),
            (None, Some(RunEnd::Sandbox { message })) => Some(failure("sandbox", message)),
        };
        match terminal {
            Some(terminal) => {
                reader.buffered.push(terminal);
                self.batch(reader, None)
            }
            None => end_value(),
        }
    }

    /// Kills the child now and ends the run with no message, unless it has already ended,
    /// stopped or failed: then its own end stands. Says whether this stopped it.
    fn stop(&self) -> bool {
        let Some(process) = &self.process else {
            return false;
        };
        let mut control = self.control();
        if control.failed.is_some() || control.stopping {
            return false;
        }
        control.stopping = process.halt();
        control.stopping
    }

    /// The client's reply to batch `batch` (`remote.js` L47–58).
    fn reply(&self, batch: u64, reply: Value) {
        let Some(process) = &self.process else {
            return;
        };
        if reply.is_null() {
            return;
        }
        let size = reply.to_string().len();
        if size > MAX_CODEMODE_REPLY_BYTES {
            return self.fail(format!(
                "the reply to batch {batch} is {size} bytes, more than the limit of {MAX_CODEMODE_REPLY_BYTES}"
            ));
        }
        match reply.get("type").and_then(Value::as_str) {
            Some("stop") => {
                self.stop();
                return;
            }
            Some("result") => {}
            // serde does not check a struct's tag.
            _ => {
                return self.fail(format!(
                    "the reply to batch {batch} does not parse: it is not a result or a stop"
                ))
            }
        }
        let result: VmReply = match serde_json::from_value(reply) {
            Ok(result) => result,
            Err(e) => {
                return self.fail(format!("the reply to batch {batch} does not parse: {e}"));
            }
        };
        let mut control = self.control();
        if control.failed.is_some() || control.stopping {
            return;
        }
        if control.waiting.remove(&batch) != Some(result.id) {
            drop(control);
            return self.fail(format!(
                "the reply to batch {batch} answers no call waiting in it (call {})",
                result.id
            ));
        }
        // Under the lock: results reach the child in the order the replies came.
        process.deliver(result);
    }
}

impl CodemodeHost {
    /// A remote running at most `max_vms` children at once, each under `limits` (a request may
    /// lower its budget and heap, never raise them) and a compute time of `compute_ms`
    /// ([`wire::CODEMODE_COMPUTE_MS`] in production), started by `spawner`.
    pub fn new(
        max_vms: usize,
        limits: VmLimits,
        compute_ms: u64,
        spawner: Arc<dyn CodemodeSpawner>,
    ) -> Arc<Self> {
        Arc::new(Self {
            slots: Arc::new(tokio::sync::Semaphore::new(max_vms)),
            limits,
            compute_ms,
            spawner,
            admission_wait: CODEMODE_ADMISSION_WAIT,
            runs: Mutex::new(HashMap::new()),
            last_run: AtomicU64::new(0),
            queued: Mutex::new(HashMap::new()),
        })
    }

    /// `codemode_execute`, `codemode_next`, `codemode_reply` and `codemode_stop` (the type's doc).
    pub fn host_fns(self: &Arc<Self>) -> HostTable {
        let mut t = HostTable::new();
        let host = self.clone();
        // The ticket is registered when called, so a stop right after the call finds it.
        let execute: HostFn = json_host_fn(move |json: String| {
            let host = host.clone();
            let args = host.admit(&json);
            async move { host.execute(args?).await }
        });
        t.insert("codemode_execute".into(), execute);
        let host = self.clone();
        let next: HostFn = json_host_fn(move |json: String| {
            let host = host.clone();
            async move { host.next(&json).await }
        });
        t.insert("codemode_next".into(), next);
        let host = self.clone();
        // Applied when called, not when polled: replies keep the order the bundle sent them in.
        let reply: HostFn = json_host_fn(move |json: String| {
            let res = host.reply(&json);
            async move { res }
        });
        t.insert("codemode_reply".into(), reply);
        let host = self.clone();
        // Killed when called: Stop must not wait for the script's next exchange.
        let stop: HostFn = json_host_fn(move |json: String| {
            let res = host.stop(&json);
            async move { res }
        });
        t.insert("codemode_stop".into(), stop);
        t
    }

    fn runs(&self) -> MutexGuard<'_, HashMap<u64, Arc<Run>>> {
        self.runs.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn run(&self, id: u64) -> Result<Arc<Run>, String> {
        self.runs()
            .get(&id)
            .cloned()
            .ok_or_else(|| format!("BadHandle: no codemode run {id}"))
    }

    fn queued(&self) -> MutexGuard<'_, HashMap<u64, tokio::sync::oneshot::Sender<()>>> {
        self.queued.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Parses `codemode_execute`'s arguments and registers its ticket, if any.
    fn admit(&self, json: &str) -> Result<Admission, String> {
        let ExecuteArgs { request, ticket } = serde_json::from_str(json)
            .map_err(|e| format!("BadHandle: bad codemode_execute arguments: {e}"))?;
        let cancel = match ticket {
            None => None,
            Some(t) => {
                let mut queued = self.queued();
                if queued.contains_key(&t) {
                    return Err(format!("BadHandle: codemode ticket {t} is already waiting"));
                }
                let (tx, rx) = tokio::sync::oneshot::channel();
                queued.insert(t, tx);
                Some((t, rx))
            }
        };
        Ok(Admission { request, cancel })
    }

    async fn execute(&self, admission: Admission) -> Result<String, String> {
        let Admission { request, cancel } = admission;
        // `serveCodemodeRemote` L13–21: the request may lower the budget and the heap.
        let max_budget = self.limits.interrupt_budget;
        let budget = request
            .interrupt_budget
            .map_or(max_budget, |b| (b.max(0.0) as u64).min(max_budget));
        let mut start = request.data;
        let max_heap = self.limits.heap_bytes;
        start.memory_limit_bytes = Some(
            start
                .memory_limit_bytes
                .map_or(max_heap, |m| m.min(max_heap)),
        );
        let limits = VmLimits {
            interrupt_budget: budget,
            ..self.limits
        };
        let deterministic = start.deterministic.is_some();
        let admitted =
            tokio::time::timeout(self.admission_wait, self.slots.clone().acquire_owned());
        let admitted = match cancel {
            None => admitted.await,
            Some((ticket, cancelled)) => {
                let out = tokio::select! {
                    out = admitted => Some(out),
                    // A dropped sender (the host going away) cancels too.
                    _ = cancelled => None,
                };
                self.queued().remove(&ticket);
                match out {
                    Some(out) => out,
                    // Stopped while queued: no slot taken, no child started.
                    None => return Ok(json!({ "cancelled": true }).to_string()),
                }
            }
        };
        let run = match admitted {
            Err(_) => Run::without_process(admission_timeout_message(self.admission_wait)),
            Ok(Err(_)) => Run::without_process("codemode is closed".into()),
            Ok(Ok(slot)) => {
                let spawner = self.spawner.clone();
                let compute_ms = self.compute_ms;
                let started = tokio::task::spawn_blocking(move || {
                    CodemodeProcess::start(spawner, start, limits, compute_ms)
                })
                .await
                .unwrap_or_else(|e| Err(format!("starting the script's process panicked: {e}")));
                match started {
                    Ok(process) => {
                        // The slot is free again once the child has been reaped.
                        process.on_end(move || drop(slot));
                        Run {
                            process: Some(process),
                            budget,
                            deterministic,
                            control: Mutex::new(Control::default()),
                            reader: tokio::sync::Mutex::new(Reader::default()),
                        }
                    }
                    Err(e) => Run::without_process(e),
                }
            }
        };
        let id = self.last_run.fetch_add(1, Ordering::Relaxed) + 1;
        self.runs().insert(id, Arc::new(run));
        Ok(json!({ "run": id }).to_string())
    }

    async fn next(&self, json: &str) -> Result<String, String> {
        let NextArgs { run: id } = serde_json::from_str(json)
            .map_err(|e| format!("BadHandle: bad codemode_next arguments: {e}"))?;
        let run = self.run(id)?;
        let out = run.next().await;
        if out.get("end").is_some() {
            self.runs().remove(&id);
        }
        Ok(out.to_string())
    }

    fn reply(&self, json: &str) -> Result<String, String> {
        let ReplyArgs { run, batch, reply } = serde_json::from_str(json)
            .map_err(|e| format!("BadHandle: bad codemode_reply arguments: {e}"))?;
        self.run(run)?.reply(batch, reply);
        Ok("{}".into())
    }

    fn stop(&self, json: &str) -> Result<String, String> {
        let args: StopArgs = serde_json::from_str(json)
            .map_err(|e| format!("BadHandle: bad codemode_stop arguments: {e}"))?;
        let stopped = match (args.run, args.ticket) {
            (Some(run), None) => self.run(run)?.stop(),
            // Gone when the admission has ended (admitted, timed out or cancelled): nothing to stop.
            (None, Some(ticket)) => self
                .queued()
                .remove(&ticket)
                .is_some_and(|cancel| cancel.send(()).is_ok()),
            _ => return Err("BadHandle: codemode_stop takes one of run and ticket".into()),
        };
        Ok(json!({ "stopped": stopped }).to_string())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A child that dies after the compute limit, before the clock here has acted on it (its
    /// own watchdog won by a hair): the run is a timeout, not re-run.
    #[test]
    fn death_after_the_limit_is_a_timeout() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("sleeper");
        std::fs::write(&exe, "#!/bin/sh\nexec /bin/sleep 30\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let start = VmStart {
            code: "return 1".into(),
            tools: vec![],
            globals: vec![],
            pending_namespaces: vec![],
            memory_limit_bytes: None,
            store: BTreeMap::new(),
            deterministic: None,
        };
        let p = CodemodeProcess::start(
            Arc::new(ChildSpawner::new(&exe)),
            start,
            VmLimits::default(),
            60_000,
        )
        .unwrap();
        let pid = {
            let mut st = p.inner.lock();
            // The limit used up, and the clock idle, so only the death can end the run.
            st.used = Duration::from_millis(60_000);
            st.since = None;
            st.outstanding = 0;
            st.killer.as_ref().and_then(|k| k.pid).unwrap()
        };
        // SAFETY: a plain kill(2) on the child this test started.
        assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
        let end = p.next_timeout(Duration::from_secs(10));
        assert_eq!(
            end,
            Some(ProcessEvent::End(RunEnd::Timeout {
                message: compute_timeout_message(60_000)
            }))
        );
    }
}

/// [`CodemodeHost`] through its host functions, over real `pidroid-codemode` children (built by
/// `scripts/test.sh` before these tests run).
#[cfg(all(test, unix))]
mod host_tests {
    use super::*;
    use crate::runtime::Message;

    fn spawner() -> Arc<dyn CodemodeSpawner> {
        let spawner = ChildSpawner::beside_current_exe();
        assert!(
            spawner.exe().is_file(),
            "{} is missing: run `cargo build -p pidroid-codemode --bins` (scripts/test.sh does)",
            spawner.exe().display()
        );
        Arc::new(spawner)
    }

    fn host(max_vms: usize, limits: VmLimits, compute_ms: u64) -> (Arc<CodemodeHost>, HostTable) {
        let host = CodemodeHost::new(max_vms, limits, compute_ms, spawner());
        let table = host.host_fns();
        (host, table)
    }

    async fn call(t: &HostTable, name: &str, args: Value) -> Result<Value, String> {
        let f = t.get(name).expect("a codemode host function").clone();
        let m = f(Message::json(args.to_string())).await?;
        Ok(serde_json::from_str(&m.json).unwrap())
    }

    /// A request for `code` with the tool `wait`; deterministic (seed 1, clock at 0) when asked.
    fn request(code: &str, deterministic: bool, budget: Option<f64>) -> Value {
        let mut request = json!({
            "data": {
                "code": code,
                "tools": [{ "name": "wait", "jsName": "wait", "description": "" }],
                "globals": [],
                "store": {},
            }
        });
        if deterministic {
            request["data"]["deterministic"] = json!({ "startedAt": 0, "seed": 1 });
        }
        if let Some(budget) = budget {
            request["interruptBudget"] = json!(budget);
        }
        json!({ "request": request })
    }

    async fn execute(t: &HostTable, request: Value) -> u64 {
        call(t, "codemode_execute", request).await.unwrap()["run"]
            .as_u64()
            .unwrap()
    }

    async fn next(t: &HostTable, run: u64) -> Value {
        tokio::time::timeout(
            Duration::from_secs(20),
            call(t, "codemode_next", json!({ "run": run })),
        )
        .await
        .expect("a batch within 20 s")
        .unwrap()
    }

    async fn reply(t: &HostTable, run: u64, batch: &Value, reply: Value) {
        let args = json!({ "run": run, "batch": batch["batch"], "reply": reply });
        assert_eq!(call(t, "codemode_reply", args).await.unwrap(), json!({}));
    }

    /// The batch's messages' types.
    fn types(batch: &Value) -> Vec<String> {
        batch["messages"]
            .as_array()
            .unwrap_or_else(|| panic!("not a batch: {batch}"))
            .iter()
            .map(|m| m["type"].as_str().unwrap().to_string())
            .collect()
    }

    fn last_message(batch: &Value) -> Value {
        batch["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone()
    }

    fn pid(host: &CodemodeHost, run: u64) -> u32 {
        host.run(run)
            .unwrap()
            .process
            .as_ref()
            .unwrap()
            .pid()
            .unwrap()
    }

    fn alive(pid: u32) -> bool {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }

    fn sigkill(pid: u32) {
        // SAFETY: a plain kill(2) on a child this test started.
        assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
    }

    /// A run of `await tools.wait(1)` that has sent its call: the run and that batch.
    async fn waiting_run(t: &HostTable) -> (u64, Value) {
        let run = execute(t, request("await tools.wait(1); return 2", false, None)).await;
        let batch = next(t, run).await;
        assert_eq!(types(&batch), ["call"], "{batch}");
        (run, batch)
    }

    /// `remote.js` L5–6, L64–70: outputs go out in batches of 1,000, or of 1 Mi characters.
    #[tokio::test(flavor = "multi_thread")]
    async fn output_flushes_at_1000_items() {
        let (_host, t) = host(2, VmLimits::default(), 30_000);
        let run = execute(
            &t,
            request(
                "for (let i = 0; i < 2500; i++) console.log(i); return 'ok'",
                false,
                None,
            ),
        )
        .await;
        let first = next(&t, run).await;
        assert_eq!(types(&first), vec!["output"; 1000]);
        assert_eq!(
            first["messages"][999],
            json!({ "type": "output", "item": { "type": "text", "text": "999", "console": true } })
        );
        assert_eq!(types(&next(&t, run).await), vec!["output"; 1000]);
        let last = next(&t, run).await;
        let mut want = vec!["output"; 500];
        want.push("done");
        assert_eq!(types(&last), want);
        assert_eq!(last_message(&last)["value"], json!("\"ok\""));
        assert_eq!(next(&t, run).await, json!({ "end": true }));

        // 600 Ki characters each: two pass 1 Mi.
        let run = execute(
            &t,
            request(
                "for (let i = 0; i < 3; i++) text('x'.repeat(600 * 1024))",
                false,
                None,
            ),
        )
        .await;
        assert_eq!(types(&next(&t, run).await), ["output", "output"]);
        assert_eq!(types(&next(&t, run).await), ["output", "done"]);
        assert_eq!(next(&t, run).await, json!({ "end": true }));
    }

    /// Two VMs at once: a third execution waits until one is free.
    #[tokio::test(flavor = "multi_thread")]
    async fn third_execution_waits_for_a_slot() {
        let (_host, t) = host(2, VmLimits::default(), 30_000);
        let (a, a_call) = waiting_run(&t).await;
        let (b, _) = waiting_run(&t).await;
        let t2 = t.clone();
        let third =
            tokio::spawn(async move { execute(&t2, request("return 3", false, None)).await });
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!third.is_finished(), "a third run started with two running");
        reply(&t, a, &a_call, json!({ "type": "stop" })).await;
        let c = tokio::time::timeout(Duration::from_secs(10), third)
            .await
            .expect("the third run starts once a slot is free")
            .unwrap();
        assert_eq!(last_message(&next(&t, c).await)["type"], "done");
        assert_eq!(next(&t, a).await, json!({ "end": true }));
        let b_call = json!({ "batch": 1 });
        reply(&t, b, &b_call, json!({ "type": "stop" })).await;
    }

    /// No slot within 60 s: the run fails as a sandbox error (plan 2c, "Caps and values").
    #[tokio::test(start_paused = true)]
    async fn admission_times_out_after_60s() {
        let (host, t) = host(1, VmLimits::default(), 30_000);
        let _held = host.slots.clone().try_acquire_owned().unwrap();
        let began = tokio::time::Instant::now();
        let run = execute(&t, request("return 1", false, None)).await;
        assert!(
            began.elapsed() >= Duration::from_secs(60),
            "{:?}",
            began.elapsed()
        );
        let batch = next(&t, run).await;
        assert_eq!(
            batch["messages"],
            json!([failure(
                "sandbox",
                "No codemode worker became free within 60 s. Every worker is held by another \
                 script, often one waiting for the user to answer an approval card. Do not retry \
                 now: wait until the user has answered, or ask the user to answer the pending \
                 approvals. You can still call tools directly."
            )])
        );
        assert_eq!(next(&t, run).await, json!({ "end": true }));
        // Ended and gone.
        assert!(call(&t, "codemode_next", json!({ "run": run }))
            .await
            .unwrap_err()
            .contains("no codemode run"));
    }

    /// The admission error tells the model to wait for the user or ask them, not to retry.
    #[test]
    fn admission_text_says_wait_or_ask() {
        let text = admission_timeout_message(Duration::from_secs(60));
        assert!(
            text.contains("waiting for the user to answer an approval card"),
            "{text}"
        );
        assert!(text.contains("Do not retry"), "{text}");
        assert!(!text.contains("Retry after"), "{text}");
        assert!(text.contains("within 60 s"), "{text}");
    }

    /// A reply that does not parse, answers no waiting call or is too large stops the run with
    /// `failure` kind `sandbox`, and its child is gone.
    #[tokio::test(flavor = "multi_thread")]
    async fn bad_reply_stops_run() {
        let (host, t) = host(2, VmLimits::default(), 30_000);
        let big = "x".repeat(MAX_CODEMODE_REPLY_BYTES);
        let cases = [
            (
                "parse",
                json!({ "type": "result", "id": "one", "ok": true }),
                None,
                "does not parse",
            ),
            (
                "type",
                json!({ "type": "nope", "id": 1, "ok": true }),
                None,
                "does not parse",
            ),
            (
                "id",
                json!({ "type": "result", "id": 7, "ok": true }),
                None,
                "answers no call",
            ),
            (
                "batch",
                json!({ "type": "result", "id": 1, "ok": true }),
                Some(99),
                "answers no call",
            ),
            (
                "size",
                json!({ "type": "result", "id": 1, "ok": true, "payload": big }),
                None,
                "more than the limit of 4194304",
            ),
        ];
        for (name, bad, batch_number, why) in cases {
            let (run, mut batch) = waiting_run(&t).await;
            let pid = pid(&host, run);
            if let Some(n) = batch_number {
                batch["batch"] = json!(n);
            }
            reply(&t, run, &batch, bad).await;
            assert!(!alive(pid), "{name}: the child is gone");
            let last = next(&t, run).await;
            let message = last_message(&last);
            assert_eq!(message["error"]["kind"], "sandbox", "{name}: {last}");
            assert!(
                message["error"]["message"].as_str().unwrap().contains(why),
                "{name}: {last}"
            );
            assert_eq!(next(&t, run).await, json!({ "end": true }), "{name}");
        }
        // An unknown run is refused.
        let err = call(
            &t,
            "codemode_reply",
            json!({ "run": 999, "batch": 1, "reply": { "type": "stop" } }),
        )
        .await
        .unwrap_err();
        assert!(err.contains("BadHandle: no codemode run 999"), "{err}");
    }

    /// The slot is free as soon as the child has been reaped, whether or not the run's end was
    /// read.
    #[tokio::test(flavor = "multi_thread")]
    async fn slot_released_when_child_reaped() {
        let (host, t) = host(1, VmLimits::default(), 30_000);
        let (a, a_call) = waiting_run(&t).await;
        let a_pid = pid(&host, a);
        reply(&t, a, &a_call, json!({ "type": "stop" })).await;
        assert!(!alive(a_pid));
        // The first run's end is not read before the second starts.
        let b = tokio::time::timeout(
            Duration::from_secs(5),
            execute(&t, request("return 1", false, None)),
        )
        .await
        .expect("the slot was released with the child");
        assert_eq!(last_message(&next(&t, b).await)["type"], "done");
        assert_eq!(next(&t, a).await, json!({ "end": true }));

        // A run that finishes by itself frees its slot too.
        let c = execute(&t, request("return 1", false, None)).await;
        let c_pid = pid(&host, c);
        tokio::time::timeout(Duration::from_secs(10), async {
            while alive(c_pid) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        tokio::time::timeout(
            Duration::from_secs(5),
            execute(&t, request("return 1", false, None)),
        )
        .await
        .expect("the finished run's slot was released");
    }

    /// The interrupt budget, capped at the host's (`serveCodemodeRemote` L13–14), ends a spin as
    /// `failure` kind `timeout` with upstream's message (`inline.js` L43–48): a typed flag, not
    /// the VM's crash text.
    #[tokio::test(flavor = "multi_thread")]
    async fn budget_trip_is_timeout_failure() {
        let limits = VmLimits {
            interrupt_budget: 2_000,
            ..VmLimits::default()
        };
        let (_host, t) = host(2, limits, 30_000);
        for (deterministic, asked, budget) in [
            (false, Some(1e9), 2_000),
            (false, None, 2_000),
            (false, Some(500.0), 500),
            (true, None, 2_000),
        ] {
            let run = execute(&t, request("for (;;) {}", deterministic, asked)).await;
            let last = next(&t, run).await;
            assert_eq!(
                last_message(&last),
                failure("timeout", budget_timeout_message(budget)),
                "{last}"
            );
            if deterministic {
                assert_eq!(types(&last), ["started", "failure"]);
                let fingerprint = last["messages"][0]["fingerprint"].as_str().unwrap();
                assert!(fingerprint.ends_with(", budget 2000"), "{fingerprint}");
            }
            assert_eq!(next(&t, run).await, json!({ "end": true }));
        }
    }

    /// Native work past the compute time: `failure` kind `timeout`, and the child is gone.
    #[tokio::test(flavor = "multi_thread")]
    async fn compute_limit_is_timeout_failure() {
        let (host, t) = host(2, VmLimits::default(), 1_000);
        let run = execute(&t, request("new Array(2 ** 32 - 1).join('')", true, None)).await;
        let pid = pid(&host, run);
        let last = next(&t, run).await;
        assert_eq!(
            last_message(&last),
            failure("timeout", compute_timeout_message(1_000)),
            "{last}"
        );
        assert!(!alive(pid));
        assert_eq!(next(&t, run).await, json!({ "end": true }));
    }

    /// `stop` kills the child before the reply returns, and the run ends with no message.
    #[tokio::test(flavor = "multi_thread")]
    async fn stop_reply_kills_child() {
        let (host, t) = host(2, VmLimits::default(), 30_000);
        let (run, batch) = waiting_run(&t).await;
        let pid = pid(&host, run);
        reply(&t, run, &batch, json!({ "type": "stop" })).await;
        assert!(!alive(pid));
        assert_eq!(next(&t, run).await, json!({ "end": true }));
    }

    /// `codemode_stop` kills a child mid-native-call, with no exchange pending, before it
    /// returns; the run ends with no message and its slot is free. A second stop, or one of an
    /// ended run, stops nothing; an unknown run is refused.
    #[tokio::test(flavor = "multi_thread")]
    async fn stop_kills_computing_child() {
        let (host, t) = host(1, VmLimits::default(), 30_000);
        let run = execute(&t, request("new Array(2 ** 32 - 1).join('')", false, None)).await;
        let pid = pid(&host, run);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(alive(pid), "the child computes");
        let out = call(&t, "codemode_stop", json!({ "run": run }))
            .await
            .unwrap();
        assert_eq!(out, json!({ "stopped": true }));
        assert!(!alive(pid));
        let again = call(&t, "codemode_stop", json!({ "run": run }))
            .await
            .unwrap();
        assert_eq!(again, json!({ "stopped": false }));
        assert_eq!(next(&t, run).await, json!({ "end": true }));
        let err = call(&t, "codemode_stop", json!({ "run": run }))
            .await
            .unwrap_err();
        assert!(err.starts_with("BadHandle: no codemode run"), "{err}");
        let b = tokio::time::timeout(
            Duration::from_secs(5),
            execute(&t, request("return 1", false, None)),
        )
        .await
        .expect("the stopped run's slot was released");
        assert_eq!(last_message(&next(&t, b).await)["type"], "done");
    }

    /// Task 3 review M3: stopping one run leaves a concurrent one alone; it finishes `done`.
    #[tokio::test(flavor = "multi_thread")]
    async fn stop_leaves_other_runs_alone() {
        let (host, t) = host(2, VmLimits::default(), 30_000);
        let (a, a_call) = waiting_run(&t).await;
        let a_pid = pid(&host, a);
        let b = execute(&t, request("new Array(2 ** 32 - 1).join('')", false, None)).await;
        let b_pid = pid(&host, b);
        let out = call(&t, "codemode_stop", json!({ "run": b }))
            .await
            .unwrap();
        assert_eq!(out, json!({ "stopped": true }));
        assert!(!alive(b_pid));
        assert!(alive(a_pid), "the other run's child was killed");
        let id = last_message(&a_call)["id"].clone();
        reply(
            &t,
            a,
            &a_call,
            json!({ "type": "result", "id": id, "ok": true, "payload": "1" }),
        )
        .await;
        let last = next(&t, a).await;
        assert_eq!(last_message(&last)["type"], "done", "{last}");
        assert_eq!(last_message(&last)["value"], json!("2"));
        assert_eq!(next(&t, b).await, json!({ "end": true }));
    }

    /// Task 3 review M1: an execution stopped while it waits for a slot returns `cancelled`,
    /// starts no child and takes no slot: the run queued behind it gets the slot.
    #[tokio::test(flavor = "multi_thread")]
    async fn stop_cancels_queued_execution() {
        let (_host, t) = host(1, VmLimits::default(), 30_000);
        let (a, a_call) = waiting_run(&t).await;
        let mut queued = request("return 1", false, None);
        queued["ticket"] = json!(7);
        let t2 = t.clone();
        let cancelled = tokio::spawn(async move { call(&t2, "codemode_execute", queued).await });
        let t3 = t.clone();
        let behind =
            tokio::spawn(async move { execute(&t3, request("return 3", false, None)).await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!cancelled.is_finished() && !behind.is_finished());
        let out = call(&t, "codemode_stop", json!({ "ticket": 7 }))
            .await
            .unwrap();
        assert_eq!(out, json!({ "stopped": true }));
        let got = tokio::time::timeout(Duration::from_secs(5), cancelled)
            .await
            .expect("the queued execution returns at once")
            .unwrap()
            .unwrap();
        assert_eq!(got, json!({ "cancelled": true }));
        // The ticket is gone; a second stop stops nothing.
        let again = call(&t, "codemode_stop", json!({ "ticket": 7 }))
            .await
            .unwrap();
        assert_eq!(again, json!({ "stopped": false }));
        // The slot goes to the run queued behind, not to the cancelled one.
        reply(&t, a, &a_call, json!({ "type": "stop" })).await;
        let c = tokio::time::timeout(Duration::from_secs(5), behind)
            .await
            .expect("the run behind gets the slot")
            .unwrap();
        assert_eq!(last_message(&next(&t, c).await)["value"], json!("3"));
        let both = call(&t, "codemode_stop", json!({ "run": c, "ticket": 1 })).await;
        assert!(both.unwrap_err().starts_with("BadHandle"));
    }

    /// A child that dies by itself is re-run once; a second death fails the run as `sandbox`.
    #[tokio::test(flavor = "multi_thread")]
    async fn child_death_is_sandbox_failure() {
        let (host, t) = host(2, VmLimits::default(), 30_000);
        let run = execute(&t, request("await tools.wait(1); return 2", true, None)).await;
        assert_eq!(types(&next(&t, run).await), ["started", "call"]);
        assert_eq!(types(&next(&t, run).await), ["idle"]);
        let first = pid(&host, run);
        sigkill(first);
        let process = host.run(run).unwrap();
        let process = process.process.as_ref().unwrap();
        let second = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                match process.pid() {
                    Some(p) if p != first => break p,
                    _ => tokio::time::sleep(Duration::from_millis(10)).await,
                }
            }
        })
        .await
        .expect("the run goes on in a fresh child");
        sigkill(second);
        let last = next(&t, run).await;
        assert_eq!(
            last["messages"],
            json!([failure("sandbox", STOPPED_UNEXPECTEDLY)])
        );
        assert!(!alive(second));
        assert_eq!(next(&t, run).await, json!({ "end": true }));
    }

    /// Deterministic mode: a child whose first message is not `started` is killed and the run
    /// fails as `sandbox` (Task 1b review M4).
    #[tokio::test(flavor = "multi_thread")]
    async fn first_message_must_be_started() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let frames = dir.path().join("frames");
        let output = VmMessage::Output {
            item: VmOutputItem::Text {
                text: "early".into(),
                console: None,
            },
        };
        std::fs::write(&frames, encode_frame(&ChildFrame::Msg(output)).unwrap()).unwrap();
        let exe = dir.path().join("fake");
        std::fs::write(
            &exe,
            format!(
                "#!/bin/sh\n/bin/cat '{}'; exec /bin/sleep 30\n",
                frames.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let host = CodemodeHost::new(
            1,
            VmLimits::default(),
            30_000,
            Arc::new(ChildSpawner::new(&exe)),
        );
        let t = host.host_fns();
        let run = execute(&t, request("return 1", true, None)).await;
        let pid = pid(&host, run);
        let last = next(&t, run).await;
        assert_eq!(
            last["messages"],
            json!([failure(
                "sandbox",
                "the script's process broke the protocol: its first message is not `started`"
            )])
        );
        assert!(!alive(pid));
    }
}
