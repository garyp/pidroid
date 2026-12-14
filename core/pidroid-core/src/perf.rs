//! Test-only (`test-hooks`): the measurement of the isolated runtime's cost (Phase 4 Task 11,
//! the design's "Measurement method"), shared by the debug APK's `turnTimes` op
//! (`jni/debug.rs`) and the desktop cross-check (`tests/runtime_remote.rs`,
//! `turn_times_cross_check`, `#[ignore]`d).
//!
//! - [`SwitchFactory`] runs each new runtime in a child ([`RemoteFactory`], the default) or in
//!   process ([`QuickJsFactory`]), as last [`SwitchFactory::select`]ed, and counts the host calls
//!   of every runtime it starts ([`HostStats`]).
//! - [`measure_turn`] submits one `pidroid-perf:` turn to the mock model
//!   (`test_support::mock_provider::PERF_MARKER`) and times it: wall, the mock's serve time,
//!   the first token, and each chunk from the mock's write to the first UI feed push
//!   ([`Agent::ui_window`]) that shows it.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::FutureExt;
use serde_json::{json, Value};
use test_support::mock_provider::MockProvider;

use crate::agent::{store_provider_key, Agent, AgentConfig, SubmitOutcome};
use crate::runtime::{
    AgentRuntime, HostFn, HostTable, Message, ModuleSource, QuickJsFactory, RuntimeError,
    RuntimeFactory, RuntimeLimits,
};
use crate::runtime_child::RemoteFactory;
use crate::secrets::{FileKeyCipher, PlainKey, SecretCipher};

/// One host function's calls since the last [`HostStats::reset`].
#[derive(Default)]
struct NameStats {
    calls: AtomicU64,
    /// The arguments' bytes: the JSON text plus every buffer.
    bytes_in: AtomicU64,
    /// The replies' bytes, the same way.
    bytes_out: AtomicU64,
}

/// Host calls by name, counted across every runtime a [`SwitchFactory`] starts.
#[derive(Default)]
pub struct HostStats {
    names: Mutex<BTreeMap<String, Arc<NameStats>>>,
}

/// A message's bytes as they cross: the JSON text and the buffers.
fn message_bytes(m: &Message) -> u64 {
    (m.json.len() + m.bufs.iter().map(Vec::len).sum::<usize>()) as u64
}

impl HostStats {
    fn of(&self, name: &str) -> Arc<NameStats> {
        self.names
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(name.to_string())
            .or_default()
            .clone()
    }

    /// `host` with every function counted under its name.
    pub fn wrap(&self, host: HostTable) -> HostTable {
        host.into_iter()
            .map(|(name, f)| {
                let stats = self.of(&name);
                let counted: HostFn = Arc::new(move |msg: Message| {
                    stats.calls.fetch_add(1, Ordering::Relaxed);
                    stats
                        .bytes_in
                        .fetch_add(message_bytes(&msg), Ordering::Relaxed);
                    let stats = stats.clone();
                    f(msg)
                        .map(move |r| {
                            if let Ok(m) = &r {
                                stats
                                    .bytes_out
                                    .fetch_add(message_bytes(m), Ordering::Relaxed);
                            }
                            r
                        })
                        .boxed()
                });
                (name, counted)
            })
            .collect()
    }

    /// Zeroes every count.
    pub fn reset(&self) {
        for s in self
            .names
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
        {
            s.calls.store(0, Ordering::Relaxed);
            s.bytes_in.store(0, Ordering::Relaxed);
            s.bytes_out.store(0, Ordering::Relaxed);
        }
    }

    /// The names called since the last reset: `(calls, bytes in, bytes out)`.
    pub fn snapshot(&self) -> BTreeMap<String, (u64, u64, u64)> {
        self.names
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(n, s)| {
                (
                    n.clone(),
                    (
                        s.calls.load(Ordering::Relaxed),
                        s.bytes_in.load(Ordering::Relaxed),
                        s.bytes_out.load(Ordering::Relaxed),
                    ),
                )
            })
            .filter(|(_, (calls, _, _))| *calls > 0)
            .collect()
    }
}

/// The debug build's runtime factory: in a child (the default, as the release build's) or in
/// process, as last selected (debug op `selectRuntime`); the choice applies to each runtime
/// started after it (the next agent start or runtime restart). Counts every runtime's host calls.
pub struct SwitchFactory {
    remote_on: AtomicBool,
    remote: Arc<RemoteFactory>,
    stats: Arc<HostStats>,
}

impl SwitchFactory {
    /// In a child until [`SwitchFactory::select`]ed otherwise.
    pub fn new(remote: Arc<RemoteFactory>) -> Self {
        Self {
            remote_on: AtomicBool::new(true),
            remote,
            stats: Arc::default(),
        }
    }

    /// Runtimes started from now on run in a child (`true`) or in process.
    pub fn select(&self, remote: bool) {
        self.remote_on.store(remote, Ordering::SeqCst);
    }

    pub fn remote_selected(&self) -> bool {
        self.remote_on.load(Ordering::SeqCst)
    }

    /// The child runtimes' factory (its test hooks: `kill_runtime_child`, `last_pid`).
    pub fn remote(&self) -> &Arc<RemoteFactory> {
        &self.remote
    }

    pub fn stats(&self) -> &Arc<HostStats> {
        &self.stats
    }
}

impl RuntimeFactory for SwitchFactory {
    fn chunks_in_core(&self) -> bool {
        !self.remote_on.load(Ordering::SeqCst)
    }

    fn spawn(
        &self,
        limits: RuntimeLimits,
        host: HostTable,
        modules: Arc<dyn ModuleSource>,
    ) -> Result<Arc<dyn AgentRuntime>, RuntimeError> {
        let host = self.stats.wrap(host);
        if self.remote_selected() {
            self.remote.spawn(limits, host, modules)
        } else {
            QuickJsFactory.spawn(limits, host, modules)
        }
    }
}

/// Every shipped built-in's origin and every sign-in origin, rewritten to the mock `to` (as the
/// debug core's own agent: `jni::builtin_mock_rewrites`).
pub fn mock_rewrites(to: &str) -> Vec<(String, String)> {
    let mut origins: Vec<String> = crate::providers::builtin_origins()
        .map(str::to_string)
        .collect();
    for o in crate::providers::auth_origins() {
        if !origins.contains(&o) {
            origins.push(o);
        }
    }
    origins.into_iter().map(|o| (o, to.to_string())).collect()
}

/// The provider key of every probe agent: never a real key.
pub const TEST_KEY: &str = "test-key";

/// A config for a scratch agent in the fresh directory `dir` (emptied first): a plain (kind 0)
/// key, [`TEST_KEY`] stored for the first built-in row, every built-in origin rewritten to
/// `mock_origin`, and `factory`'s runtimes.
pub fn probe_config(
    dir: &Path,
    mock_origin: Option<&str>,
    factory: Arc<dyn RuntimeFactory>,
) -> Result<AgentConfig, String> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    }
    let cipher: Arc<dyn SecretCipher> = Arc::new(
        FileKeyCipher::open_or_create(&dir.join("keys"), &PlainKey).map_err(|e| e.to_string())?,
    );
    let mut cfg = AgentConfig::new(dir.to_path_buf(), cipher.clone());
    if let Some(to) = mock_origin {
        cfg.origin_rewrites = mock_rewrites(to);
    }
    cfg.runtime_factory = factory;
    let row = crate::providers::BUILTINS
        .first()
        .ok_or("no built-in provider ships")?;
    store_provider_key(dir, cipher, row.id, TEST_KEY).map_err(|e| e.to_string())?;
    Ok(cfg)
}

/// A new conversation on the first model pi-ai lists for the keyed row, at its first thinking
/// level, selected so the UI feed shows it: its id.
pub async fn perf_conversation(agent: &Agent) -> Result<String, String> {
    let row = crate::providers::BUILTINS
        .first()
        .ok_or("no built-in provider ships")?;
    let models = agent.models().await.map_err(|e| e.to_string())?;
    let model = models
        .iter()
        .find(|m| m.provider == row.id)
        .ok_or_else(|| format!("no model of {} is listed", row.id))?;
    let level = model
        .thinking_levels
        .first()
        .ok_or_else(|| format!("{} has no thinking level", model.id))?;
    let choice = crate::models::AgentChoice {
        provider: row.id.to_owned(),
        model_id: model.id.clone(),
        thinking_level: level.clone(),
    };
    let id = agent
        .create_conversation(Some(&choice))
        .await
        .map_err(|e| e.to_string())?;
    agent
        .select_conversation(&id)
        .await
        .map_err(|e| e.to_string())?;
    Ok(id)
}

/// A perf turn: `first` chunks, then (when `closing` > 0) three tool calls and `closing` more
/// chunks, `gap_ms` apart. Turn T is 200/100; the long-reply turn is 2,000/0.
#[derive(Debug, Clone, Copy)]
pub struct TurnSpec {
    pub first: usize,
    pub closing: usize,
    pub gap_ms: u64,
}

impl TurnSpec {
    fn chunks(&self) -> usize {
        self.first + self.closing
    }

    /// The turn's text: the perf marker with this turn's `tag`.
    fn marker(&self, tag: &str) -> String {
        format!(
            "{}{}:{}:{}:{tag}",
            test_support::mock_provider::PERF_MARKER,
            self.first,
            self.closing,
            self.gap_ms
        )
    }
}

/// One measured turn.
#[derive(Debug, Clone)]
pub struct TurnTimes {
    /// From the submit to its answer.
    pub wall_ms: f64,
    /// The mock's serve time, summed over the turn's model requests.
    pub serve_ms: f64,
    /// From the submit to the first feed push that shows chunk 0.
    pub first_token_ms: Option<f64>,
    /// Each chunk's delay from the mock's write to the first feed push that shows it, by chunk.
    pub delays_ms: Vec<f64>,
    /// Chunks the mock wrote that no feed push showed within the wait after the answer.
    pub unseen: usize,
    /// Host calls by name: `(calls, bytes in, bytes out)`.
    pub calls: BTreeMap<String, (u64, u64, u64)>,
}

/// `{calls, frames, bytesIn, bytesOut}` per name, each divided by `per`; `frames` is the frames
/// the calls cost across the pipes (each host call is one `HostCall` frame and one `HostReply`
/// frame, below 16 MiB each) when `remote`, else 0.
fn calls_json(calls: &BTreeMap<String, (u64, u64, u64)>, remote: bool, per: f64) -> Value {
    let m: serde_json::Map<String, Value> = calls
        .iter()
        .map(|(n, (c, i, o))| {
            let frames = if remote { 2 * c } else { 0 };
            (
                n.clone(),
                json!({
                    "calls": *c as f64 / per,
                    "frames": frames as f64 / per,
                    "bytesIn": *i as f64 / per,
                    "bytesOut": *o as f64 / per,
                }),
            )
        })
        .collect();
    Value::Object(m)
}

impl TurnTimes {
    /// `{wallMs, serveMs, overheadMs, firstTokenMs, chunks, delayMedianMs, delayP95Ms,
    /// delayMaxMs, unseen, calls}` ([`calls_json`]).
    pub fn to_json(&self, remote: bool) -> Value {
        json!({
            "wallMs": self.wall_ms,
            "serveMs": self.serve_ms,
            "overheadMs": self.wall_ms - self.serve_ms,
            "firstTokenMs": self.first_token_ms,
            "chunks": self.delays_ms.len(),
            "delayMedianMs": median(&self.delays_ms),
            "delayP95Ms": percentile(&self.delays_ms, 95.0),
            "delayMaxMs": self.delays_ms.iter().copied().fold(0.0, f64::max),
            "unseen": self.unseen,
            "calls": calls_json(&self.calls, remote, 1.0),
        })
    }
}

/// A block of turns of one kind in one mode: `{remote, turns: [TurnTimes::to_json], wallMedianMs,
/// serveMedianMs, overheadMedianMs, firstTokenMedianMs, delayMedianMs, delayP95Ms (every chunk
/// of every turn pooled), unseen, callsPerTurn}`.
pub fn block_json(turns: &[TurnTimes], remote: bool) -> Value {
    let wall: Vec<f64> = turns.iter().map(|t| t.wall_ms).collect();
    let serve: Vec<f64> = turns.iter().map(|t| t.serve_ms).collect();
    let overhead: Vec<f64> = turns.iter().map(|t| t.wall_ms - t.serve_ms).collect();
    let first: Vec<f64> = turns.iter().filter_map(|t| t.first_token_ms).collect();
    let delays: Vec<f64> = turns
        .iter()
        .flat_map(|t| t.delays_ms.iter().copied())
        .collect();
    let mut calls: BTreeMap<String, (u64, u64, u64)> = BTreeMap::new();
    for t in turns {
        for (n, (c, i, o)) in &t.calls {
            let e = calls.entry(n.clone()).or_default();
            e.0 += c;
            e.1 += i;
            e.2 += o;
        }
    }
    json!({
        "remote": remote,
        "turns": turns.iter().map(|t| t.to_json(remote)).collect::<Vec<_>>(),
        "wallMedianMs": median(&wall),
        "serveMedianMs": median(&serve),
        "overheadMedianMs": median(&overhead),
        "firstTokenMedianMs": median(&first),
        "delayMedianMs": median(&delays),
        "delayP95Ms": percentile(&delays, 95.0),
        "unseen": turns.iter().map(|t| t.unseen).sum::<usize>(),
        "callsPerTurn": calls_json(&calls, remote, turns.len().max(1) as f64),
    })
}

/// Runs `turns` turns of `spec` in `conversation` ([`measure_turn`]), request ids
/// `<prefix>-<i>`.
pub async fn run_turns(
    agent: &Agent,
    mock: &MockProvider,
    stats: &HostStats,
    conversation: &str,
    prefix: &str,
    spec: TurnSpec,
    turns: usize,
) -> Result<Vec<TurnTimes>, String> {
    let mut out = Vec::with_capacity(turns);
    for i in 0..turns {
        out.push(
            measure_turn(
                agent,
                mock,
                stats,
                conversation,
                &format!("{prefix}-{i}"),
                spec,
            )
            .await?,
        );
    }
    Ok(out)
}

/// The highest `[<tag>.<i>]` chunk marker in `text`, if any (earlier turns' chunks carry other
/// tags).
fn last_marker(text: &str, tag: &str) -> Option<usize> {
    let head = format!("[{tag}.");
    let mut end = text.len();
    while let Some(open) = text[..end].rfind(&head) {
        let rest = &text[open + head.len()..];
        if let Some(close) = rest.find(']') {
            if let Ok(i) = rest[..close].parse::<usize>() {
                return Some(i);
            }
        }
        end = open;
    }
    None
}

/// How long [`measure_turn`] waits after the answer for the feed to show the last chunks.
const FEED_SETTLE: Duration = Duration::from_secs(3);

/// Runs one `spec` turn in `conversation` and times it ([`TurnTimes`]). The mock's perf log and
/// `stats` are cleared first. A turn that does not answer (parked, dropped, failed) is an error.
pub async fn measure_turn(
    agent: &Agent,
    mock: &MockProvider,
    stats: &HostStats,
    conversation: &str,
    request_id: &str,
    spec: TurnSpec,
) -> Result<TurnTimes, String> {
    let n = spec.chunks();
    mock.perf_take();
    stats.reset();
    let seen: Arc<Mutex<Vec<Option<Instant>>>> = Arc::new(Mutex::new(vec![None; n]));
    let mut rx = agent.ui_window();
    rx.borrow_and_update();
    // The request id, kept to the tag's characters, tells this turn's chunks from earlier ones.
    let tag: String = request_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    let watcher = {
        let seen = seen.clone();
        let tag = tag.clone();
        tokio::spawn(async move {
            while rx.changed().await.is_ok() {
                let now = Instant::now();
                let push = rx.borrow_and_update().clone();
                let Some(push) = push else { continue };
                let mut top = push
                    .live
                    .streaming
                    .as_deref()
                    .and_then(|t| last_marker(t, &tag));
                if let Some(entries) = &push.entries {
                    for e in entries.iter().rev().take(4) {
                        if let crate::ui::conversation::FeedEntry::Assistant { text, .. } = e {
                            top = top.max(last_marker(text, &tag));
                        }
                    }
                }
                if let Some(top) = top {
                    let mut seen = seen.lock().unwrap_or_else(|e| e.into_inner());
                    for s in seen.iter_mut().take(top + 1) {
                        s.get_or_insert(now);
                    }
                }
            }
        })
    };
    let t0 = Instant::now();
    let outcome = agent
        .submit(&spec.marker(&tag), request_id, Some(conversation))
        .await;
    let wall = t0.elapsed();
    let settle = Instant::now() + FEED_SETTLE;
    while Instant::now() < settle
        && seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(Option::is_none)
    {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    watcher.abort();
    match outcome {
        Ok(SubmitOutcome::Answered) => {}
        other => return Err(format!("the perf turn ended {other:?}")),
    }
    let log = mock.perf_take();
    let seen = seen.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut delays = Vec::with_capacity(n);
    let mut unseen = 0;
    for (i, sent) in log.sent.iter().enumerate().take(n) {
        match (sent, seen.get(i).copied().flatten()) {
            (Some(s), Some(f)) => {
                delays.push(f.saturating_duration_since(*s).as_secs_f64() * 1000.0)
            }
            (Some(_), None) => unseen += 1,
            _ => {}
        }
    }
    if log.sent.len() < n {
        return Err(format!("the mock wrote {} of {n} chunks", log.sent.len()));
    }
    Ok(TurnTimes {
        wall_ms: wall.as_secs_f64() * 1000.0,
        serve_ms: log.serve.iter().map(Duration::as_secs_f64).sum::<f64>() * 1000.0,
        first_token_ms: seen
            .first()
            .copied()
            .flatten()
            .map(|f| f.saturating_duration_since(t0).as_secs_f64() * 1000.0),
        delays_ms: delays,
        unseen,
        calls: stats.snapshot(),
    })
}

/// The median of `xs` (the mean of the middle two for an even count); 0 when empty.
pub fn median(xs: &[f64]) -> f64 {
    percentile(xs, 50.0)
}

/// The `p`th percentile of `xs` (nearest rank, the median the mean of the middle two); 0 when
/// empty.
pub fn percentile(xs: &[f64], p: f64) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    let mut v = xs.to_vec();
    v.sort_by(f64::total_cmp);
    if p == 50.0 {
        let m = v.len() / 2;
        return if v.len() % 2 == 1 {
            v[m]
        } else {
            (v[m - 1] + v[m]) / 2.0
        };
    }
    let rank = ((p / 100.0) * v.len() as f64).ceil() as usize;
    v[rank.clamp(1, v.len()) - 1]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_marker_finds_the_highest_chunk() {
        assert_eq!(last_marker("[t.0] [t.1] [t.2] ", "t"), Some(2));
        assert_eq!(last_marker("[t.0] [t.1] [t.2", "t"), Some(1));
        assert_eq!(last_marker("[u.9] [t.1] [u.10] ", "t"), Some(1));
        assert_eq!(last_marker("no chunks [t.x]", "t"), None);
        assert_eq!(last_marker("", "t"), None);
    }

    #[test]
    fn percentiles() {
        let xs: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(median(&xs), 50.5);
        assert_eq!(percentile(&xs, 95.0), 95.0);
        assert_eq!(percentile(&[], 95.0), 0.0);
    }
}
