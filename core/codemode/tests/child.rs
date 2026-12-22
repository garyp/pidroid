//! The codemode child process (plan 2c Task 1b), driven through the `pidroid-codemode` binary
//! over its two pipes as the core drives it: frames in on stdin, frames out on stdout.

use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use pidroid_codemode::wire::{
    read_frame, write_frame, ChildFrame, Deterministic, HostFrame, StartFrame, VmCallTarget,
    VmLimits, VmMessage, VmReply, VmStart, VmTool, CODEMODE_WATCHDOG_MARGIN_MS, MAX_FRAME_BYTES,
};

/// `Date.UTC(2026, 0, 15, 10, 0, 0)`, as the VM tests.
const STARTED_AT: f64 = 1_768_471_200_000.0;
/// A native call that runs for minutes and never reaches an interrupt poll (spike record P5).
const NATIVE_SPIN: &str = "new Array(2**32-1).join('');";

fn start_of(code: &str, compute_ms: u64) -> HostFrame {
    HostFrame::Start(StartFrame {
        start: VmStart {
            code: code.into(),
            tools: vec![VmTool {
                name: "echo".into(),
                js_name: "echo".into(),
                description: "Echo".into(),
            }],
            globals: vec![],
            pending_namespaces: vec![],
            memory_limit_bytes: None,
            store: BTreeMap::new(),
            deterministic: Some(Deterministic {
                started_at: STARTED_AT,
                seed: 1,
            }),
        },
        limits: VmLimits::default(),
        compute_ms,
    })
}

struct Kid {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: ChildStdout,
}

impl Kid {
    fn spawn() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_pidroid-codemode"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        Self {
            child,
            stdin,
            stdout,
        }
    }

    fn send(&mut self, frame: &HostFrame) {
        write_frame(self.stdin.as_mut().unwrap(), frame).unwrap();
    }

    fn next(&mut self) -> Option<ChildFrame> {
        read_frame(&mut self.stdout).unwrap()
    }

    fn msg(&mut self) -> VmMessage {
        match self.next() {
            Some(ChildFrame::Msg(m)) => m,
            other => panic!("expected a message, got {other:?}"),
        }
    }

    /// Waits up to `limit` for the process to exit; how long it took.
    fn exits_within(&mut self, limit: Duration) -> Duration {
        let begun = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success(), "{status}");
                return begun.elapsed();
            }
            if begun.elapsed() > limit {
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!("the child did not exit within {limit:?}");
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

impl Drop for Kid {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn child_runs_a_script_over_frames() {
    let mut kid = Kid::spawn();
    kid.send(&start_of(
        "const a = await tools.echo({ n: 1 }); text('got ' + a.n); return a.n + 1;",
        30_000,
    ));
    assert!(matches!(kid.msg(), VmMessage::Started { .. }));
    let VmMessage::Call {
        id,
        target,
        name,
        args,
    } = kid.msg()
    else {
        panic!("expected a call");
    };
    assert_eq!((target, name.as_str()), (VmCallTarget::Tool, "echo"));
    assert_eq!(kid.msg(), VmMessage::Idle { seq: 0, issued: 1 });
    kid.send(&HostFrame::Reply(VmReply {
        id,
        ok: true,
        payload: args,
        seq: Some(1),
        now: Some(STARTED_AT + 1000.0),
        properties: None,
    }));
    let mut rest = Vec::new();
    loop {
        match kid.next() {
            Some(ChildFrame::Msg(m)) => rest.push(m),
            Some(ChildFrame::Exited { exhausted, polls }) => {
                assert!(!exhausted);
                assert!(polls < 1_000, "{polls}");
                break;
            }
            None => panic!("the output ended without `exited`: {rest:?}"),
        }
    }
    assert!(
        rest.iter().any(|m| matches!(m, VmMessage::Output { .. })),
        "{rest:?}"
    );
    assert!(
        rest.iter()
            .any(|m| matches!(m, VmMessage::Done { ok: true, value: Some(v), .. } if v == "2")),
        "{rest:?}"
    );
    assert!(kid.next().is_none(), "nothing after `exited`");
    kid.exits_within(Duration::from_secs(2));
}

#[test]
fn stop_frame_exits_mid_native_call() {
    let mut kid = Kid::spawn();
    kid.send(&start_of(NATIVE_SPIN, 30_000));
    assert!(matches!(kid.msg(), VmMessage::Started { .. }));
    // Well inside the native call by now.
    std::thread::sleep(Duration::from_millis(300));
    kid.send(&HostFrame::Stop {});
    let took = kid.exits_within(Duration::from_secs(2));
    assert!(took < Duration::from_millis(200), "{took:?}");
    assert!(kid.next().is_none());
}

#[test]
fn input_eof_exits() {
    let mut kid = Kid::spawn();
    kid.send(&start_of(NATIVE_SPIN, 30_000));
    assert!(matches!(kid.msg(), VmMessage::Started { .. }));
    std::thread::sleep(Duration::from_millis(300));
    drop(kid.stdin.take());
    let took = kid.exits_within(Duration::from_secs(2));
    assert!(took < Duration::from_millis(200), "{took:?}");
}

#[test]
fn bad_frame_exits() {
    // A length over the cap, before and after the start.
    let mut kid = Kid::spawn();
    let stdin = kid.stdin.as_mut().unwrap();
    stdin
        .write_all(&((MAX_FRAME_BYTES as u32) + 1).to_le_bytes())
        .unwrap();
    stdin.flush().unwrap();
    kid.exits_within(Duration::from_secs(2));
    assert!(kid.next().is_none());

    let mut kid = Kid::spawn();
    kid.send(&start_of(NATIVE_SPIN, 30_000));
    assert!(matches!(kid.msg(), VmMessage::Started { .. }));
    let stdin = kid.stdin.as_mut().unwrap();
    stdin.write_all(&(20u32 << 20).to_le_bytes()).unwrap();
    stdin.flush().unwrap();
    let took = kid.exits_within(Duration::from_secs(2));
    assert!(took < Duration::from_millis(200), "{took:?}");

    // JSON that is not a frame, and a second start.
    for bad in [&b"{\"nope\":1}"[..], &b"not json"[..]] {
        let mut kid = Kid::spawn();
        kid.send(&start_of(NATIVE_SPIN, 30_000));
        assert!(matches!(kid.msg(), VmMessage::Started { .. }));
        let stdin = kid.stdin.as_mut().unwrap();
        stdin.write_all(&(bad.len() as u32).to_le_bytes()).unwrap();
        stdin.write_all(bad).unwrap();
        stdin.flush().unwrap();
        kid.exits_within(Duration::from_secs(2));
    }
    let mut kid = Kid::spawn();
    kid.send(&start_of(NATIVE_SPIN, 30_000));
    assert!(matches!(kid.msg(), VmMessage::Started { .. }));
    kid.send(&start_of("return 1", 30_000));
    kid.exits_within(Duration::from_secs(2));
}

#[test]
fn watchdog_exits_past_compute_limit() {
    let mut kid = Kid::spawn();
    let begun = Instant::now();
    kid.send(&start_of(NATIVE_SPIN, 500));
    assert!(matches!(kid.msg(), VmMessage::Started { .. }));
    kid.exits_within(Duration::from_secs(5));
    let took = begun.elapsed();
    let due = Duration::from_millis(500 + CODEMODE_WATCHDOG_MARGIN_MS);
    assert!(took >= due, "{took:?}");
    assert!(took < due + Duration::from_millis(500), "{took:?}");
    // No `exited`: the run did not end, the process did.
    assert!(kid.next().is_none());
}

#[test]
fn watchdog_does_not_count_waits() {
    // 3 s waiting on a call with a 500 ms limit: the watchdog leaves the child alone.
    let mut kid = Kid::spawn();
    kid.send(&start_of("return (await tools.echo(7)) + 1;", 500));
    assert!(matches!(kid.msg(), VmMessage::Started { .. }));
    let VmMessage::Call { id, args, .. } = kid.msg() else {
        panic!("expected a call");
    };
    assert!(matches!(kid.msg(), VmMessage::Idle { .. }));
    std::thread::sleep(Duration::from_secs(3));
    kid.send(&HostFrame::Reply(VmReply {
        id,
        ok: true,
        payload: args,
        seq: Some(1),
        now: None,
        properties: None,
    }));
    assert!(matches!(kid.msg(), VmMessage::Done { ok: true, value: Some(v), .. } if v == "8"));
    assert!(matches!(kid.next(), Some(ChildFrame::Exited { .. })));
}

#[test]
fn oversized_message_becomes_a_crash() {
    // One text() item of 4 Mi control characters: under the prelude's output cap (16 Mi
    // characters), but 24 MiB once each is escaped as `\u0001`, over a frame.
    let mut kid = Kid::spawn();
    kid.send(&start_of(
        "text('\\x01'.repeat(4 << 20)); return 1;",
        30_000,
    ));
    assert!(matches!(kid.msg(), VmMessage::Started { .. }));
    let VmMessage::Crash { message } = kid.msg() else {
        panic!("expected a crash");
    };
    assert!(
        message.starts_with("RangeError: the script sent the host too much: the output message is"),
        "{message}"
    );
    assert!(matches!(kid.next(), Some(ChildFrame::Exited { .. })));
    assert!(kid.next().is_none());
}

#[test]
fn messages_up_to_the_vm_caps_fit_a_frame() {
    // About 5 MiB of store writes (five deleted 1 MiB keys, which the prelude does not count;
    // under the 8 MiB writes cap), and one 5 Mi-character text() item (under the prelude's
    // 16 Mi): both legal, and both over the old 4 MiB frame.
    let mut kid = Kid::spawn();
    kid.send(&start_of(
        "text('x'.repeat(5 << 20)); const k = 'k'.repeat(1 << 20); for (let i = 0; i < 5; i++) store(k + i, undefined); return 1;",
        30_000,
    ));
    assert!(matches!(kid.msg(), VmMessage::Started { .. }));
    let VmMessage::Output { .. } = kid.msg() else {
        panic!("expected the output");
    };
    let VmMessage::Done {
        ok: true, writes, ..
    } = kid.msg()
    else {
        panic!("expected done");
    };
    let writes = writes.unwrap();
    assert!(writes.len() > 5 << 20, "{}", writes.len());
    assert!(matches!(kid.next(), Some(ChildFrame::Exited { .. })));
}
