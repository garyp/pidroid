//! A codemode script's VM in a process of its own (plan 2c Task 1b): the core's
//! [`CodemodeProcess`] over the desktop [`ChildSpawner`] (the `pidroid-codemode` binary of the
//! `pidroid-codemode` crate, which `cargo test -p pidroid-codemode` or a workspace build puts in
//! `target/<profile>`; `scripts/test.sh` builds it first).
//!
//! Native work cannot be interrupted inside QuickJS (spike record P5), so Stop, the compute limit
//! and a breach kill the process; an unexplained death re-runs the script once in a fresh child.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pidroid_core::codemode::wire::{
    compute_timeout_message, encode_frame, ChildFrame, Deterministic, VmCallTarget, VmLimits,
    VmMessage, VmOutputItem, VmReply, VmStart, VmTool, CODEMODE_CHILD_MEMORY_BYTES,
    MAX_CODEMODE_CALL_BYTES_PER_RUN, MAX_CODEMODE_FINGERPRINT_BYTES, MAX_CODEMODE_MESSAGE_BYTES,
    MAX_CODEMODE_WRITES_BYTES,
};
use pidroid_core::codemode::{
    ChildSpawner, CodemodeProcess, CodemodeSpawner, ProcessEvent, RunEnd, CHILD_EXE,
    STOPPED_UNEXPECTEDLY,
};

const STARTED_AT: f64 = 1_768_471_200_000.0;
const WAIT: Duration = Duration::from_secs(10);

fn spawner() -> Arc<dyn CodemodeSpawner> {
    let spawner = ChildSpawner::beside_current_exe();
    assert!(
        spawner.exe().is_file(),
        "{} is missing: build it with `cargo build -p pidroid-codemode` (scripts/test.sh does)",
        spawner.exe().display()
    );
    assert!(spawner.exe().ends_with(CHILD_EXE));
    Arc::new(spawner)
}

fn start_of(code: &str) -> VmStart {
    VmStart {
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
    }
}

fn run(code: &str, compute_ms: u64) -> CodemodeProcess {
    CodemodeProcess::start(spawner(), start_of(code), VmLimits::default(), compute_ms).unwrap()
}

/// Whether process `pid` still exists (a zombie, not yet reaped, counts).
fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// The next event, within [`WAIT`].
fn next(p: &CodemodeProcess) -> ProcessEvent {
    p.next_timeout(WAIT).expect("an event within 10 s")
}

fn message(p: &CodemodeProcess) -> VmMessage {
    match next(p) {
        ProcessEvent::Message(m) => m,
        ProcessEvent::End(end) => panic!("expected a message, the run ended: {end:?}"),
    }
}

/// The run's end, answering every call with its arguments (seq in order) on the way.
fn answer_until_end(p: &CodemodeProcess, seq: &mut u32) -> (Vec<VmMessage>, RunEnd) {
    let mut seen = Vec::new();
    loop {
        match next(p) {
            ProcessEvent::Message(m) => {
                if let VmMessage::Call { id, args, .. } = &m {
                    *seq += 1;
                    p.deliver(reply(*id, args.clone(), *seq));
                }
                seen.push(m);
            }
            ProcessEvent::End(end) => return (seen, end),
        }
    }
}

fn reply(id: u32, payload: Option<String>, seq: u32) -> VmReply {
    VmReply {
        id,
        ok: true,
        payload,
        seq: Some(seq),
        now: Some(STARTED_AT + 1000.0 * f64::from(seq)),
        properties: None,
    }
}

fn done_value(end: &RunEnd) -> Option<&str> {
    match end {
        RunEnd::Finished {
            message: VmMessage::Done {
                ok: true, value, ..
            },
            ..
        } => value.as_deref(),
        _ => None,
    }
}

#[test]
fn runs_a_script_in_a_child() {
    let p = run(
        "let n = 0; for (let i = 0; i < 3; i++) n += await tools.echo(i); return n;",
        30_000,
    );
    let pid = p.pid().unwrap();
    let mut seq = 0;
    let (seen, end) = answer_until_end(&p, &mut seq);
    assert_eq!(done_value(&end), Some("3"), "{end:?} {seen:?}");
    assert!(matches!(
        end,
        RunEnd::Finished {
            exhausted: false,
            ..
        }
    ));
    assert!(matches!(seen[0], VmMessage::Started { .. }));
    assert_eq!(seq, 3);
    assert!(!alive(pid), "the child is reaped once the run has ended");
    assert!(p.next_timeout(Duration::from_millis(50)).is_none());
}

#[test]
fn native_loops_end_at_compute_limit() {
    // Each loop's body is a C built-in that QuickJS cannot interrupt (spike record P5).
    let loops = [
        "const o = { a: 'x'.repeat(1 << 20), b: [1, 2, 3] }; for (;;) JSON.stringify(o);",
        "const s = 'a'.repeat(1 << 22); for (;;) s.indexOf('b');",
        "const s = 'a'.repeat(1 << 22); for (;;) s.slice(1);",
        "new Array(2**32-1).join('');",
        "new Array(2**32-1).reverse();",
        "new Array(2**32-1).copyWithin(0, 1);",
    ];
    for code in loops {
        let begun = Instant::now();
        let p = run(code, 1_000);
        let pid = p.pid().unwrap();
        let end = loop {
            if let ProcessEvent::End(end) = next(&p) {
                break end;
            }
        };
        let took = begun.elapsed();
        assert_eq!(
            end,
            RunEnd::Timeout {
                message: compute_timeout_message(1_000)
            },
            "{code}"
        );
        assert_eq!(
            compute_timeout_message(1_000),
            "Execution exceeded its compute time of 1000 ms"
        );
        assert!(took < Duration::from_millis(1_500), "{code}: {took:?}");
        assert!(!alive(pid), "{code}: the child is gone");
    }
}

#[test]
fn compute_clock_excludes_waits() {
    let p = run("const a = await tools.echo(41); return a + 1;", 1_000);
    let VmMessage::Started { .. } = message(&p) else {
        panic!("expected started");
    };
    let VmMessage::Call { id, args, .. } = message(&p) else {
        panic!("expected a call");
    };
    assert!(matches!(message(&p), VmMessage::Idle { .. }));
    std::thread::sleep(Duration::from_secs(3));
    p.deliver(reply(id, args, 1));
    let mut seq = 1;
    let (_, end) = answer_until_end(&p, &mut seq);
    assert_eq!(done_value(&end), Some("42"), "{end:?}");
}

#[test]
fn stop_kills_child_mid_native_call() {
    let p = run("new Array(2**32-1).join('');", 30_000);
    let pid = p.pid().unwrap();
    assert!(matches!(message(&p), VmMessage::Started { .. }));
    std::thread::sleep(Duration::from_millis(300));
    assert!(alive(pid));
    let begun = Instant::now();
    p.stop();
    while alive(pid) && begun.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(1));
    }
    let took = begun.elapsed();
    assert!(!alive(pid));
    assert!(took < Duration::from_millis(200), "{took:?}");
    assert_eq!(next(&p), ProcessEvent::End(RunEnd::Stopped));
    assert!(p.next_timeout(Duration::from_millis(50)).is_none());
}

/// A fake child: a shell script that `ChildSpawner` runs in place of `pidroid-codemode`.
fn fake_child(name: &str, script: &str) -> (tempfile::TempDir, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    (dir, path)
}

/// A spawner that notes each child's pid: a fake child may break the protocol, and so end the
/// run, before the test can ask the process for it.
struct Noting {
    inner: ChildSpawner,
    pids: std::sync::Mutex<Vec<u32>>,
}

impl CodemodeSpawner for Noting {
    fn spawn(&self) -> Result<pidroid_core::runtime_child::ChildProcess, String> {
        let child = self.inner.spawn()?;
        self.pids.lock().unwrap().extend(child.pid());
        Ok(child)
    }
}

/// Runs the fake child `script`: the run's end and the child's pid.
fn run_fake(name: &str, script: &str) -> (RunEnd, u32) {
    let (_dir, exe) = fake_child(name, script);
    let spawner = Arc::new(Noting {
        inner: ChildSpawner::new(&exe),
        pids: Default::default(),
    });
    let p = CodemodeProcess::start(
        spawner.clone(),
        start_of("return 1"),
        VmLimits::default(),
        30_000,
    )
    .unwrap();
    let ProcessEvent::End(end) = next(&p) else {
        panic!("{name}: expected the end");
    };
    let pids = spawner.pids.lock().unwrap().clone();
    assert_eq!(pids.len(), 1, "{name}");
    (end, pids[0])
}

#[test]
fn bad_frame_kills_child() {
    // The length of a 20 MiB frame (0x01400000, little-endian; the cap is 19 MiB), then its
    // bytes.
    let (end, pid) = run_fake(
        "big",
        "printf '\\000\\000\\100\\001'; exec /usr/bin/head -c 20971520 /dev/zero",
    );
    let RunEnd::Sandbox { message } = end else {
        panic!("expected a sandbox failure: {end:?}");
    };
    assert!(message.contains("20971520 bytes"), "{message}");
    assert!(!alive(pid));

    // A frame that is not a frame, and a message out of protocol.
    for (name, script) in [
        ("garbage", "printf '\\004\\000\\000\\000nope'; exec /bin/sleep 30"),
        (
            "unasked",
            // `exited` before any terminal message.
            "printf '\\050\\000\\000\\000{\"exited\":{\"exhausted\":false,\"polls\":0}}'; exec /bin/sleep 30",
        ),
    ] {
        let (end, pid) = run_fake(name, script);
        assert!(matches!(end, RunEnd::Sandbox { .. }), "{name}: {end:?}");
        assert!(!alive(pid), "{name}");
    }
}

/// Runs a fake child that sends `messages` and `exited` (then sleeps), ignoring every cap: what the run
/// forwarded, its end, and the child's pid.
fn run_messages(name: &str, messages: &[VmMessage]) -> (Vec<VmMessage>, RunEnd, u32) {
    let dir = tempfile::tempdir().unwrap();
    let frames = dir.path().join("frames");
    let mut bytes = Vec::new();
    for message in messages {
        bytes.extend(encode_frame(&ChildFrame::Msg(message.clone())).unwrap());
    }
    bytes.extend(
        encode_frame(&ChildFrame::Exited {
            exhausted: false,
            polls: 0,
        })
        .unwrap(),
    );
    std::fs::write(&frames, bytes).unwrap();
    let (_exe_dir, exe) = fake_child(
        name,
        &format!("/bin/cat '{}'; exec /bin/sleep 30", frames.display()),
    );
    let spawner = Arc::new(Noting {
        inner: ChildSpawner::new(&exe),
        pids: Default::default(),
    });
    let p = CodemodeProcess::start(
        spawner.clone(),
        start_of("return 1"),
        VmLimits::default(),
        30_000,
    )
    .unwrap();
    let mut forwarded = Vec::new();
    let end = loop {
        match next(&p) {
            ProcessEvent::Message(m) => forwarded.push(m),
            ProcessEvent::End(end) => break end,
        }
    };
    let pids = spawner.pids.lock().unwrap().clone();
    assert_eq!(pids.len(), 1, "{name}");
    (forwarded, end, pids[0])
}

fn started() -> VmMessage {
    VmMessage::Started {
        fingerprint: "f".into(),
    }
}

fn call(id: u32, args: String) -> VmMessage {
    VmMessage::Call {
        id,
        target: VmCallTarget::Tool,
        name: "echo".into(),
        args: Some(args),
    }
}

fn text(text: String) -> VmMessage {
    VmMessage::Output {
        item: VmOutputItem::Text {
            text,
            console: None,
        },
    }
}

fn done(value: &str, writes: &str, error: Option<String>) -> VmMessage {
    VmMessage::Done {
        ok: error.is_none(),
        value: error.is_none().then(|| value.into()),
        writes: error.is_none().then(|| writes.into()),
        error,
        during: None,
    }
}

/// A child that ignores the caps it should enforce: the message past one is not forwarded, the
/// child is killed and the run fails as a sandbox breach.
#[test]
fn caps_are_checked_again_in_the_core() {
    let mib = 1 << 20;
    let over = |n: usize| "x".repeat(n + 1);
    let calls: Vec<VmMessage> = std::iter::once(started())
        .chain((0..17).map(|id| call(id, "x".repeat(MAX_CODEMODE_MESSAGE_BYTES))))
        .collect();
    let items: Vec<VmMessage> = std::iter::once(started())
        .chain((0..100_001).map(|_| text("x".into())))
        .collect();
    // Each case: its messages, how many are forwarded, and the phrase its breach names.
    let cases: Vec<(&str, Vec<VmMessage>, usize, &str)> = vec![
        (
            "args",
            vec![started(), call(0, over(MAX_CODEMODE_MESSAGE_BYTES))],
            1,
            "its call's arguments is",
        ),
        // 16 MiB of arguments in all is allowed; the 17th call goes past it.
        (
            "args-per-run",
            calls,
            1 + MAX_CODEMODE_CALL_BYTES_PER_RUN / mib,
            "its calls' arguments total more than",
        ),
        (
            "value",
            vec![
                started(),
                done(&over(MAX_CODEMODE_MESSAGE_BYTES), "[]", None),
            ],
            1,
            "its return value is",
        ),
        (
            "error",
            vec![
                started(),
                done("", "", Some(over(MAX_CODEMODE_MESSAGE_BYTES))),
            ],
            1,
            "its error is",
        ),
        (
            "writes",
            vec![started(), done("1", &over(MAX_CODEMODE_WRITES_BYTES), None)],
            1,
            "its store writes is",
        ),
        // 9 Mi characters twice: past 16 Mi in all.
        (
            "output-chars",
            vec![
                started(),
                text("x".repeat(9 * mib)),
                text("x".repeat(9 * mib)),
            ],
            2,
            "its output is more than",
        ),
        (
            "output-items",
            items,
            1 + 100_000,
            "its output is more than",
        ),
        // Fields an honest VM sets only from the start or from a fixed set.
        (
            "call-name",
            vec![
                started(),
                VmMessage::Call {
                    id: 0,
                    target: VmCallTarget::Tool,
                    name: "not-given".into(),
                    args: None,
                },
            ],
            1,
            "a call to a Tool the script was not given",
        ),
        (
            "call-global",
            vec![
                started(),
                VmMessage::Call {
                    id: 0,
                    target: VmCallTarget::Global,
                    name: "echo".into(),
                    args: None,
                },
            ],
            1,
            "a call to a Global the script was not given",
        ),
        (
            "image-type",
            vec![
                started(),
                VmMessage::Output {
                    item: VmOutputItem::Image {
                        data: "iVBORw0KGg".into(),
                        mime_type: "image/svg+xml".into(),
                    },
                },
            ],
            1,
            "an image whose type is not one of",
        ),
        (
            "crash",
            vec![
                started(),
                VmMessage::Crash {
                    message: over(MAX_CODEMODE_MESSAGE_BYTES),
                },
            ],
            1,
            "its crash message is",
        ),
        (
            "fingerprint",
            vec![VmMessage::Started {
                fingerprint: over(MAX_CODEMODE_FINGERPRINT_BYTES),
            }],
            0,
            "its fingerprint is",
        ),
    ];
    for (name, messages, forwarded_count, phrase) in cases {
        let (forwarded, end, pid) = run_messages(name, &messages);
        let RunEnd::Sandbox { message } = &end else {
            panic!("{name}: expected a sandbox failure: {end:?}");
        };
        assert!(
            message.starts_with("the script's process broke the protocol: ")
                && message.contains(phrase),
            "{name}: {message}"
        );
        assert_eq!(forwarded.len(), forwarded_count, "{name}");
        assert_eq!(forwarded[..], messages[..forwarded_count], "{name}");
        assert!(!alive(pid), "{name}");
    }

    // Exactly at the caps, a run finishes.
    let (forwarded, end, _) = run_messages(
        "at-caps",
        &[
            VmMessage::Started {
                fingerprint: "f".repeat(MAX_CODEMODE_FINGERPRINT_BYTES),
            },
            call(0, "x".repeat(MAX_CODEMODE_MESSAGE_BYTES)),
            VmMessage::Output {
                item: VmOutputItem::Image {
                    data: "R0lGODlh".into(),
                    mime_type: "image/gif".into(),
                },
            },
            done(
                &"x".repeat(MAX_CODEMODE_MESSAGE_BYTES),
                &"x".repeat(MAX_CODEMODE_WRITES_BYTES),
                None,
            ),
        ],
    );
    assert_eq!(forwarded.len(), 3);
    assert!(
        matches!(
            end,
            RunEnd::Finished {
                message: VmMessage::Done { ok: true, .. },
                ..
            }
        ),
        "{end:?}"
    );
}

/// A store save near the writes cap (5 MiB of deletions of long keys) is legal, and its frame
/// fits.
#[test]
fn a_5_mib_store_save_finishes() {
    let p = run(
        "text('x'.repeat(5 << 20)); const k = 'k'.repeat(1 << 20); \
         for (let i = 0; i < 5; i++) store(k + i, undefined); return 1;",
        30_000,
    );
    let mut seq = 0;
    let (seen, end) = answer_until_end(&p, &mut seq);
    assert!(
        matches!(&seen[1], VmMessage::Output { item: VmOutputItem::Text { text, .. } } if text.len() == 5 << 20)
    );
    let RunEnd::Finished {
        message: VmMessage::Done {
            ok: true, writes, ..
        },
        ..
    } = &end
    else {
        panic!("{end:?}");
    };
    assert!(writes.as_ref().unwrap().len() > 5 << 20);
}

fn sigkill(pid: u32) {
    // SAFETY: a plain kill(2) on a child this test started.
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
}

#[test]
fn respawn_replays_without_repeating_calls() {
    let p = run(
        "let n = 0; for (let i = 1; i <= 4; i++) { text('call ' + i); n += await tools.echo(i); } return n;",
        30_000,
    );
    let first = p.pid().unwrap();
    let mut seq = 0;
    let mut calls = Vec::new();
    let mut outputs = 0;
    // Answer the first call; kill the child once the second has arrived, before answering it.
    let pending = loop {
        match message(&p) {
            VmMessage::Call { id, args, .. } => {
                calls.push(args.clone());
                if calls.len() == 2 {
                    break (id, args);
                }
                seq += 1;
                p.deliver(reply(id, args, seq));
            }
            VmMessage::Output { .. } => outputs += 1,
            _ => {}
        }
    };
    sigkill(first);
    // Answered while the fresh child replays: it goes after the recorded results.
    seq += 1;
    p.deliver(reply(pending.0, pending.1, seq));
    let (rest, end) = answer_until_end(&p, &mut seq);
    for m in &rest {
        match m {
            VmMessage::Call { args, .. } => calls.push(args.clone()),
            VmMessage::Output { .. } => outputs += 1,
            VmMessage::Started { .. } => panic!("started forwarded twice"),
            _ => {}
        }
    }
    assert_eq!(done_value(&end), Some("10"), "{end:?} {rest:?}");
    let args: Vec<_> = calls.iter().map(|a| a.as_deref().unwrap()).collect();
    assert_eq!(args, ["1", "2", "3", "4"], "each call once");
    assert_eq!(outputs, 4, "each output once");
    assert!(!alive(first));
}

#[test]
fn second_death_fails_sandbox() {
    let p = run(
        "const a = await tools.echo(1); return (await tools.echo(a)) + 1;",
        30_000,
    );
    let first = p.pid().unwrap();
    assert!(matches!(message(&p), VmMessage::Started { .. }));
    let VmMessage::Call { id, args, .. } = message(&p) else {
        panic!("expected a call");
    };
    sigkill(first);
    // The fresh child takes over.
    let begun = Instant::now();
    let second = loop {
        match p.pid() {
            Some(pid) if pid != first => break pid,
            _ if begun.elapsed() > WAIT => panic!("no fresh child"),
            _ => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    p.deliver(reply(id, args, 1));
    // The first child's `idle` may come first; then the fresh child's next call.
    while !matches!(message(&p), VmMessage::Call { .. }) {}
    assert_eq!(p.pid(), Some(second));
    sigkill(second);
    let end = loop {
        if let ProcessEvent::End(end) = next(&p) {
            break end;
        }
    };
    assert_eq!(
        end,
        RunEnd::Sandbox {
            message: STOPPED_UNEXPECTEDLY.into()
        }
    );
    assert_eq!(
        STOPPED_UNEXPECTEDLY,
        "the script's process stopped unexpectedly"
    );
    assert!(!alive(first) && !alive(second));
}

#[test]
fn rlimit_as_applied() {
    let p = run("await tools.echo(1); return 1;", 30_000);
    let pid = p.pid().unwrap();
    assert!(matches!(message(&p), VmMessage::Started { .. }));
    let limits = std::fs::read_to_string(format!("/proc/{pid}/limits")).unwrap();
    let line = limits
        .lines()
        .find(|l| l.starts_with("Max address space"))
        .unwrap();
    let fields: Vec<_> = line.split_whitespace().collect();
    let want = CODEMODE_CHILD_MEMORY_BYTES.to_string();
    assert_eq!(&fields[3..5], [want.as_str(), want.as_str()], "{line}");
    assert_eq!(CODEMODE_CHILD_MEMORY_BYTES, 512 << 20);
    p.stop();
}

#[test]
fn two_scripts_two_processes() {
    let a = run("return await tools.echo('a');", 30_000);
    let b = run("return await tools.echo('b');", 30_000);
    let (pa, pb) = (a.pid().unwrap(), b.pid().unwrap());
    assert_ne!(pa, pb);
    assert_ne!(pa, std::process::id());
    let (mut sa, mut sb) = (0, 0);
    let (_, ea) = answer_until_end(&a, &mut sa);
    let (_, eb) = answer_until_end(&b, &mut sb);
    assert_eq!(done_value(&ea), Some("\"a\""));
    assert_eq!(done_value(&eb), Some("\"b\""));
    assert!(!alive(pa) && !alive(pb));
}

#[test]
fn dropping_the_process_kills_the_child() {
    let p = run("new Array(2**32-1).join('');", 30_000);
    let pid = p.pid().unwrap();
    assert!(matches!(message(&p), VmMessage::Started { .. }));
    drop(p);
    assert!(!alive(pid));
}

#[test]
fn budget_trip_reports_exhausted() {
    let limits = VmLimits {
        interrupt_budget: 2_000,
        ..VmLimits::default()
    };
    let p = CodemodeProcess::start(spawner(), start_of("for (;;) {}"), limits, 30_000).unwrap();
    let mut seq = 0;
    let (_, end) = answer_until_end(&p, &mut seq);
    let RunEnd::Finished {
        message: VmMessage::Crash { .. },
        exhausted: true,
        polls,
    } = end
    else {
        panic!("{end:?}");
    };
    assert_eq!(polls, 2_001);
}

/// Answers calls until the `n`th arrives (`payload(seq)` for each answer); that call's id.
fn call_number(p: &CodemodeProcess, n: usize, payload: impl Fn(u32) -> Option<String>) -> u32 {
    let mut seq = 0;
    loop {
        if let VmMessage::Call { id, .. } = message(p) {
            if seq as usize + 1 == n {
                return id;
            }
            seq += 1;
            p.deliver(reply(id, payload(seq), seq));
        }
    }
}

#[test]
fn rerun_that_differs_fails_sandbox() {
    // Execute mode (no determinism): the re-run's output differs from the first.
    let mut start = start_of("text(String(Math.random())); await tools.echo(1); return 1;");
    start.deterministic = None;
    let p = CodemodeProcess::start(spawner(), start, VmLimits::default(), 30_000).unwrap();
    let first = p.pid().unwrap();
    call_number(&p, 1, |_| None);
    sigkill(first);
    let end = loop {
        if let ProcessEvent::End(end) = next(&p) {
            break end;
        }
    };
    assert_eq!(
        end,
        RunEnd::Sandbox {
            message: STOPPED_UNEXPECTEDLY.into()
        }
    );
    assert!(!alive(first));
}

#[test]
fn record_over_32_mib_is_not_rerun() {
    // Ten results of 3.5 MB: the record passes 32 MiB, so a death cannot be re-run.
    let big = format!("\"{}\"", "x".repeat(3_500_000));
    let p = run(
        "for (let i = 0; i < 20; i++) await tools.echo(i); return 1;",
        30_000,
    );
    let first = p.pid().unwrap();
    call_number(&p, 11, |_| Some(big.clone()));
    sigkill(first);
    let end = loop {
        if let ProcessEvent::End(end) = next(&p) {
            break end;
        }
    };
    assert_eq!(
        end,
        RunEnd::Sandbox {
            message: STOPPED_UNEXPECTEDLY.into()
        }
    );
}
