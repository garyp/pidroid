//! Codemode (plan 2c). This task (1b) holds the process side: every script's VM runs in a
//! process of its own (owner answer 9), which the core kills outright. QuickJS polls for
//! interrupts only between bytecode jumps and calls, so a C built-in such as `JSON.stringify` or
//! `join` on a huge array cannot be stopped from another thread (spike record P5), and a thread
//! cannot be killed. Task 2 adds the run logic (`CodemodeHost`, its host functions).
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

use std::collections::HashSet;
use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

pub use child::{ChildSpawner, CHILD_EXE};
/// The frames and the VM's message types (the `pidroid-codemode` crate's, without its VM).
pub use pidroid_codemode::wire;

use wire::{
    compute_timeout_message, encode_frame, read_frame, ChildFrame, FrameError, HostFrame,
    StartFrame, VmCallTarget, VmLimits, VmMessage, VmOutputItem, VmReply, VmStart,
    CODEMODE_IMAGE_TYPES, MAX_CODEMODE_CALL_BYTES_PER_RUN, MAX_CODEMODE_FINGERPRINT_BYTES,
    MAX_CODEMODE_MESSAGE_BYTES, MAX_CODEMODE_RECORD_BYTES, MAX_CODEMODE_WRITES_BYTES,
    MAX_FRAME_BYTES,
};

/// Most characters (UTF-16 code units, JavaScript's `length`) of `text()`, `image()` and
/// `console` output in one run (prelude L292–309).
pub const MAX_CODEMODE_OUTPUT_CHARS: usize = 16_777_216;
/// Most `text()`, `image()` and `console` calls in one run (prelude L292–309).
pub const MAX_CODEMODE_OUTPUT_ITEMS: usize = 100_000;

/// Why a run failed with `kind: "sandbox"` when its child died without the core killing it
/// twice, or once with no re-run possible, or when the re-run differed.
pub const STOPPED_UNEXPECTEDLY: &str = "the script's process stopped unexpectedly";

/// Starts a fresh child for one script.
pub trait CodemodeSpawner: Send + Sync {
    /// A new process, never one used before, with its two pipe ends. Blocking (Android binds a
    /// service).
    fn spawn(&self) -> Result<CodemodeChild, String>;
}

/// One child process: the pipe the core writes frames to, the one it reads frames from, and
/// how to kill it.
pub struct CodemodeChild {
    to_child: File,
    from_child: File,
    killer: Killer,
}

impl CodemodeChild {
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
struct Killer {
    pid: Option<u32>,
    kill: Option<Box<dyn FnOnce() + Send>>,
}

impl Killer {
    fn kill(&mut self) {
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
    /// The start's tool and global names: the only names a call may carry.
    tool_names: HashSet<String>,
    global_names: HashSet<String>,
}

impl State {
    fn catching_up(&self) -> bool {
        self.child_index < self.seen.len()
    }

    /// Starts or stops the clock to match the run's state.
    fn retime(&mut self) {
        // Paused while a fresh child is started (no killer) and while it catches up.
        let computing = !self.ended
            && self.killer.is_some()
            && !self.catching_up()
            && self.outstanding > 0;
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
                if !names.contains(name) {
                    // Not echoed: the name may be huge.
                    return Err(Refused::Breach(format!(
                        "a call to a {target:?} the script was not given ({} bytes)",
                        name.len()
                    )));
                }
                within("call's arguments", args.as_ref(), MAX_CODEMODE_MESSAGE_BYTES)?;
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
                within("fingerprint", Some(fingerprint), MAX_CODEMODE_FINGERPRINT_BYTES)?;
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
        let CodemodeChild {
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
        let frame = encode_frame(&HostFrame::Start(StartFrame {
            start,
            limits,
            compute_ms,
        }))
        .map_err(|n| {
            format!("the script's start is {n} bytes, more than the limit of {MAX_FRAME_BYTES}")
        })?;
        let child = spawner.spawn()?;
        let CodemodeChild {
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
        thread("codemode-write", move || write_loop(writer_rx, Some(to_child))).map_err(fail)?;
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
        let inner = &self.inner;
        let mut st = inner.lock();
        if st.ended {
            return;
        }
        if let Ok(stop) = encode_frame(&HostFrame::Stop {}) {
            let _ = inner.writer.send(WriteCmd::Frame(Arc::new(stop)));
        }
        inner.finish(&mut st, RunEnd::Stopped);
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
