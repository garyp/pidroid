//! The kernel's side of starting and watching the trusted process (the isolated `:trusted`
//! service; `docs/superpowers/specs/2026-12-28-trusted-side-design.md`). The process so far only
//! answers pings: it decides nothing, and nothing in the core waits on it. The supervisor starts
//! it, pings it while the app process lives, starts it again with backoff when it ends, and keeps
//! a [`record`] of how often Android stopped PiDroid's processes and what the process costs.
//!
//! It runs on a thread of its own and takes no wakelock, alarm or service: a ping is sent only
//! when the app process happens to be running.

pub mod record;

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pidroid_runtime::trusted_wire::{TrustedChild, TrustedCore, TRUSTED_VERSION};
use pidroid_runtime::wire::{read_frame, write_frame};
use serde_json::{json, Value};

use crate::runtime_child::ChildProcess;
use record::Record;

/// The payload of the larger ping, the size of a request a real trusted side would be passed.
pub const BIG_PING_BYTES: usize = 4096;
/// The payload of the small ping.
const SMALL_PING: &str = "ping";
/// A gap this far beyond the wait asked for means the app process was not running (Android froze
/// it), so the time since a ping says nothing about the trusted process.
const PAUSED: Duration = Duration::from_secs(5);

/// What the platform does for the supervisor.
pub trait TrustedPlatform: Send + Sync + 'static {
    /// A new trusted process. Blocking (Android binds a service).
    fn spawn(&self) -> Result<ChildProcess, String>;

    /// Android's facts (`ProcessFacts.kt`), as JSON; `None` where there are none.
    fn facts(&self) -> Option<String>;
}

/// The supervisor's times.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    pub ping_every: Duration,
    /// How long for the bundle to load.
    pub ready_within: Duration,
    /// A ping unanswered this long is counted.
    pub slow_after: Duration,
    /// A ping unanswered this long ends the process.
    pub dead_after: Duration,
    pub backoff_first: Duration,
    pub backoff_max: Duration,
    /// A process that lived this long resets the backoff.
    pub steady_after: Duration,
    /// When, after a death, Android's exit record is asked for again (it is written late).
    pub facts_after_death: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            ping_every: Duration::from_secs(60),
            ready_within: Duration::from_secs(30),
            slow_after: Duration::from_secs(10),
            dead_after: Duration::from_secs(60),
            backoff_first: Duration::from_secs(1),
            backoff_max: Duration::from_secs(300),
            steady_after: Duration::from_secs(300),
            facts_after_death: Duration::from_secs(3),
        }
    }
}

enum Msg {
    Begin,
    Front(bool),
    Frame(u64, TrustedChild, Vec<Vec<u8>>),
    Closed(u64),
    Stop,
}

/// A running supervisor; dropping it ends the trusted process.
pub struct Supervisor {
    tx: Sender<Msg>,
}

impl Supervisor {
    /// A supervisor keeping its record at `record`, which starts nothing until
    /// [`Supervisor::begin`].
    pub fn new(platform: Arc<dyn TrustedPlatform>, record: PathBuf, timing: Timing) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let frames = tx.clone();
        let started = std::thread::Builder::new()
            .name("pidroid-trusted".into())
            .spawn(move || Loop::new(platform, record, timing, frames).run(rx));
        if let Err(e) = started {
            log::warn!("trusted supervisor: {e}");
        }
        Self { tx }
    }

    /// Starts the trusted process and keeps it from now on.
    pub fn begin(&self) {
        let _ = self.tx.send(Msg::Begin);
    }

    /// The app came to the front (`true`) or left it.
    pub fn ui_visible(&self, visible: bool) {
        let _ = self.tx.send(Msg::Front(visible));
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

struct Ping {
    id: u64,
    big: bool,
    sent: Instant,
    counted: bool,
}

struct Running {
    child: ChildProcess,
    generation: u64,
    asked: Instant,
    ready: Option<Instant>,
    pid: Option<u32>,
    ping: Option<Ping>,
    next_ping: Instant,
}

struct Loop {
    platform: Arc<dyn TrustedPlatform>,
    path: PathBuf,
    timing: Timing,
    frames: Sender<Msg>,
    record: Record,
    begun: bool,
    running: Option<Running>,
    generation: u64,
    ping_id: u64,
    /// Ends in a row without a steady run.
    failures: u32,
    retry_at: Instant,
    facts_at: Option<Instant>,
    /// Set while the app is at the front and the process is not yet known to answer.
    wanted: Option<Instant>,
    was_ready: bool,
}

impl Loop {
    fn new(
        platform: Arc<dyn TrustedPlatform>,
        path: PathBuf,
        timing: Timing,
        frames: Sender<Msg>,
    ) -> Self {
        let now = now_ms();
        let record = Record::load(&path, now);
        Self {
            platform,
            path,
            timing,
            frames,
            record,
            begun: false,
            running: None,
            generation: 0,
            ping_id: 0,
            failures: 0,
            retry_at: Instant::now(),
            facts_at: None,
            wanted: None,
            was_ready: false,
        }
    }

    fn run(mut self, rx: Receiver<Msg>) {
        self.record.running = false;
        self.record.app_starts += 1;
        self.record.event(now_ms(), "appStart", json!({}));
        self.save();
        loop {
            let wait = self.next_due().map_or(Duration::from_secs(3600), |at| {
                at.saturating_duration_since(Instant::now())
            });
            let before = Instant::now();
            let msg = rx.recv_timeout(wait);
            if before.elapsed() > wait + PAUSED {
                if let Some(ping) = self.running.as_mut().and_then(|r| r.ping.as_mut()) {
                    ping.sent = Instant::now();
                }
            }
            match msg {
                Ok(Msg::Begin) => {
                    self.begun = true;
                    self.retry_at = Instant::now();
                }
                Ok(Msg::Front(true)) => self.front(),
                Ok(Msg::Front(false)) => self.wanted = None,
                Ok(Msg::Frame(generation, frame, bufs)) => self.frame(generation, frame, bufs),
                Ok(Msg::Closed(generation)) => {
                    if self
                        .running
                        .as_ref()
                        .is_some_and(|r| r.generation == generation)
                    {
                        self.ended("its pipe closed");
                    }
                }
                Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.due();
        }
        if let Some(running) = self.running.take() {
            running.child.kill();
        }
    }

    fn save(&self) {
        if let Err(e) = self.record.save(&self.path) {
            log::warn!("trusted supervisor: the record: {e}");
        }
    }

    /// The next moment something is to be done without a message.
    fn next_due(&self) -> Option<Instant> {
        let process = match &self.running {
            None => self.begun.then_some(self.retry_at),
            Some(r) => Some(match (&r.ready, &r.ping) {
                (None, _) => r.asked + self.timing.ready_within,
                (Some(_), None) => r.next_ping,
                (Some(_), Some(p)) if !p.counted => p.sent + self.timing.slow_after,
                (Some(_), Some(p)) => p.sent + self.timing.dead_after,
            }),
        };
        [process, self.facts_at].into_iter().flatten().min()
    }

    fn due(&mut self) {
        let now = Instant::now();
        if self.facts_at.is_some_and(|at| at <= now) {
            self.facts_at = None;
            self.facts();
            self.save();
        }
        let Some(r) = &mut self.running else {
            if self.begun && self.retry_at <= now {
                self.spawn();
            }
            return;
        };
        if r.ready.is_none() {
            if r.asked + self.timing.ready_within <= now {
                self.ended("it did not load");
            }
            return;
        }
        match &mut r.ping {
            None if r.next_ping <= now => self.ping(false),
            Some(p) if p.sent + self.timing.dead_after <= now => self.ended("no answer to a ping"),
            Some(p) if !p.counted && p.sent + self.timing.slow_after <= now => {
                p.counted = true;
                self.record.unanswered += 1;
                self.record.event(now_ms(), "slowPing", json!({}));
                self.save();
            }
            _ => {}
        }
    }

    fn spawn(&mut self) {
        let asked = Instant::now();
        let child = match self.platform.spawn() {
            Ok(child) => child,
            Err(e) => return self.failed(&e),
        };
        let mut from = match child.from_child.try_clone() {
            Ok(from) => from,
            Err(e) => {
                child.kill();
                return self.failed(&e.to_string());
            }
        };
        self.generation += 1;
        let generation = self.generation;
        let frames = self.frames.clone();
        let reader = std::thread::Builder::new()
            .name("pidroid-trusted-read".into())
            .spawn(move || {
                while let Ok((frame, bufs)) = read_frame::<TrustedChild>(&mut from) {
                    if frames.send(Msg::Frame(generation, frame, bufs)).is_err() {
                        return;
                    }
                }
                let _ = frames.send(Msg::Closed(generation));
            });
        if let Err(e) = reader {
            child.kill();
            return self.failed(&e.to_string());
        }
        self.running = Some(Running {
            pid: child.pid(),
            child,
            generation,
            asked,
            ready: None,
            ping: None,
            next_ping: asked,
        });
    }

    /// No process was started: counted, and tried again later.
    fn failed(&mut self, why: &str) {
        log::warn!("trusted process: {why}");
        self.record.spawn_failures += 1;
        self.record
            .event(now_ms(), "startFailed", json!({"why": why}));
        self.back_off();
        self.save();
    }

    fn back_off(&mut self) {
        let delay = self
            .timing
            .backoff_first
            .saturating_mul(1u32 << self.failures.min(16))
            .min(self.timing.backoff_max);
        self.failures += 1;
        self.retry_at = Instant::now() + delay;
    }

    /// The running process ended, or must.
    fn ended(&mut self, why: &str) {
        let Some(r) = self.running.take() else {
            return;
        };
        r.child.kill();
        self.record.running = false;
        let Some(ready) = r.ready else {
            return self.failed(why);
        };
        if ready.elapsed() >= self.timing.steady_after {
            self.failures = 0;
        }
        log::warn!("trusted process ended: {why}");
        let state = self.facts().map_or(Value::Null, |f| f["now"].clone());
        self.record.restarted(now_ms(), r.pid, why, state);
        self.back_off();
        // The app is waiting at the front: start it again at once.
        if self.wanted.is_some() {
            self.retry_at = Instant::now();
        }
        self.facts_at = Some(Instant::now() + self.timing.facts_after_death);
        self.save();
    }

    /// Takes Android's facts into the record and returns them.
    fn facts(&mut self) -> Option<Value> {
        let facts: Value = serde_json::from_str(&self.platform.facts()?).ok()?;
        self.record.facts(&facts);
        Some(facts)
    }

    fn front(&mut self) {
        self.wanted = Some(Instant::now());
        match &self.running {
            None => self.retry_at = Instant::now(),
            // A process Android froze or killed shows at once.
            Some(r) if r.ready.is_some() && r.ping.is_none() => self.ping(false),
            Some(_) => {}
        }
    }

    fn ping(&mut self, big: bool) {
        self.ping_id += 1;
        let id = self.ping_id;
        let Some(r) = self.running.as_mut() else {
            return;
        };
        let payload = if big {
            "x".repeat(BIG_PING_BYTES)
        } else {
            SMALL_PING.to_string()
        };
        let sent = Instant::now();
        if write_frame(
            &mut r.child.to_child,
            &TrustedCore::Ping { id },
            &[payload.into_bytes()],
        )
        .is_err()
        {
            return self.ended("its pipe broke");
        }
        r.ping = Some(Ping {
            id,
            big,
            sent,
            counted: false,
        });
    }

    fn frame(&mut self, generation: u64, frame: TrustedChild, bufs: Vec<Vec<u8>>) {
        let Some(r) = self.running.as_mut().filter(|r| r.generation == generation) else {
            return;
        };
        match frame {
            TrustedChild::Ready { version, pid } if r.ready.is_none() => {
                if version != TRUSTED_VERSION {
                    return self.ended("it speaks another version");
                }
                let asked = r.asked;
                r.ready = Some(Instant::now());
                r.pid = Some(pid);
                r.next_ping = Instant::now();
                self.record.running = true;
                self.record.started(asked.elapsed().as_millis() as u64);
                if let (Some(since), true) = (self.wanted.take(), self.was_ready) {
                    let ms = since.elapsed().as_millis() as u64;
                    self.record.ready_after_return(ms);
                    self.record
                        .event(now_ms(), "readyAfterReturn", json!({"ms": ms}));
                }
                self.was_ready = true;
                self.facts();
                self.save();
            }
            TrustedChild::Pong {
                id,
                pss_kb,
                private_kb,
            } => {
                let Some(ping) = r.ping.take_if(|p| p.id == id) else {
                    return;
                };
                let micros = ping.sent.elapsed().as_micros() as u64;
                let size = bufs.first().map_or(0, Vec::len);
                r.next_ping = Instant::now() + self.timing.ping_every;
                let want = if ping.big {
                    BIG_PING_BYTES
                } else {
                    SMALL_PING.len()
                };
                if size != want {
                    return self.ended("a wrong answer to a ping");
                }
                self.wanted = None;
                self.record.ping(ping.big, micros);
                self.record.memory(pss_kb, private_kb);
                if ping.big {
                    self.facts();
                    self.save();
                } else {
                    self.ping(true);
                }
            }
            TrustedChild::Ready { .. } => self.ended("it loaded twice"),
        }
    }
}

/// Test and desktop platform: `pidroid-runtime trusted` children, and no Android facts.
pub struct DesktopTrusted(pub PathBuf);

impl TrustedPlatform for DesktopTrusted {
    fn spawn(&self) -> Result<ChildProcess, String> {
        crate::runtime_child::spawn_capped(
            &self.0,
            &["trusted"],
            crate::runtime_child::RUNTIME_CHILD_MEMORY_BYTES,
        )
    }

    fn facts(&self) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests;
