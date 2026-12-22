//! Test-only (`test-hooks`): codemode's measurements (plan 2c Task 11), over any
//! [`CodemodeSpawner`]: the emulator's isolated `CodemodeService` (the debug op `codemodeProbe`,
//! `jni/debug.rs`) or the desktop's `pidroid-codemode` child (`tests/codemode.rs`).
//!
//! - **Spawn** ([`Probe::spawn_ms`]): from [`CodemodeProcess::start`] (a cold child: the bind or
//!   exec, the pipes, the start frame) until the VM's `started`, for each of `spawns` runs of
//!   `return 1`.
//! - **Round trip** ([`Probe::roundtrip_ms`]): `roundtrips` `echo` calls in a row, each answered
//!   at once: the mean time from one call's arrival to the next's (the reply over the pipe, the VM
//!   resuming, the next call back over the pipe).
//! - **Reference workload** ([`Probe::reference_ms`]): a script that `JSON.parse`s, filters and
//!   `JSON.stringify`s `reference_bytes` of tool output (the per-run argument cap, 16 MiB), handed
//!   to it as `reference_parts` text results of an `echo` call, each under
//!   [`MAX_CODEMODE_REPLY_BYTES`]. Its compute time is read from the host's clock, counted as
//!   [`CodemodeProcess`] counts it: while the start or a delivered result has had no `idle` yet.
//! - **Stop** ([`Probe::stop_ms`]): a child computing `new Array(2 ** 32 - 1).join("")` (native
//!   work, which no interrupt reaches) is stopped as [`CodemodeProcess::stop`] stops one (a
//!   `stop` frame, the write end closed, the child killed); the time until the child's output
//!   reaches its end, which only the child's exit closes (it alone holds the write end).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::wire::{
    encode_frame, read_frame, ChildFrame, Deterministic, HostFrame, StartFrame, VmLimits,
    VmMessage, VmReply, VmStart, VmTool, CODEMODE_COMPUTE_MS, MAX_CODEMODE_REPLY_BYTES,
};
use super::{ChildProcess, CodemodeProcess, CodemodeSpawner, ProcessEvent, RunEnd};

/// The VM's clock start in every probe run (any fixed instant: the scripts do not read it).
const STARTED_AT: f64 = 1_768_471_200_000.0;
/// How long one event may take before the probe gives up.
const EVENT_WAIT: Duration = Duration::from_secs(60);

/// `codemodeProbe`'s arguments; each has the plan's value as its default.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct ProbeArgs {
    /// Cold spawns timed (their median is `codemode_spawn_ms`).
    pub spawns: usize,
    /// `echo` calls in the round-trip run.
    pub roundtrips: u32,
    /// Bytes of tool output the reference workload processes.
    pub reference_bytes: usize,
    /// The results they come in.
    pub reference_parts: usize,
    /// How long the stopped child computes before the stop.
    pub stop_after_ms: u64,
}

impl Default for ProbeArgs {
    fn default() -> Self {
        Self {
            spawns: 10,
            roundtrips: 50,
            reference_bytes: 16 << 20,
            reference_parts: 5,
            stop_after_ms: 500,
        }
    }
}

/// What [`run`] measured, in ms.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    /// Each cold spawn until `started`.
    pub spawn_ms: Vec<f64>,
    /// Their median: `codemode_spawn_ms`.
    pub spawn_median_ms: f64,
    /// The mean time per `echo` call: `codemode_roundtrip_ms`.
    pub roundtrip_ms: f64,
    /// The round-trip run from `started` to its end.
    pub roundtrip_total_ms: f64,
    /// The reference workload's compute time on the host's clock: `codemode_reference_ms`.
    pub reference_ms: f64,
    /// The reference run from `started` to its end (the result building and delivery included).
    pub reference_wall_ms: f64,
    /// Its tool output: bytes of JSON text, the largest result's payload, rows kept and the JSON
    /// characters it wrote back.
    pub reference_bytes: usize,
    pub reference_payload_bytes: usize,
    pub reference_kept: u64,
    pub reference_out_chars: u64,
    /// From the stop until the child's output ended: `codemode_stop_ms`.
    pub stop_ms: f64,
    /// [`CODEMODE_COMPUTE_MS`], the limit these figures set (plan 2c Task 11).
    pub compute_ms: u64,
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// The median of `xs` (the mean of the middle two for an even count); `xs` is not empty.
fn median(xs: &[f64]) -> f64 {
    let mut v = xs.to_vec();
    v.sort_by(f64::total_cmp);
    let m = v.len() / 2;
    if v.len() % 2 == 1 {
        v[m]
    } else {
        (v[m - 1] + v[m]) / 2.0
    }
}

/// A deterministic start of `code` with the one tool `echo`.
fn start_of(code: &str) -> VmStart {
    VmStart {
        code: code.into(),
        tools: vec![VmTool {
            name: "echo".into(),
            js_name: "echo".into(),
            description: "Returns its argument".into(),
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

fn start(spawner: &Arc<dyn CodemodeSpawner>, code: &str) -> Result<CodemodeProcess, String> {
    CodemodeProcess::start(
        spawner.clone(),
        start_of(code),
        VmLimits::default(),
        CODEMODE_COMPUTE_MS,
    )
}

fn next(p: &CodemodeProcess, what: &str) -> Result<ProcessEvent, String> {
    p.next_timeout(EVENT_WAIT)
        .ok_or_else(|| format!("{what}: no event within {} s", EVENT_WAIT.as_secs()))
}

/// The run's `done` value, or why it did not finish with one.
fn done_value(end: RunEnd, what: &str) -> Result<String, String> {
    match end {
        RunEnd::Finished {
            message: VmMessage::Done {
                ok: true, value, ..
            },
            exhausted: false,
            ..
        } => Ok(value.unwrap_or_default()),
        other => Err(format!("{what}: the run ended {other:?}")),
    }
}

fn reply(id: u32, payload: Option<String>, seq: u32) -> VmReply {
    VmReply {
        id,
        ok: true,
        payload,
        seq: Some(seq),
        now: Some(STARTED_AT + f64::from(seq)),
        properties: None,
    }
}

/// One cold spawn until `started`, then the run to its end.
fn spawn_once(spawner: &Arc<dyn CodemodeSpawner>) -> Result<f64, String> {
    let t0 = Instant::now();
    let p = start(spawner, "return 1")?;
    let started = match next(&p, "spawn")? {
        ProcessEvent::Message(VmMessage::Started { .. }) => ms(t0.elapsed()),
        other => return Err(format!("spawn: first event {other:?}, not `started`")),
    };
    loop {
        match next(&p, "spawn")? {
            ProcessEvent::Message(_) => {}
            ProcessEvent::End(end) => {
                done_value(end, "spawn")?;
                return Ok(started);
            }
        }
    }
}

/// `n` `echo` calls in a row: (mean per call, `started` to the end).
fn roundtrips(spawner: &Arc<dyn CodemodeSpawner>, n: u32) -> Result<(f64, f64), String> {
    if n < 2 {
        return Err("roundtrips must be at least 2".into());
    }
    let code =
        format!("let n = 0; for (let i = 0; i < {n}; i++) n += await tools.echo(1); return n;");
    let p = start(spawner, &code)?;
    let mut calls: Vec<Instant> = Vec::new();
    let mut started = None;
    let mut seq = 0;
    loop {
        match next(&p, "roundtrip")? {
            ProcessEvent::Message(VmMessage::Started { .. }) => started = Some(Instant::now()),
            ProcessEvent::Message(VmMessage::Call { id, args, .. }) => {
                calls.push(Instant::now());
                seq += 1;
                p.deliver(reply(id, args, seq));
            }
            ProcessEvent::Message(_) => {}
            ProcessEvent::End(end) => {
                let total = started.map_or(0.0, |s| ms(s.elapsed()));
                let value = done_value(end, "roundtrip")?;
                if value != n.to_string() || calls.len() != n as usize {
                    return Err(format!("roundtrip: {} calls, value {value}", calls.len()));
                }
                let span = ms(calls[calls.len() - 1] - calls[0]);
                return Ok((span / f64::from(n - 1), total));
            }
        }
    }
}

/// `parts` JSON arrays of rows, together about `bytes` of JSON text, each as an `echo` result's
/// payload (a JSON string of that text).
fn reference_payloads(bytes: usize, parts: usize) -> Result<(Vec<String>, usize), String> {
    if parts == 0 {
        return Err("referenceParts must be at least 1".into());
    }
    let per_part = bytes / parts;
    let mut payloads = Vec::with_capacity(parts);
    let mut total = 0;
    let mut id: u64 = 0;
    for _ in 0..parts {
        let mut text = String::with_capacity(per_part + 256);
        text.push('[');
        while text.len() < per_part {
            if text.len() > 1 {
                text.push(',');
            }
            // A row of a typical listing: an id, a score, a tag and some prose.
            let score = (id * 37 % 100) as f64 / 100.0;
            text.push_str(&format!(
                r#"{{"id":{id},"score":{score},"tag":"t{}","title":"Item {id}","text":"The heron waits by the river at dawn; row {id} of the reference listing."}}"#,
                id % 7
            ));
            id += 1;
        }
        text.push(']');
        total += text.len();
        let payload = serde_json::to_string(&text).map_err(|e| e.to_string())?;
        if payload.len() > MAX_CODEMODE_REPLY_BYTES {
            return Err(format!(
                "a reference part's payload is {} bytes, over the reply cap of {MAX_CODEMODE_REPLY_BYTES}",
                payload.len()
            ));
        }
        payloads.push(payload);
    }
    Ok((payloads, total))
}

/// The reference script: each part's text parsed, filtered and stringified again.
fn reference_code(parts: usize) -> String {
    format!(
        "let kept = 0, out = 0;\n\
         for (let part = 0; part < {parts}; part++) {{\n\
           const rows = JSON.parse(await tools.echo(part));\n\
           const hits = rows.filter(r => r.score >= 0.5 && r.tag !== \"t3\");\n\
           kept += hits.length;\n\
           out += JSON.stringify(hits).length;\n\
         }}\n\
         return [kept, out];"
    )
}

struct Reference {
    compute_ms: f64,
    wall_ms: f64,
    bytes: usize,
    payload_bytes: usize,
    kept: u64,
    out_chars: u64,
}

/// The reference workload, its compute time counted on this side as the host counts it.
fn reference(
    spawner: &Arc<dyn CodemodeSpawner>,
    bytes: usize,
    parts: usize,
) -> Result<Reference, String> {
    let (payloads, total) = reference_payloads(bytes, parts)?;
    let payload_bytes = payloads.iter().map(String::len).max().unwrap_or(0);
    let p = start(spawner, &reference_code(parts))?;
    // The start plus the delivered results, less the `idle`s: computing while above 0.
    let mut outstanding: u32 = 1;
    let mut since: Option<Instant> = None;
    let mut used = Duration::ZERO;
    let mut started = None;
    let mut seq = 0;
    loop {
        let event = next(&p, "reference")?;
        let now = Instant::now();
        match event {
            ProcessEvent::Message(VmMessage::Started { .. }) => {
                started = Some(now);
                since = Some(now);
            }
            ProcessEvent::Message(VmMessage::Call { id, args, .. }) => {
                let part: usize = args
                    .as_deref()
                    .and_then(|a| a.parse().ok())
                    .filter(|n| *n < parts)
                    .ok_or_else(|| format!("reference: a call with arguments {args:?}"))?;
                seq += 1;
                outstanding += 1;
                since.get_or_insert(now);
                p.deliver(reply(id, Some(payloads[part].clone()), seq));
            }
            ProcessEvent::Message(VmMessage::Idle { .. }) => {
                outstanding = outstanding.saturating_sub(1);
                if outstanding == 0 {
                    if let Some(s) = since.take() {
                        used += now - s;
                    }
                }
            }
            ProcessEvent::Message(_) => {}
            ProcessEvent::End(end) => {
                if let Some(s) = since.take() {
                    used += now - s;
                }
                let value = done_value(end, "reference")?;
                let (kept, out_chars): (u64, u64) = serde_json::from_str(&value)
                    .map_err(|e| format!("reference: value {value}: {e}"))?;
                if kept == 0 || out_chars == 0 {
                    return Err(format!("reference: kept nothing ({value})"));
                }
                return Ok(Reference {
                    compute_ms: ms(used),
                    wall_ms: started.map_or(0.0, |s| ms(now - s)),
                    bytes: total,
                    payload_bytes,
                    kept,
                    out_chars,
                });
            }
        }
    }
}

/// What the stopped child's reader saw.
enum Seen {
    Started,
    Other,
    /// Its output ended (or failed), at that instant.
    End(Instant),
}

fn read_child(mut from: File) -> Receiver<Seen> {
    let (tx, rx) = channel();
    std::thread::spawn(move || loop {
        match read_frame::<ChildFrame>(&mut from) {
            Ok(Some(ChildFrame::Msg(VmMessage::Started { .. }))) => {
                let _ = tx.send(Seen::Started);
            }
            Ok(Some(_)) => {
                let _ = tx.send(Seen::Other);
            }
            Ok(None) | Err(_) => {
                let _ = tx.send(Seen::End(Instant::now()));
                return;
            }
        }
    });
    rx
}

/// A child in native work, stopped after `after`: the time from the stop until its output ended.
fn stop(spawner: &Arc<dyn CodemodeSpawner>, after: Duration) -> Result<f64, String> {
    let start = encode_frame(&HostFrame::Start(StartFrame {
        start: start_of("new Array(2 ** 32 - 1).join(\"\");\nreturn \"never\";"),
        limits: VmLimits::default(),
        compute_ms: CODEMODE_COMPUTE_MS,
    }))
    .map_err(|n| format!("stop: a start frame of {n} bytes"))?;
    let stop_frame = encode_frame(&HostFrame::Stop {}).map_err(|n| format!("{n}"))?;
    let ChildProcess {
        mut to_child,
        from_child,
        mut killer,
    } = spawner.spawn()?;
    let seen = read_child(from_child);
    to_child
        .write_all(&start)
        .map_err(|e| format!("stop: writing the start: {e}"))?;
    loop {
        match seen.recv_timeout(EVENT_WAIT) {
            Ok(Seen::Started) => break,
            Ok(Seen::Other) => {}
            Ok(Seen::End(_)) => return Err("stop: the child ended before `started`".into()),
            Err(_) => return Err("stop: no `started`".into()),
        }
    }
    std::thread::sleep(after);
    let t0 = Instant::now();
    // As `CodemodeProcess::stop`: `stop`, the write end closed, the child killed.
    let _ = to_child.write_all(&stop_frame);
    drop(to_child);
    killer.kill();
    loop {
        match seen.recv_timeout(EVENT_WAIT) {
            Ok(Seen::End(at)) => return Ok(ms(at.saturating_duration_since(t0))),
            Ok(Seen::Other) => return Err("stop: the child finished the join".into()),
            Ok(Seen::Started) => {}
            Err(_) => {
                return Err(format!(
                    "stop: the child's output did not end within {} s",
                    EVENT_WAIT.as_secs()
                ))
            }
        }
    }
}

/// Runs every measurement on children from `spawner`, one at a time. Blocking: on Android, call
/// it from a thread of the app's own, never a tokio thread (`jni/mod.rs`).
pub fn run(spawner: Arc<dyn CodemodeSpawner>, args: &ProbeArgs) -> Result<Probe, String> {
    if args.spawns == 0 {
        return Err("spawns must be at least 1".into());
    }
    let spawn_ms = (0..args.spawns)
        .map(|_| spawn_once(&spawner))
        .collect::<Result<Vec<_>, _>>()?;
    let (roundtrip_ms, roundtrip_total_ms) = roundtrips(&spawner, args.roundtrips)?;
    let r = reference(&spawner, args.reference_bytes, args.reference_parts)?;
    let stop_ms = stop(&spawner, Duration::from_millis(args.stop_after_ms))?;
    Ok(Probe {
        spawn_median_ms: median(&spawn_ms),
        spawn_ms,
        roundtrip_ms,
        roundtrip_total_ms,
        reference_ms: r.compute_ms,
        reference_wall_ms: r.wall_ms,
        reference_bytes: r.bytes,
        reference_payload_bytes: r.payload_bytes,
        reference_kept: r.kept,
        reference_out_chars: r.out_chars,
        stop_ms,
        compute_ms: CODEMODE_COMPUTE_MS,
    })
}
