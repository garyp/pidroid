//! The codemode VM (plan 2c Task 1, the spike): upstream pi-codemode 1.12.0's prelude on a native
//! rquickjs VM with upstream's deterministic semantics.
//!
//! The ported cases follow upstream's `packages/codemode/test/deterministic.test.ts` (pi repo
//! `cf8c2dc`) L108–366, one test per `it`. Upstream drives them through `CodemodeSandboxBase.start()`
//! (`dist/runtime/execution.js`), which A′ keeps unmodified on the host side; these tests drive the
//! VM half (`vm.js` `startVm` plus `inline.js`'s interrupt accounting) that PiDroid ports to Rust.
//! Where an upstream assertion is made by the host (`execution.js` `deliver()` L186–200, `start()`
//! L455–462, `run.finished`, `result.calls`), the test says so and checks what the VM itself does
//! with the same input.

use std::collections::BTreeMap;
use std::process::Command;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use pidroid_codemode::vm::{
    fingerprint, prelude_hash, spawn_vm, Deterministic, VmCallTarget, VmDuring, VmGlobal, VmLimits,
    VmMessage, VmOutputItem, VmReply, VmSession, VmStart, VmTool, CODEMODE_HEAP_BYTES,
    CODEMODE_INTERRUPT_BUDGET, CODEMODE_STACK_BYTES, MAX_CODEMODE_CALL_BYTES_PER_RUN,
    MAX_CODEMODE_MESSAGE_BYTES, MAX_CODEMODE_WRITES_BYTES, PIDROID_DETERMINISTIC_VERSION,
};
use serde_json::{json, Value};

/// `Date.UTC(2026, 0, 15, 10, 0, 0)` (deterministic.test.ts L48).
const STARTED_AT: f64 = 1_768_471_200_000.0;
/// The first two `Math.random()` values with seed 0 (deterministic.test.ts L407).
const PINNED_SEED_ZERO: [f64; 2] = [0.6711372530266764, 0.7258461452833667];
/// The first `Math.random()` with seed 1 (deterministic.test.ts L410).
const PINNED_FIRST_RANDOM: f64 = 0.34227450605335275;
/// FNV-1a (UTF-16 code units, as `vm.js` L46–54 computes `PRELUDE_HASH`) of pi-codemode 1.12.0's
/// `PRELUDE_SOURCE`, computed with Node from `dist/runtime/prelude-source.js`.
const UPSTREAM_PRELUDE_HASH: &str = "2b8d5cf1";

const WAIT: Duration = Duration::from_secs(20);

/// What a test's host answers a call with.
enum Answer {
    Ok(Option<String>),
    Err {
        message: String,
        properties: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
struct Call {
    id: u32,
    target: VmCallTarget,
    name: String,
    args: Option<String>,
}

struct Opts {
    started_at: f64,
    seed: u32,
    deterministic: bool,
    tools: Vec<VmTool>,
    globals: Vec<VmGlobal>,
    memory_limit_bytes: Option<usize>,
    limits: VmLimits,
    answer: Box<dyn Fn(&Call) -> Answer>,
}

fn tool(name: &str) -> VmTool {
    VmTool {
        name: name.into(),
        js_name: name.into(),
        description: String::new(),
    }
}

impl Default for Opts {
    fn default() -> Self {
        Self {
            started_at: STARTED_AT,
            seed: 1,
            deterministic: true,
            tools: vec![tool("echo"), tool("wait")],
            globals: Vec::new(),
            memory_limit_bytes: None,
            limits: VmLimits::default(),
            // Upstream's default answer: the call's own argument (deterministic.test.ts L72).
            answer: Box::new(|call| Answer::Ok(call.args.clone())),
        }
    }
}

/// Upstream's `start()` (deterministic.test.ts L62–98) as a host of the VM: every call but `wait`
/// is answered at once as result number 1, 2, ... with the clock at `STARTED_AT + 1000 * seq`.
/// Like upstream's host, it stops recording at the first terminal message (`done` or `crash`)
/// and stops the VM then.
struct Run {
    session: VmSession,
    rx: Receiver<VmMessage>,
    seq: u32,
    answer: Box<dyn Fn(&Call) -> Answer>,
    calls: Vec<Call>,
    idles: Vec<(u32, u32)>,
    events: Vec<String>,
    output: Vec<VmOutputItem>,
    fingerprint: Option<String>,
    terminal: Option<VmMessage>,
}

impl Run {
    fn start(code: &str, opts: Opts) -> Run {
        let (tx, rx) = channel();
        let start = VmStart {
            code: code.into(),
            tools: opts.tools,
            globals: opts.globals,
            pending_namespaces: vec![],
            memory_limit_bytes: opts.memory_limit_bytes,
            store: BTreeMap::new(),
            deterministic: opts.deterministic.then_some(Deterministic {
                started_at: opts.started_at,
                seed: opts.seed,
            }),
        };
        let session = spawn_vm(
            start,
            opts.limits,
            Box::new(move |m| {
                let _ = tx.send(m);
            }),
        )
        .expect("spawn_vm");
        Run {
            session,
            rx,
            seq: 0,
            answer: opts.answer,
            calls: Vec::new(),
            idles: Vec::new(),
            events: Vec::new(),
            output: Vec::new(),
            fingerprint: None,
            terminal: None,
        }
    }

    /// Handles the next message, waiting up to `wait` for it. False if none came.
    fn step(&mut self, wait: Duration) -> bool {
        let Ok(message) = self.rx.recv_timeout(wait) else {
            return false;
        };
        if self.terminal.is_some() {
            return true;
        }
        match message {
            VmMessage::Started { fingerprint } => {
                self.fingerprint = Some(fingerprint);
                self.events.push("started".into());
            }
            VmMessage::Call {
                id,
                target,
                name,
                args,
            } => {
                let call = Call {
                    id,
                    target,
                    name,
                    args,
                };
                self.events.push(format!("call {id}"));
                if call.name != "wait" {
                    self.seq += 1;
                    let reply = match (self.answer)(&call) {
                        Answer::Ok(payload) => VmReply {
                            id,
                            ok: true,
                            payload,
                            seq: Some(self.seq),
                            now: Some(STARTED_AT + 1000.0 * f64::from(self.seq)),
                            properties: None,
                        },
                        Answer::Err {
                            message,
                            properties,
                        } => VmReply {
                            id,
                            ok: false,
                            payload: Some(message),
                            seq: Some(self.seq),
                            now: Some(STARTED_AT + 1000.0 * f64::from(self.seq)),
                            properties,
                        },
                    };
                    self.session.deliver(reply);
                }
                self.calls.push(call);
            }
            VmMessage::Idle { seq, issued } => {
                self.idles.push((seq, issued));
                self.events.push(format!("idle {seq}"));
            }
            VmMessage::Output { item } => self.output.push(item),
            terminal @ (VmMessage::Done { .. } | VmMessage::Crash { .. }) => {
                self.terminal = Some(terminal);
                // The host stops the VM on its terminal message (remote.js `end`).
                self.session.stop();
            }
        }
        true
    }

    fn pump_until(&mut self, done: impl Fn(&Run) -> bool) {
        let deadline = Instant::now() + WAIT;
        while !done(self) {
            assert!(
                Instant::now() < deadline,
                "condition not reached; events {:?}, terminal {:?}",
                self.events,
                self.terminal
            );
            self.step(Duration::from_millis(50));
        }
    }

    fn finish(mut self) -> Run {
        self.pump_until(|r| r.terminal.is_some());
        self
    }

    /// The script's value of an `ok` done, parsed.
    fn value(&self) -> Value {
        match &self.terminal {
            Some(VmMessage::Done {
                ok: true, value, ..
            }) => value
                .as_deref()
                .map(|v| serde_json::from_str(v).expect("value is JSON"))
                .unwrap_or(Value::Null),
            other => panic!(
                "expected an ok done, got {other:?}; output {:?}",
                self.output
            ),
        }
    }

    /// The script error of a failed done, parsed.
    fn error(&self) -> Value {
        match &self.terminal {
            Some(VmMessage::Done {
                ok: false, error, ..
            }) => serde_json::from_str(error.as_deref().expect("error")).expect("error is JSON"),
            other => panic!("expected a failed done, got {other:?}"),
        }
    }

    fn during(&self) -> Option<VmDuring> {
        match &self.terminal {
            Some(VmMessage::Done { during, .. }) => *during,
            other => panic!("expected a done, got {other:?}"),
        }
    }

    fn texts(&self) -> Vec<String> {
        self.output
            .iter()
            .map(|item| match item {
                VmOutputItem::Text { text, .. } => text.clone(),
                VmOutputItem::Image { .. } => "<image>".into(),
            })
            .collect()
    }

    fn deliver(&self, seq: u32, now: f64, id: u32, payload: Option<&str>) {
        self.session.deliver(VmReply {
            id,
            ok: true,
            payload: payload.map(str::to_string),
            seq: Some(seq),
            now: Some(now),
            properties: None,
        });
    }
}

fn run(code: &str) -> Run {
    Run::start(code, Opts::default()).finish()
}

fn run_with(code: &str, opts: Opts) -> Run {
    Run::start(code, opts).finish()
}

fn args_of(call: &Call) -> Value {
    serde_json::from_str(call.args.as_deref().expect("args")).expect("args are JSON")
}

// ---- P1: the prelude, unmodified ----

#[test]
fn prelude_is_upstream_1_11_0_unmodified() {
    assert_eq!(prelude_hash(), UPSTREAM_PRELUDE_HASH);
    let limits = VmLimits::default();
    assert_eq!(limits.interrupt_budget, CODEMODE_INTERRUPT_BUDGET);
    assert_eq!(limits.heap_bytes, CODEMODE_HEAP_BYTES);
    assert_eq!(limits.stack_bytes, CODEMODE_STACK_BYTES);
    let print = fingerprint(&limits);
    assert!(
        print.contains(&format!("prelude {UPSTREAM_PRELUDE_HASH}")),
        "{print}"
    );
    assert!(
        print.contains(&format!("deterministic {PIDROID_DETERMINISTIC_VERSION}")),
        "{print}"
    );
}

#[test]
fn messages_are_upstreams_protocol_json() {
    let call = VmMessage::Call {
        id: 1,
        target: VmCallTarget::Global,
        name: "search".into(),
        args: None,
    };
    assert_eq!(
        serde_json::to_value(&call).unwrap(),
        json!({"type": "call", "id": 1, "target": "global", "name": "search"})
    );
    let done = VmMessage::Done {
        ok: true,
        value: None,
        writes: Some("[]".into()),
        error: None,
        during: Some(VmDuring { seq: 2, issued: 3 }),
    };
    assert_eq!(
        serde_json::to_value(&done).unwrap(),
        json!({"type": "done", "ok": true, "writes": "[]", "during": {"seq": 2, "issued": 3}})
    );
    let image = VmMessage::Output {
        item: VmOutputItem::Image {
            data: "AA==".into(),
            mime_type: "image/png".into(),
        },
    };
    assert_eq!(
        serde_json::to_value(&image).unwrap(),
        json!({"type": "output", "item": {"type": "image", "data": "AA==", "mimeType": "image/png"}})
    );
    let reply: VmReply = serde_json::from_value(
        json!({"type": "result", "id": 3, "ok": false, "payload": "no", "seq": 1, "now": 5.5, "properties": "{}"}),
    )
    .unwrap();
    assert_eq!(reply.id, 3);
    assert_eq!(reply.now, Some(5.5));
    assert_eq!(
        serde_json::to_value(&reply).unwrap()["type"],
        json!("result")
    );
    let start: VmStart = serde_json::from_value(json!({
        "code": "return 1",
        "tools": [{"name": "my-tool", "jsName": "my_tool", "description": "d"}],
        "globals": [{"name": "search", "spread": true}],
        "store": {"k": "1"},
        "deterministic": {"startedAt": STARTED_AT, "seed": 7}
    }))
    .unwrap();
    assert_eq!(start.tools[0].js_name, "my_tool");
    assert_eq!(start.memory_limit_bytes, None);
    assert_eq!(start.deterministic.unwrap().seed, 7);
}

// ---- P2: upstream's deterministic cases (deterministic.test.ts L108–366) ----

/// L108.
#[test]
fn same_calls_and_output_for_same_start_seed_results() {
    let code = r#"
        const values = [Date.now(), performance.now(), Math.random(), Math.random(), new Date().toISOString()];
        const first = await tools.echo(values);
        text(JSON.stringify([Date.now(), performance.now(), Math.random()]));
        return await tools.echo(first.concat(Math.random()));
    "#;
    let one = run(code);
    let two = run(code);
    assert_eq!(one.terminal, two.terminal);
    assert_eq!(one.calls, two.calls);
    assert_eq!(one.output, two.output);
    let first = args_of(&one.calls[0]);
    assert_eq!(first[0], json!(STARTED_AT as i64));
    assert_eq!(first[1], json!(0));
    assert_eq!(first[4], json!("2026-01-15T10:00:00.000Z"));
    let printed: Value = serde_json::from_str(&one.texts()[0]).unwrap();
    assert_eq!(printed[0], json!(STARTED_AT as i64 + 1000));
    assert_eq!(printed[1], json!(1000));
    let random = first[2].as_f64().unwrap();
    assert_eq!(random, PINNED_FIRST_RANDOM);

    // The seed decides the random values, not the start time.
    let later = run_with(
        code,
        Opts {
            started_at: STARTED_AT + 5000.0,
            ..Opts::default()
        },
    );
    let reseeded = run_with(
        code,
        Opts {
            seed: 2,
            ..Opts::default()
        },
    );
    assert_eq!(args_of(&later.calls[0])[2].as_f64(), Some(random));
    assert_ne!(args_of(&reseeded.calls[0])[2].as_f64(), Some(random));
    let zero = run_with(
        "return [Math.random(), Math.random()]",
        Opts {
            seed: 0,
            ..Opts::default()
        },
    );
    assert_eq!(zero.value(), json!(PINNED_SEED_ZERO));
}

/// L148, the part the VM decides: UTC and no `WeakRef`/`FinalizationRegistry` in deterministic
/// mode; every intrinsic in `execute()` (non-deterministic) mode. The host-timezone half runs in
/// `layer_is_timezone_independent` (child processes under `TZ=Asia/Kolkata` and others).
#[test]
fn no_weakref_or_finalization_registry() {
    let code = "return [new Date(0).getHours(), new Date(0).getTimezoneOffset(), typeof WeakRef, typeof FinalizationRegistry]";
    assert_eq!(run(code).value(), json!([0, 0, "undefined", "undefined"]));
    let execute = run_with(
        "return [typeof WeakRef, typeof FinalizationRegistry]",
        Opts {
            deterministic: false,
            ..Opts::default()
        },
    );
    assert_eq!(execute.value(), json!(["function", "function"]));
}

/// L159.
#[test]
fn applies_results_in_seq_order() {
    let mut r = Run::start(
        r#"const order = [];
        await Promise.all([tools.wait("a").then(() => order.push("a")), tools.wait("b").then(() => order.push("b"))]);
        return order;"#,
        Opts::default(),
    );
    r.pump_until(|r| r.calls.len() == 2 && r.idles.len() == 1);
    let (a, b) = (r.calls[0].id, r.calls[1].id);
    // b is result 1 and a result 2, but a arrives first.
    r.deliver(2, STARTED_AT + 2000.0, a, Some("null"));
    r.deliver(1, STARTED_AT + 1000.0, b, Some("null"));
    let r = r.finish();
    assert_eq!(r.value(), json!(["b", "a"]));
    // No idle after the last result: the script finished in that drain, and the host stopped the VM.
    assert_eq!(r.idles, vec![(0, 2), (1, 2)]);
}

/// L180.
#[test]
fn fingerprint_before_any_call_and_idle_counts() {
    let mib64 = Opts {
        memory_limit_bytes: Some(64 * 1024 * 1024),
        ..Opts::default()
    };
    let r = run_with(
        "await tools.echo(1); await Promise.all([tools.echo(2), tools.echo(3)]);",
        mib64,
    );
    assert!(matches!(r.terminal, Some(VmMessage::Done { ok: true, .. })));
    assert_eq!(r.events[..3], ["started", "call 1", "idle 0"]);
    assert_eq!(r.idles, vec![(0, 1), (1, 3), (2, 3)]);
    let calls: Vec<_> = r
        .calls
        .iter()
        .map(|c| (c.id, c.target, c.name.as_str(), c.args.as_deref()))
        .collect();
    assert_eq!(
        calls,
        vec![
            (1, VmCallTarget::Tool, "echo", Some("1")),
            (2, VmCallTarget::Tool, "echo", Some("2")),
            (3, VmCallTarget::Tool, "echo", Some("3")),
        ]
    );
    let print = r.fingerprint.clone().unwrap();
    println!("fingerprint: {print}");
    let pattern = format!(
        "pidroid-native rquickjs 0.15.0, quickjs-ng 0.18.0, prelude {UPSTREAM_PRELUDE_HASH}, layer "
    );
    assert!(print.starts_with(&pattern), "{print}");
    assert!(
        print.ends_with(&format!(
            ", deterministic 1, stack {CODEMODE_STACK_BYTES}, heap 67108864, budget {CODEMODE_INTERRUPT_BUDGET}"
        )),
        "{print}"
    );
    assert_eq!(
        print,
        fingerprint(&VmLimits {
            heap_bytes: 64 * 1024 * 1024,
            ..VmLimits::default()
        })
    );

    let same = run_with(
        "return 1",
        Opts {
            memory_limit_bytes: Some(64 * 1024 * 1024),
            ..Opts::default()
        },
    );
    let other = run_with(
        "return 1",
        Opts {
            memory_limit_bytes: Some(32 * 1024 * 1024),
            ..Opts::default()
        },
    );
    assert_eq!(same.fingerprint.as_deref(), Some(print.as_str()));
    assert_ne!(other.fingerprint.as_deref(), Some(print.as_str()));
}

/// L209. `result.calls` (status `error`) is recorded by the host (`execution.js` `forwardCall`).
#[test]
fn globals_numbered_with_tools_errors_reject() {
    let r = run_with(
        r#"const found = await search("x", 2);
        try { await tools.echo("fail"); } catch (error) { text(error.message); }
        return found;"#,
        Opts {
            globals: vec![VmGlobal {
                name: "search".into(),
                spread: true,
            }],
            answer: Box::new(|call| {
                if call.args.as_deref() == Some("\"fail\"") {
                    Answer::Err {
                        message: "no".into(),
                        properties: None,
                    }
                } else if call.name == "search" {
                    Answer::Ok(Some("[\"found\"]".into()))
                } else {
                    Answer::Ok(call.args.clone())
                }
            }),
            ..Opts::default()
        },
    );
    assert_eq!(
        r.calls[0],
        Call {
            id: 1,
            target: VmCallTarget::Global,
            name: "search".into(),
            args: Some("[\"x\",2]".into()),
        }
    );
    assert_eq!(r.value(), json!(["found"]));
    assert_eq!(r.texts(), vec!["no"]);
    assert_eq!((r.calls[1].id, r.calls[1].target), (2, VmCallTarget::Tool));
    assert_eq!(r.calls[1].name, "echo");
    // Calls to globals count as issued calls too.
    assert_eq!(r.idles[..2], [(0, 1), (1, 2)]);
}

/// L236. Refusing a clock value that is not finite is the host's (`execution.js` L189–190); the
/// VM itself never lets such a value move its clock (`vm.js` L175), nor one behind the run's.
#[test]
fn clock_monotonic_rejects_non_finite() {
    let code =
        "const before = Date.now(); await tools.wait(1); return [before, Date.now(), performance.now()]";
    for now in [STARTED_AT - 2000.0, f64::NAN, f64::INFINITY] {
        let mut r = Run::start(code, Opts::default());
        r.pump_until(|r| r.calls.len() == 1);
        // A resumed host whose clock is behind the run's start, or a value that is not a clock.
        r.deliver(1, now, 1, Some("null"));
        let r = r.finish();
        assert_eq!(
            r.value(),
            json!([STARTED_AT as i64, STARTED_AT as i64, 0]),
            "now {now}"
        );
    }
}

/// L249.
#[test]
fn reports_result_processing_at_end() {
    let returned = run("await tools.echo(1); return await tools.echo(2)");
    let thrown =
        run("await tools.echo(1); await Promise.all([tools.echo(2), tools.echo(3)]); throw new Error('x')");
    let first = run("return 1");
    assert_eq!(returned.value(), json!(2));
    assert_eq!(returned.during(), Some(VmDuring { seq: 2, issued: 2 }));
    assert_eq!(thrown.error()["message"], json!("x"));
    assert_eq!(thrown.during(), Some(VmDuring { seq: 3, issued: 3 }));
    assert_eq!(first.during(), Some(VmDuring { seq: 0, issued: 0 }));
    let execute = run_with(
        "return 1",
        Opts {
            deterministic: false,
            ..Opts::default()
        },
    );
    assert_eq!(execute.value(), json!(1));
    assert_eq!(execute.during(), None);
}

/// L263. Upstream's host serializes an answer before recording anything (`execution.js`
/// L201–207), so an answer JSON cannot hold (`1n`) never reaches the VM and the call stays
/// waiting. On this side `VmReply.payload` is a `String`, so such an answer cannot be built; the
/// VM issues nothing while it waits, and the next good answer completes the call.
#[test]
fn unserializable_answer_leaves_call_waiting() {
    let mut r = Run::start("return await tools.wait(1)", Opts::default());
    r.pump_until(|r| r.calls.len() == 1 && r.idles.len() == 1);
    assert!(!r.step(Duration::from_millis(100)), "the VM waits silently");
    assert!(r.terminal.is_none());
    r.deliver(1, STARTED_AT, 1, Some("\"fine\""));
    let r = r.finish();
    assert_eq!(r.value(), json!("fine"));
}

/// L275.
#[test]
fn rejection_carries_properties() {
    let r = run_with(
        "try { await tools.echo(1); } catch (e) { return [e instanceof Error, e.message, e.name, e.structuredOutput]; }",
        Opts {
            answer: Box::new(|_| Answer::Err {
                message: "denied".into(),
                properties: Some(
                    json!({"structuredOutput": {"code": 7}, "name": "Ignored", "message": "ignored"})
                        .to_string(),
                ),
            }),
            ..Opts::default()
        },
    );
    assert_eq!(r.value(), json!([true, "denied", "Error", {"code": 7}]));
}

/// L291. Both refusals are the host's: properties that are not an object (`execution.js`
/// L197–201) and two tools with one script name (L459–462) never reach the VM. What the VM does
/// when its input is not what that host sends: properties of `null` fail the VM closed (a
/// `crash`, never a script that runs on); two tools with one script name give the name to the
/// first (prelude: "The first tool wins").
#[test]
fn rejects_bad_properties_and_duplicate_names() {
    let mut r = Run::start("return await tools.wait(1)", Opts::default());
    r.pump_until(|r| r.calls.len() == 1);
    r.session.deliver(VmReply {
        id: 1,
        ok: false,
        payload: Some("x".into()),
        seq: Some(1),
        now: Some(STARTED_AT),
        properties: Some("null".into()),
    });
    let r = r.finish();
    match &r.terminal {
        Some(VmMessage::Crash { message }) => {
            assert!(message.starts_with("TypeError: "), "{message}")
        }
        other => panic!("expected a crash, got {other:?}"),
    }

    let shared = run_with(
        "return [Object.keys(tools), ALL_TOOLS.map((tool) => tool.name), await tools.a_b(1)]",
        Opts {
            tools: vec![
                VmTool {
                    name: "a-b".into(),
                    js_name: "a_b".into(),
                    description: String::new(),
                },
                VmTool {
                    name: "a_b".into(),
                    js_name: "a_b".into(),
                    description: String::new(),
                },
            ],
            ..Opts::default()
        },
    );
    assert_eq!(shared.value(), json!([["a_b", "a-b"], ["a_b"], 1]));
    assert_eq!(shared.calls[0].name, "a-b");
}

/// L312.
#[test]
fn uses_script_names_the_run_passes() {
    let r = run_with(
        "return [typeof tools.renamed, Object.keys(tools), ALL_TOOLS.map((tool) => tool.name)]",
        Opts {
            tools: vec![VmTool {
                name: "my-tool".into(),
                js_name: "renamed".into(),
                description: String::new(),
            }],
            ..Opts::default()
        },
    );
    assert_eq!(
        r.value(),
        json!(["function", ["renamed", "my-tool"], ["renamed"]])
    );
}

/// L327: the caller's abort stops the VM; the script runs nothing more (no "caught", no
/// "after"), and a later answer is ignored.
#[test]
fn abort_is_uncatchable() {
    let mut r = Run::start(
        r#"try { await tools.wait(1); } catch { text("caught"); }
        text("after");"#,
        Opts::default(),
    );
    r.pump_until(|r| r.calls.len() == 1 && r.idles.len() == 1);
    r.session.stop();
    r.session.join();
    r.deliver(1, STARTED_AT, 1, Some("null"));
    assert!(!r.step(Duration::from_millis(200)));
    assert!(r.output.is_empty());
    assert!(r.terminal.is_none());
    assert!(!r.session.exhausted());
}

/// L343: `run.finished` is the host's; the VM reports its outcome only once the call is answered.
#[test]
fn finished_once_it_has_its_outcome() {
    let mut r = Run::start("await tools.wait(1); return 2", Opts::default());
    r.pump_until(|r| r.calls.len() == 1 && r.idles.len() == 1);
    assert!(!r.step(Duration::from_millis(100)));
    assert!(r.terminal.is_none());
    r.deliver(1, STARTED_AT, 1, Some("null"));
    assert_eq!(r.finish().value(), json!(2));
}

/// L353. "Call 99 is not waiting" and "used once" are the host's checks (`execution.js`
/// L191–196). The VM's own: a result for a call that does not wait settles nothing (prelude
/// `settle`), and a result number used twice, or 0, fails the VM (`vm.js` L168–170).
#[test]
fn rejects_not_waiting_call_and_reused_seq() {
    let code = "await Promise.all([tools.wait(1), tools.wait(2)])";
    let mut r = Run::start(code, Opts::default());
    r.pump_until(|r| r.calls.len() == 2 && r.idles.len() == 1);
    r.deliver(1, STARTED_AT, 99, Some("null"));
    r.pump_until(|r| r.idles.len() == 2);
    assert_eq!(r.idles[1], (1, 2));
    assert!(r.terminal.is_none(), "no call settled");
    r.deliver(2, STARTED_AT, 1, Some("null"));
    r.deliver(3, STARTED_AT, 2, Some("null"));
    assert!(matches!(
        r.finish().terminal,
        Some(VmMessage::Done { ok: true, .. })
    ));

    for reused in [1, 0] {
        let mut r = Run::start(code, Opts::default());
        r.pump_until(|r| r.calls.len() == 2 && r.idles.len() == 1);
        r.deliver(1, STARTED_AT, 1, Some("null"));
        r.pump_until(|r| r.idles.len() == 2);
        r.deliver(reused, STARTED_AT, 2, Some("null"));
        let r = r.finish();
        assert_eq!(
            r.terminal,
            Some(VmMessage::Crash {
                message: format!(
                    "Error: Result 2 has sequence number {reused}, expected 2 or later, once"
                )
            })
        );
    }
}

// ---- P3: timezone independence ----

/// The probe: local-time constructors, getters, setters, `getTimezoneOffset`, the `to*String`
/// family and `Date.parse` of strings with and without an offset. Nothing reads the clock.
const PROBE: &str = r#"
const lines = [];
const show = (label, f) => {
    let v;
    try {
        v = f();
        v = typeof v === "string" ? JSON.stringify(v) : String(v);
    } catch (e) {
        v = "throws " + e.name + ": " + e.message;
    }
    lines.push(label + " = " + v);
};
const instants = [
    0, 1768471200000, -1, 1, 951782400000, 1709251199999,
    Date.UTC(2026, 2, 8, 6, 30), Date.UTC(2026, 2, 8, 7, 30), Date.UTC(2026, 2, 8, 6, 59, 59, 999),
    Date.UTC(2026, 10, 1, 5, 30), Date.UTC(2026, 10, 1, 6, 30), Date.UTC(2026, 3, 1, 14, 59),
    Date.UTC(1969, 11, 31, 23, 59, 59, 999), -62198755200000, -62167219200001, -8.64e15, 8.64e15,
    Date.UTC(2026, 5, 30, 15, 45, 12, 345), -2208988800000, NaN,
];
const getters = ["getFullYear", "getYear", "getMonth", "getDate", "getDay", "getHours", "getMinutes",
    "getSeconds", "getMilliseconds", "getTimezoneOffset", "getTime", "valueOf", "getUTCHours"];
const strings = ["toString", "toDateString", "toTimeString", "toLocaleString", "toLocaleDateString",
    "toLocaleTimeString", "toUTCString", "toGMTString", "toISOString", "toJSON"];
for (const t of instants) {
    for (const g of getters) show(`new Date(${t}).${g}()`, () => new Date(t)[g]());
    for (const s of strings) show(`new Date(${t}).${s}()`, () => new Date(t)[s]());
    show(`String(new Date(${t}))`, () => String(new Date(t)));
    show(`new Date(${t}) + ""`, () => new Date(t) + "");
    show(`template new Date(${t})`, () => `${new Date(t)}`);
    show(`JSON new Date(${t})`, () => JSON.stringify({ d: new Date(t) }));
    show(`+new Date(${t})`, () => +new Date(t));
}
const fieldSets = [
    [2026, 0, 15], [2026, 0, 15, 10], [2026, 2, 8, 2, 30], [2026, 2, 8, 1, 59, 59, 999], [2026, 2, 8, 3],
    [2026, 10, 1, 1, 30], [2026, 10, 1, 0, 30], [2026, 10, 1, 2], [50, 0, 1], [99, 11, 31, 23, 59], [100, 0, 1],
    [0, 0, 1], [-1, 0, 1], [2026, 13, 40, 25, 61, 61, 1001], [2026, -1, 0], [2026, 0, 1, 0, 0, 0, 0.9],
    [1e9, 0], [2026, NaN], [2026, 0, Infinity], [275760, 8, 13], [275760, 8, 13, 0, 0, 0, 1],
    ["2026", "3"], [2026, 0, 1, 0, 0, 0, 0, 99], [-271821, 3, 20], [-271821, 3, 19, 23, 59],
];
for (const f of fieldSets) {
    show(`new Date(${JSON.stringify(f)})`, () => new Date(...f).getTime());
    show(`Date.UTC(${JSON.stringify(f)})`, () => Date.UTC(...f));
}
const setters = [
    ["setMilliseconds", [500]], ["setSeconds", [30, 250]], ["setMinutes", [45, 30, 10]], ["setHours", [2, 30]],
    ["setHours", [25]], ["setHours", [-1, 0, 0, 0]], ["setDate", [31]], ["setDate", [0]], ["setMonth", [1, 29]],
    ["setMonth", [12]], ["setFullYear", [2024, 1, 29]], ["setFullYear", [2027]], ["setFullYear", [99]],
    ["setYear", [99]], ["setYear", [2001]], ["setYear", [NaN]], ["setYear", [Infinity]], ["setYear", [-5.5]],
    ["setHours", []], ["setHours", [NaN]], ["setMinutes", [Infinity]], ["setTime", [5]],
    ["setUTCHours", [3]], ["setSeconds", [1, 2, 3]], ["setHours", [2, 30, 0, 0, 7]],
];
const bases = [1768471200000, Date.UTC(2026, 2, 8, 6, 30), Date.UTC(2026, 2, 8, 7, 30), Date.UTC(2026, 10, 1, 5, 30), 0, NaN];
for (const b of bases) {
    for (const [name, args] of setters) {
        show(`new Date(${b}).${name}(${JSON.stringify(args)})`, () => {
            const d = new Date(b);
            const r = d[name](...args);
            return r + " " + d.getTime();
        });
    }
}
const parsed = [
    "2026-01-15T10:00", "2026-01-15T10:00:00", "2026-01-15T10:00:00.5", "2026-01-15T10:00:00.123456",
    "2026-01-15T10:00:00,5", "2026-01-15", "2026-01", "2026", "2026-03-08T02:30", "2026-03-08T07:30",
    "2026-03-08T06:30", "2026-03-08T01:59:59", "2026-11-01T01:30", "2026-11-01T05:30", "2026-01-15T10:00Z",
    "2026-01-15T10:00+09:00", "2026-01-15T10:00+0900", "2026-01-15T10:00+09", "2026-01-15T10:00-05:30",
    "2026-01-15T24:00", "2026-01-15T24:00:01", "2026-01-15T10", "2026-01-15T", "+002026-01-15T10:00",
    "-000001-01-01T00:00", "-000000-01-01T00:00", "+275760-09-13T00:00:00Z", "+275760-09-13T00:00",
    "0050-01-01T00:00", "0050-01-01", "Jan 15 2026", "Jan 15 2026 10:00", "Thu Jan 15 2026 10:00:00",
    "Thu Jan 15 2026 10:00:00 GMT+0900", "Thu Jan 15 2026 10:00:00 GMT+0000 (Coordinated Universal Time)",
    "Thu, 15 Jan 2026 10:00:00 GMT", "15 January 2026 10:00 PM", "15 January 2026 12:00 AM", "1/15/2026",
    "1/15/2026, 10:00:00 PM", "01/15/2026 12:00 AM", "2026/01/15 10:00", "March 8, 2026 2:30",
    "Mar 8 2026 2:30 EST", "Mar 8 2026 2:30 PDT", "Mar 8 2026 2:30 CEST", "Mar 8 2026 2:30 UT",
    "Mar 8 2026 2:30 Z", "Nov 1 2026 1:30:00", "Jan 15 50", "Jan 15 49 10:00", "12:00", "garbage", "",
    "2026-02-30", "2026-01-15T10:00:00.000-05:00", "Sat, 01 Jan 0000 00:00:00 GMT", "−2026-01-01",
    "2026-01-15T10:00é", "Jan中 15 2026 10:00", "Jan 15 2026 10:00 (note (nested)) +0100",
    "Jan 15 2026 10:00 (unclosed", "Jan 15 2026 10:00 )", "Jan 15 2026 10:00 -0130", "2026 Jan 15 10:00 -1",
    "-2026 Jan 15", "Jan 15 -0 ", "15 32 2026", "1 2 3 4", "Tuesday, July 4, 1776 13:00",
    "2026-01-15 10:00", "2026-01-15 10:00:00.999 +01:00", "Jan 15 2026 10:00 \u0000 +0500",
    "Jan 15 2026 10:00:00.1234567891 GMT", "Jan 15 2026 9:5:7", "Jan 15 2026 10:00 13 PM",
    "x".repeat(130) + " 2026", "Jan 15 2026 10:00" + " ".repeat(120) + "+0900",
];
for (const s of parsed) {
    show(`Date.parse(${JSON.stringify(s)})`, () => Date.parse(s));
    show(`new Date(${JSON.stringify(s)})`, () => new Date(s).getTime());
}
show("Date.parse(object)", () => Date.parse({ toString() { return "2026-01-15T10:00"; } }));
show("new Date(object)", () => new Date({ valueOf() { return "2026-01-15T10:00"; } }).getTime());
show("new Date(toPrimitive)", () => new Date({ [Symbol.toPrimitive]: (hint) => hint === "default" ? "2026-01-15T10:00" : 1 }).getTime());
show("new Date(date)", () => new Date(new Date(1768471200000)).getTime());
show("new Date(1n)", () => new Date(1n).getTime());
show("new Date(symbol)", () => new Date(Symbol()).getTime());
show("Date.parse(symbol)", () => Date.parse(Symbol()));
show("new Date(true)", () => new Date(true).getTime());
show("new Date(null)", () => new Date(null).getTime());
show("new Date(undefined)", () => new Date(undefined).getTime());
show("new Date(1.9)", () => new Date(1.9).getTime());
show("new Date(9e15)", () => new Date(9e15).getTime());
show("upstream L148", () => JSON.stringify([new Date(0).getHours(), new Date(0).getTimezoneOffset()]));
show("lengths", () => JSON.stringify([Date.length, Date.name, Date.parse.length, Date.UTC.length, Date.now.length,
    Date.prototype.setHours.length, Date.prototype.getHours.name, Date.prototype.toString.name,
    Date.prototype.setYear.length, Date.prototype.toLocaleString.length]));
show("getHours on non-date", () => Date.prototype.getHours.call({}));
show("toString on non-date", () => Date.prototype.toString.call({}));
show("getTimezoneOffset on non-date", () => Date.prototype.getTimezoneOffset.call(1));
show("setYear on non-date", () => Date.prototype.setYear.call({}, 1));
show("instanceof", () => new Date(0) instanceof Date);
show("subclass", () => { class D extends Date {} const d = new D(2026, 0, 15); return [d instanceof D, d.getTime(), d.getHours()].join(); });
show("constructor", () => Date.prototype.constructor === Date);
return lines.join("\n");
"#;

const PROBE_BEGIN: &str = "----- codemode probe begin -----";
const PROBE_END: &str = "----- codemode probe end -----";
const PROBE_MODE: &str = "PIDROID_CODEMODE_PROBE";

/// The probe on a plain rquickjs context: the real `Date`, in the process's timezone.
fn plain_probe() -> String {
    let rt = rquickjs::Runtime::new().unwrap();
    let ctx = rquickjs::Context::full(&rt).unwrap();
    ctx.with(|ctx| {
        let source = format!("(function () {{{PROBE}}})()");
        match ctx.eval::<String, _>(source) {
            Ok(s) => s,
            Err(e) => panic!("probe: {e}: {:?}", ctx.catch()),
        }
    })
}

/// The probe through `spawn_vm` in deterministic mode, plus upstream L148's `execute()` half.
fn layer_probe() -> (String, String) {
    let probe = run(PROBE);
    let Value::String(out) = probe.value() else {
        panic!("probe returned no string")
    };
    let execute = run_with(
        "return [new Date(0).getHours(), new Date(0).getTimezoneOffset(), typeof WeakRef, typeof FinalizationRegistry]",
        Opts {
            deterministic: false,
            ..Opts::default()
        },
    );
    (out, execute.value().to_string())
}

/// Not a test of its own: `layer_is_timezone_independent` runs this binary with `--exact
/// probe_child` under a `TZ`, and this prints the probe's output. Without the variable it does
/// nothing.
#[test]
fn probe_child() {
    let Ok(mode) = std::env::var(PROBE_MODE) else {
        return;
    };
    let (out, execute) = match mode.as_str() {
        "plain" => (plain_probe(), String::new()),
        "layer" => layer_probe(),
        other => panic!("unknown probe mode {other}"),
    };
    println!("{PROBE_BEGIN}\n{out}\n{PROBE_END}\nexecute {execute}");
}

fn probe_in(tz: &str, mode: &str) -> (String, String) {
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "probe_child",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env("TZ", tz)
        .env(PROBE_MODE, mode)
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        output.status.success(),
        "probe child ({tz}, {mode}) failed: {stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let start = stdout.find(PROBE_BEGIN).expect("probe output") + PROBE_BEGIN.len() + 1;
    let end = stdout.find(PROBE_END).expect("probe end");
    let execute = stdout[end..]
        .lines()
        .find_map(|l| l.strip_prefix("execute "))
        .unwrap_or_default()
        .to_string();
    (stdout[start..end].trim_end().to_string(), execute)
}

fn assert_same(tz: &str, got: &str, reference: &str) {
    for (n, (g, r)) in got.lines().zip(reference.lines()).enumerate() {
        assert_eq!(
            g, r,
            "TZ={tz}: line {n} differs from plain rquickjs under TZ=UTC"
        );
    }
    assert_eq!(got.lines().count(), reference.lines().count(), "TZ={tz}");
}

#[test]
fn layer_is_timezone_independent() {
    let (reference, _) = probe_in("UTC", "plain");
    assert!(reference.lines().count() > 900, "{reference}");
    // The probe sees the host's timezone without the layer, so the comparison means something.
    for tz in ["Asia/Tokyo", "America/New_York"] {
        assert_ne!(probe_in(tz, "plain").0, reference, "{tz}");
    }
    for tz in ["Asia/Tokyo", "America/New_York", "Asia/Kolkata", "UTC"] {
        let (got, execute) = probe_in(tz, "layer");
        assert_same(tz, &got, &reference);
        if tz == "Asia/Kolkata" {
            // deterministic.test.ts L156: execute() keeps the host's timezone and every intrinsic.
            assert_eq!(execute, r#"[5,-330,"function","function"]"#);
        }
    }
}

// ---- P4: nothing left un-virtualized ----

#[test]
fn clock_and_random_follow_the_run() {
    let code = r#"
        const before = [Date.now(), new Date().getTime(), performance.now(), performance.timeOrigin, Date(), Math.random()];
        await tools.echo(0);
        await tools.echo(0);
        return [before, [Date.now(), new Date().getTime(), performance.now(), Date(), Math.random()]];
    "#;
    let r = run(code);
    let again = run(code);
    assert_eq!(r.value(), again.value());
    let v = r.value();
    assert_eq!(v[0][0], json!(STARTED_AT as i64));
    assert_eq!(v[0][1], json!(STARTED_AT as i64));
    assert_eq!(v[0][2], json!(0));
    assert_eq!(v[0][3], json!(0));
    assert_eq!(v[0][4], json!("Thu Jan 15 2026 10:00:00 GMT+0000"));
    assert_eq!(v[0][5], json!(PINNED_FIRST_RANDOM));
    assert_eq!(v[1][0], json!(STARTED_AT as i64 + 2000));
    assert_eq!(v[1][1], json!(STARTED_AT as i64 + 2000));
    assert_eq!(v[1][2], json!(2000));
    assert_eq!(v[1][3], json!("Thu Jan 15 2026 10:00:02 GMT+0000"));
    // A fractional clock rounds as upstream's WASI clock does.
    let mut r = Run::start(
        "await tools.wait(0); return [Date.now(), performance.now()]",
        Opts::default(),
    );
    r.pump_until(|r| r.calls.len() == 1);
    r.deliver(1, STARTED_AT + 1500.6, 1, Some("null"));
    assert_eq!(r.finish().value(), json!([STARTED_AT as i64 + 1501, 1501]));
}

#[test]
fn real_date_unreachable() {
    let code = r#"
        const paths = {
            prototypeConstructor: Object.getPrototypeOf(new Date()).constructor,
            dotConstructor: Date.prototype.constructor,
            functionCtor: Function("return Date")(),
            indirectEval: (0, eval)("Date"),
            globalThis: globalThis.Date,
        };
        const same = Object.entries(paths).filter(([, d]) => d !== Date).map(([k]) => k);
        const times = [
            Reflect.construct(Date, []).getTime(),
            new (Date.bind())().getTime(),
            new paths.prototypeConstructor().getTime(),
            new paths.functionCtor().getTime(),
            Date.prototype.getTime.call(Reflect.construct(Date, [], function () {})),
            new (class extends Date {})().getTime(),
            Object.getPrototypeOf(new Date()).constructor.now(),
        ];
        // The prelude froze the virtual Date: it cannot be swapped for anything else either.
        const assigned = [Reflect.set(Date, "now", () => 1), Reflect.set(globalThis, "Date", Object), Date.now()];
        return [same, times, assigned, Object.getPrototypeOf(Date) === Function.prototype];
    "#;
    let s = STARTED_AT as i64;
    assert_eq!(
        run(code).value(),
        json!([[], [s, s, s, s, s, s, s], [false, false, s], true])
    );
}

/// Every global the script sees is a standard built-in or one the prelude defines; nothing of
/// the host's (no `bridge`, no clock reader, no I/O) is reachable by name.
#[test]
fn script_reaches_nothing_but_the_bridge() {
    let r = run(
        r#"return [Object.getOwnPropertyNames(globalThis).sort(), typeof bridge, typeof readNow,
            Object.isFrozen(Date), Object.isFrozen(Math), Object.isFrozen(performance),
            typeof Atomics]"#,
    );
    let v = r.value();
    let names: Vec<&str> = v[0]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap())
        .collect();
    const ALLOWED: &[&str] = &[
        // ECMAScript built-ins (quickjs-ng 0.16.2's base objects and the intrinsics chosen).
        "AggregateError",
        "Array",
        "ArrayBuffer",
        "BigInt",
        "BigInt64Array",
        "BigUint64Array",
        "Boolean",
        "DOMException",
        "DataView",
        "Date",
        "Error",
        "EvalError",
        "Float16Array",
        "Float32Array",
        "Float64Array",
        "Function",
        "Infinity",
        "Int16Array",
        "Int32Array",
        "Int8Array",
        "InternalError",
        "Iterator",
        "JSON",
        "Map",
        "Math",
        "NaN",
        "Number",
        "Object",
        "Promise",
        "Proxy",
        "RangeError",
        "ReferenceError",
        "Reflect",
        "RegExp",
        "Set",
        "SharedArrayBuffer",
        "String",
        "SuppressedError",
        "Symbol",
        "SyntaxError",
        "TypeError",
        "URIError",
        "Uint16Array",
        "Uint32Array",
        "Uint8Array",
        "Uint8ClampedArray",
        "WeakMap",
        "WeakSet",
        "atob",
        "btoa",
        "decodeURI",
        "decodeURIComponent",
        "encodeURI",
        "encodeURIComponent",
        "escape",
        "eval",
        "globalThis",
        "isFinite",
        "isNaN",
        "parseFloat",
        "parseInt",
        "queueMicrotask",
        "undefined",
        "unescape",
        "DisposableStack",
        "AsyncDisposableStack",
        // The determinism layer.
        "performance",
        // The prelude.
        "ALL_TOOLS",
        "console",
        "exit",
        "image",
        "load",
        "store",
        "text",
        "tools",
    ];
    println!("globals: {}", names.join(" "));
    let unknown: Vec<_> = names.iter().filter(|n| !ALLOWED.contains(n)).collect();
    assert!(unknown.is_empty(), "unexpected globals {unknown:?}");
    assert!(!names.contains(&"WeakRef") && !names.contains(&"FinalizationRegistry"));
    assert_eq!(v[1], json!("undefined"));
    assert_eq!(v[2], json!("undefined"));
    assert_eq!(
        v.as_array().unwrap()[3..],
        // No `Atomics`, as in upstream's VM (quickjs-wasi is built without atomics), so no
        // `Atomics.wait` either.
        [json!(true), json!(true), json!(true), json!("undefined")]
    );
}

// ---- P5: limits ----

struct Spun {
    terminal: Option<VmMessage>,
    exhausted: bool,
    polls: u64,
    texts: Vec<String>,
}

fn spin(code: &str, budget: u64) -> Spun {
    let r = run_with(
        code,
        Opts {
            limits: VmLimits {
                interrupt_budget: budget,
                ..VmLimits::default()
            },
            ..Opts::default()
        },
    );
    r.session.join();
    Spun {
        terminal: r.terminal.clone(),
        exhausted: r.session.exhausted(),
        polls: r.session.polls(),
        texts: r.texts(),
    }
}

/// The budget trips at the same point of the script on every run: the scripts report their
/// progress with `text()`, and two runs with one budget stop after the same output, the same
/// poll count and the same terminal message, while a larger budget gets further.
#[test]
fn spin_stops_at_budget_deterministically() {
    const BUDGETS: [u64; 2] = [2_000, 3_000];
    for code in [
        "let i = 0; for (;;) { if (++i % 50000 === 0) text(String(i)); }",
        "let i = 0; while (true) { await null; if (++i % 5000 === 0) text(String(i)); }",
    ] {
        let mut reached = Vec::new();
        for budget in BUDGETS {
            let one = spin(code, budget);
            let two = spin(code, budget);
            println!(
                "{code}: budget {budget}: {} polls (twice: {}), last output {:?}, terminal {:?}",
                one.polls,
                two.polls,
                one.texts.last(),
                one.terminal
            );
            assert!(one.exhausted && two.exhausted, "{code}: {:?}", one.terminal);
            // The poll that went past the budget is the last one counted (inline.js L24–31).
            assert_eq!(one.polls, budget + 1, "{code}");
            assert_eq!(two.polls, one.polls, "{code}");
            assert_eq!(two.texts, one.texts, "{code}: where the budget tripped");
            assert_eq!(two.terminal, one.terminal, "{code}");
            assert!(!one.texts.is_empty(), "{code}");
            // The VM's own terminal message is upstream's protocol: a crash or a failed done,
            // which the host reports as the budget's failure because `exhausted` is set
            // (inline.js L43–48).
            assert!(
                matches!(
                    one.terminal,
                    Some(VmMessage::Crash { .. } | VmMessage::Done { ok: false, .. })
                ),
                "{code}: {:?}",
                one.terminal
            );
            reached.push(one.texts);
        }
        // A larger budget runs the same script further, through the same points.
        assert!(reached[1].len() > reached[0].len(), "{code}");
        assert_eq!(reached[1][..reached[0].len()], reached[0][..], "{code}");
    }
    // A script within its budget is not exhausted.
    let within = spin("return 1", BUDGETS[0]);
    assert!(!within.exhausted);
    assert!(within.polls <= BUDGETS[0]);
}

/// Known gap (spike record, P5): the budget counts interrupt polls, not time. A loop whose body
/// is a built-in running in C polls far less often than its run time suggests, so it uses
/// little budget, and a stop reaches it only at its next poll. Bounded here so the test ends;
/// an unbounded native loop is not stopped by either limit.
#[test]
fn native_work_uses_little_budget() {
    let native = "const s = 'x'.repeat(1 << 22); let n = 0; for (let i = 0; i < 80; i++) n += s.indexOf('xy'); return n";
    let baseline = spin("return 1", u64::MAX);
    let t0 = Instant::now();
    let heavy = spin(native, u64::MAX);
    let took = t0.elapsed();
    let polls = heavy.polls - baseline.polls;
    println!("80 indexOf scans of 4 MiB: {took:?}, {polls} polls more than `return 1`");
    assert!(
        matches!(heavy.terminal, Some(VmMessage::Done { ok: true, .. })),
        "{:?}",
        heavy.terminal
    );
    // 336 M positions scanned on a handful of polls: a `for(;;){}` runs ~50,000 polls/s here.
    assert!(polls < 10, "{polls} polls");
}

#[test]
fn stop_ends_computing_vm_within_50ms() {
    let mut r = Run::start(
        "for(;;){}",
        Opts {
            limits: VmLimits {
                interrupt_budget: u64::MAX,
                ..VmLimits::default()
            },
            ..Opts::default()
        },
    );
    r.pump_until(|r| r.fingerprint.is_some());
    std::thread::sleep(Duration::from_millis(200));
    let polls = r.session.polls();
    assert!(polls > 0, "the VM is computing");
    let t0 = Instant::now();
    r.session.stop();
    r.session.join();
    let took = t0.elapsed();
    println!("stop to thread end: {took:?} ({polls} polls before the stop)");
    assert!(took < Duration::from_millis(50), "stop took {took:?}");
    assert!(!r.session.exhausted());
    // Nothing is reported after a stop (inline.js L39–41).
    assert!(!r.step(Duration::from_millis(100)));
    assert!(r.terminal.is_none());
}

// ---- What the VM hands the host is capped ----

fn crash_text(r: &Run) -> String {
    match &r.terminal {
        Some(VmMessage::Crash { message }) => message.clone(),
        other => panic!("expected a crash, got {other:?}"),
    }
}

/// A script that calls a tool in a loop without awaiting it stops at the run's cap on call
/// bytes, after the same calls on every run.
#[test]
fn call_bytes_per_run_are_capped() {
    let code = "const s = 'x'.repeat(512 * 1024); for (;;) tools.echo(s);";
    // Each call's arguments are the JSON string: 512 KiB and two quotes.
    let per_call = 512 * 1024 + 2;
    let fit = MAX_CODEMODE_CALL_BYTES_PER_RUN / per_call;
    let first = run(code);
    let second = run(code);
    let message = crash_text(&first);
    println!("{} calls, then {message}", first.calls.len());
    assert!(
        message.starts_with("RangeError: the script sent the host too much")
            && message.contains("total more than"),
        "{message}"
    );
    assert_eq!(first.calls.len(), fit);
    assert_eq!(second.calls, first.calls);
    assert_eq!(crash_text(&second), message);
}

/// One call's arguments, or a script's return value or error, over the per-message cap end the
/// run with a crash; a message at the cap still goes through.
#[test]
fn one_message_is_capped() {
    let over = MAX_CODEMODE_MESSAGE_BYTES; // with its quotes, two bytes over
    let call = run(&format!("await tools.echo('x'.repeat({over}))"));
    assert!(call.calls.is_empty());
    let message = crash_text(&call);
    assert!(
        message.contains("arguments of a call to echo are"),
        "{message}"
    );
    assert_eq!(
        crash_text(&run(&format!("await tools.echo('x'.repeat({over}))"))),
        message
    );

    // Non-ASCII text is measured in UTF-8: 400,000 three-byte characters.
    let wide = run("await tools.echo('\\u20ac'.repeat(400000))");
    assert!(crash_text(&wide).contains("arguments of a call to echo are 1200002 bytes"));

    let value = run(&format!("return 'x'.repeat({over})"));
    assert!(
        crash_text(&value).contains("its return value is"),
        "{:?}",
        value.terminal
    );
    let error = run(&format!("throw new Error('x'.repeat({over}))"));
    assert!(
        crash_text(&error).contains("its error is"),
        "{:?}",
        error.terminal
    );

    // At the cap: the JSON string's two quotes fit too.
    let at = MAX_CODEMODE_MESSAGE_BYTES - 2;
    let fits = run(&format!(
        "const v = await tools.echo('x'.repeat({at})); return v.length"
    ));
    assert_eq!(fits.value(), json!(at));
    let returned = run(&format!("return 'x'.repeat({at})"));
    assert_eq!(returned.value().as_str().map(str::len), Some(at));
}

/// The store's writes are capped too: upstream counts neither deletions nor key length, so
/// deleting long keys grows them without bound. A full store the prelude allows still passes.
#[test]
fn store_writes_are_capped() {
    // Nine deletions of 1 MiB keys: about 9 MiB of writes, none of it counted by the prelude.
    let code = "const k = 'k'.repeat(1 << 20); for (let i = 0; i < 9; i++) store(k + i, undefined); return 1";
    let first = run(code);
    let message = crash_text(&first);
    println!("{message}");
    assert!(
        message.starts_with("RangeError: the script sent the host too much: its store writes are")
            && message.contains(&format!(
                "more than the limit of {MAX_CODEMODE_WRITES_BYTES}"
            )),
        "{message}"
    );
    assert_eq!(crash_text(&run(code)), message);

    // Four values of 262,000 three-byte characters: the prelude's store is nearly full, about
    // 3 MiB of writes.
    let full =
        run("for (let i = 0; i < 4; i++) store('v' + i, '\\u20ac'.repeat(262000)); return 1");
    assert_eq!(full.value(), json!(1));
    let writes = match &full.terminal {
        Some(VmMessage::Done { writes, .. }) => writes.clone().expect("writes"),
        other => panic!("{other:?}"),
    };
    assert!(writes.len() > 3_000_000 && writes.len() <= MAX_CODEMODE_WRITES_BYTES);
}

/// Output under the prelude's own cap (prelude L295–309) is not touched by the bridge's caps.
#[test]
fn output_under_the_prelude_cap_passes() {
    let r = run("for (let i = 0; i < 8; i++) text('y'.repeat(1 << 20)); return 1");
    assert_eq!(r.value(), json!(1));
    let texts = r.texts();
    assert_eq!(texts.len(), 8);
    assert!(texts.iter().all(|t| t.len() == 1 << 20));
}

#[test]
fn heap_bomb_is_out_of_memory() {
    let opts = || Opts {
        memory_limit_bytes: Some(16 << 20),
        ..Opts::default()
    };
    let bomb = "const a = []; for (;;) a.push(new Array(100000).fill(0));";
    // This out of memory skips the script's `catch` and the prelude's, so the run ends in a
    // crash, before the script first waits and in a later job alike.
    for script in [
        bomb.to_string(),
        format!("try {{ {bomb} }} catch (e) {{ return 'caught' }}"),
        format!("await null; {bomb}"),
        format!("try {{ await null; {bomb} }} catch (e) {{ return 'caught' }}"),
    ] {
        let run = run_with(&script, opts());
        assert_eq!(crash_text(&run), "InternalError: out of memory", "{script}");
    }
    // The next run's VM is a fresh one.
    assert_eq!(run_with("return 1", opts()).value(), json!(1));
}

/// Cyclic garbage does not count against the heap cap. QuickJS runs its collector when the heap
/// passes 1.5 times what the last collection left, which can lie above the cap, and it never
/// collects because an allocation failed.
#[test]
fn cyclic_garbage_is_collected_before_the_cap() {
    // `hold(n)` keeps `n` MiB alive in reference cycles until it returns, so only the collector
    // frees them.
    let hold = "function hold(mib) {
        const all = [];
        for (let i = 0; i < mib; i++) { const o = { buf: new ArrayBuffer(1 << 20) }; o.self = o; all.push(o); }
        return all.length;
    }";
    // Filling most of a 40 MiB heap, then filling it again. The sizes are ones where the
    // engine's own collection points miss: its thresholds depend only on what was allocated.
    for (first, second) in [(35, 25), (37, 1)] {
        let run = run_with(
            &format!("{hold}\nhold({first}); return hold({second});"),
            Opts {
                memory_limit_bytes: Some(40 << 20),
                ..Opts::default()
            },
        );
        assert_eq!(run.value(), json!(second), "{first} then {second}");
    }
}

/// An engine `InternalError` other than out of memory, thrown in a later job, crashes the run
/// with its name and message.
#[test]
fn engine_error_in_a_job_is_named_in_the_crash() {
    let run = run("await null; let s = 'a'.repeat(1024); for (let i = 0; i < 21; i++) s += s;");
    assert_eq!(crash_text(&run), "InternalError: string too long");
}

#[test]
fn deep_recursion_is_range_error() {
    let r = run(r#"function f(n) { return n === 0 ? 0 : 1 + f(n - 1); }
        try { return f(100000); } catch (e) { return [e instanceof RangeError, e.name, e.message]; }"#);
    assert_eq!(
        r.value(),
        json!([true, "RangeError", "Maximum call stack size exceeded"])
    );
}

/// The interrupt polls per second of a spinning script on this machine (plan "Caps and
/// values": the budget is emulator polls/s × 10). Prints the figure; asserts nothing.
#[test]
#[ignore]
fn measure_polls_per_second() {
    const BUDGET: u64 = 50_000;
    for code in ["for(;;){}", "while (true) await null"] {
        let t0 = Instant::now();
        let Spun {
            exhausted, polls, ..
        } = spin(code, BUDGET);
        let secs = t0.elapsed().as_secs_f64();
        assert!(exhausted);
        println!(
            "{code}: {polls} polls in {secs:.3} s = {:.0} polls/s",
            polls as f64 / secs
        );
    }
}
