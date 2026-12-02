//! The child's side of a codemode run (plan 2c Task 1b): one script's VM in a process of its own,
//! talking to the core over two pipes in [`crate::wire`] frames. The core kills the process
//! outright on Stop, at the compute limit and on any breach, even while the VM is inside a C
//! built-in that QuickJS cannot interrupt (spike record P5).
//!
//! The process is never reused: it runs one `start`, then exits with `_exit`, which does not wait
//! for the VM's thread:
//! - after the run's terminal message, once it has sent `exited`;
//! - at once on `stop`, at the end of its input (the core closed its end or died) and on a bad
//!   frame;
//! - when its own count of the run's compute time passes `computeMs` plus
//!   [`CODEMODE_WATCHDOG_MARGIN_MS`]: a second line if the core's kill does not land;
//! - when its output breaks (the core is gone), and on a panic.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::vm::spawn_vm;
use crate::wire::{
    encode_frame, read_frame, ChildFrame, HostFrame, VmMessage, CODEMODE_WATCHDOG_MARGIN_MS,
    MAX_CODEMODE_MESSAGE_BYTES, MAX_FRAME_BYTES,
};

/// Ends the process at once, without unwinding, flushing or joining any thread.
pub(crate) fn exit_now() -> ! {
    // SAFETY: `_exit` is always safe to call; it ends the process.
    unsafe { libc::_exit(0) }
}

/// The run's compute time as the core counts it: from the start, or from a delivered result,
/// until the VM's next `idle`. A run is computing while it has had fewer `idle`s than its start
/// plus its delivered results (each applied result ends in one `idle`, deterministic mode); a
/// run without `idle`s (execute mode) computes until it ends.
struct Watchdog {
    limit: Duration,
    state: Mutex<Count>,
    changed: Condvar,
}

struct Count {
    used: Duration,
    since: Option<Instant>,
    outstanding: u64,
}

impl Watchdog {
    fn new(limit: Duration) -> Self {
        Self {
            limit,
            state: Mutex::new(Count {
                used: Duration::ZERO,
                since: Some(Instant::now()),
                outstanding: 1,
            }),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Count> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn delivered(&self) {
        let mut c = self.lock();
        c.outstanding += 1;
        c.since.get_or_insert_with(Instant::now);
        self.changed.notify_all();
    }

    fn idle(&self) {
        let mut c = self.lock();
        c.outstanding = c.outstanding.saturating_sub(1);
        if c.outstanding == 0 {
            if let Some(since) = c.since.take() {
                c.used += since.elapsed();
            }
        }
        self.changed.notify_all();
    }

    /// Exits the process once the count passes the limit.
    fn watch(&self) -> ! {
        let mut c = self.lock();
        loop {
            c = match c.since {
                Some(since) => {
                    let total = c.used + since.elapsed();
                    if total >= self.limit {
                        exit_now();
                    }
                    let left = self.limit - total;
                    self.changed
                        .wait_timeout(c, left)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
                None => self.changed.wait(c).unwrap_or_else(|e| e.into_inner()),
            };
        }
    }
}

/// The message's `type`, for the crash that replaces a message too large for a frame.
fn kind(message: &VmMessage) -> &'static str {
    match message {
        VmMessage::Call { .. } => "call",
        VmMessage::Output { .. } => "output",
        VmMessage::Done { .. } => "done",
        VmMessage::Crash { .. } => "crash",
        VmMessage::Started { .. } => "started",
        VmMessage::Idle { .. } => "idle",
    }
}

/// A crash text cut to [`MAX_CODEMODE_MESSAGE_BYTES`] (at a character boundary), which the core
/// checks: an exception's message comes from the script and has no other bound.
fn bounded(message: VmMessage) -> VmMessage {
    match message {
        VmMessage::Crash { mut message } if message.len() > MAX_CODEMODE_MESSAGE_BYTES => {
            let mut end = MAX_CODEMODE_MESSAGE_BYTES;
            while !message.is_char_boundary(end) {
                end -= 1;
            }
            message.truncate(end);
            VmMessage::Crash { message }
        }
        other => other,
    }
}

/// Writes `bytes` (a whole frame) and flushes, or exits: the core is gone.
fn send<W: Write>(out: &Mutex<W>, bytes: &[u8]) {
    let mut out = out.lock().unwrap_or_else(|e| e.into_inner());
    if out.write_all(bytes).and_then(|()| out.flush()).is_err() {
        exit_now();
    }
}

/// Serves one run: reads the `start` frame from `input`, runs the VM (`spawn_vm`) and sends each
/// of its messages to `output` as a frame; a reader thread delivers the `reply` frames. After
/// the terminal message it sends `exited` and exits. Never returns (module doc).
///
/// A message whose frame would be over [`MAX_FRAME_BYTES`] is sent as a terminal crash
/// instead (`RangeError: the script sent the host too much: …`), as the VM does for its own caps,
/// so a compliant child never sends the core a frame it must treat as a breach.
pub fn serve<R, W>(input: R, output: W) -> !
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    // A panic on any thread ends the process: the core sees its output end without `exited`.
    std::panic::set_hook(Box::new(|info| {
        eprintln!("pidroid-codemode: {info}");
        exit_now();
    }));
    let mut input = input;
    let out = Arc::new(Mutex::new(output));
    let start = match read_frame::<HostFrame>(&mut input) {
        Ok(Some(HostFrame::Start(start))) => start,
        _ => exit_now(),
    };
    let limit = Duration::from_millis(start.compute_ms.saturating_add(CODEMODE_WATCHDOG_MARGIN_MS));
    let watchdog = Arc::new(Watchdog::new(limit));
    let watching = watchdog.clone();
    let spawned = std::thread::Builder::new()
        .name("codemode-watchdog".into())
        .spawn(move || watching.watch());
    if spawned.is_err() {
        exit_now();
    }

    let (ended_tx, ended_rx) = sync_channel::<()>(1);
    let post = {
        let out = out.clone();
        let watchdog = watchdog.clone();
        let ended = AtomicBool::new(false);
        Box::new(move |message: VmMessage| {
            if ended.load(Ordering::Relaxed) {
                return;
            }
            let mut terminal = matches!(message, VmMessage::Done { .. } | VmMessage::Crash { .. });
            if matches!(message, VmMessage::Idle { .. }) {
                watchdog.idle();
            }
            let what = kind(&message);
            let bytes = encode_frame(&ChildFrame::Msg(bounded(message))).unwrap_or_else(|bytes| {
                terminal = true;
                let message = VmMessage::Crash {
                    message: format!(
                        "RangeError: the script sent the host too much: the {what} message is {bytes} bytes as a frame, more than the limit of {MAX_FRAME_BYTES}"
                    ),
                };
                encode_frame(&ChildFrame::Msg(message)).expect("a short crash fits a frame")
            });
            send(&out, &bytes);
            if terminal {
                ended.store(true, Ordering::Relaxed);
                let _ = ended_tx.try_send(());
            }
        })
    };
    let session = match spawn_vm(start.start, start.limits, post) {
        Ok(session) => Arc::new(session),
        Err(message) => {
            let crash = encode_frame(&ChildFrame::Msg(bounded(VmMessage::Crash { message })));
            let exited = encode_frame(&ChildFrame::Exited {
                exhausted: false,
                polls: 0,
            });
            if let (Ok(crash), Ok(exited)) = (crash, exited) {
                send(&out, &crash);
                send(&out, &exited);
            }
            exit_now();
        }
    };

    let delivering = session.clone();
    let reader = std::thread::Builder::new()
        .name("codemode-input".into())
        .spawn(move || loop {
            match read_frame::<HostFrame>(&mut input) {
                Ok(Some(HostFrame::Reply(reply))) => {
                    watchdog.delivered();
                    delivering.deliver(reply);
                }
                // `stop`, the end of the input, a bad frame or a second `start`: the VM thread
                // may be inside a C built-in, and `_exit` does not wait for it.
                _ => exit_now(),
            }
        });
    if reader.is_err() {
        exit_now();
    }

    // The terminal message is out. A VM thread that ended without one (it never does: nothing
    // stops this session) is a death to the core.
    if ended_rx.recv().is_err() {
        exit_now();
    }
    // Read after the terminal message, as `VmSession::exhausted` says.
    let exited = ChildFrame::Exited {
        exhausted: session.exhausted(),
        polls: session.polls(),
    };
    if let Ok(bytes) = encode_frame(&exited) {
        send(&out, &bytes);
    }
    exit_now()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_texts_are_cut_to_the_message_cap() {
        // 'é' is 2 bytes, so the cap falls inside the last one: cut before it.
        let long = format!("x{}", "é".repeat(MAX_CODEMODE_MESSAGE_BYTES));
        let VmMessage::Crash { message } = bounded(VmMessage::Crash { message: long }) else {
            panic!("a crash stays a crash");
        };
        assert_eq!(message.len(), MAX_CODEMODE_MESSAGE_BYTES - 1);
        let short = VmMessage::Crash {
            message: "short".into(),
        };
        assert_eq!(bounded(short.clone()), short);
    }
}
