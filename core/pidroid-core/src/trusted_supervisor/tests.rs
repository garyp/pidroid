use std::fs::File;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;

/// A trusted process as a thread on two pipes, whose behaviour the test sets.
#[derive(Default)]
struct Fake {
    spawned: AtomicU32,
    refuse: AtomicBool,
    /// Loads and then answers nothing.
    silent: AtomicBool,
    /// The exit records Android keeps, newest last.
    exits: Mutex<Vec<Value>>,
    /// Android's reason for a death is UNKNOWN until this many readings were made.
    unknown_reads: AtomicU32,
    /// Added to the clock: the time the app process was frozen.
    skew: Arc<Mutex<Duration>>,
    /// The app process is frozen during the first spawn (which then fails), load or ping.
    freeze_spawn: AtomicBool,
    freeze_load: AtomicBool,
    freeze_ping: Arc<AtomicBool>,
    /// The newest child's output, which dropping ends the child.
    output: Arc<Mutex<Option<File>>>,
}

impl Fake {
    fn die(&self) {
        self.exits.lock().unwrap().push(json!({
            "process": "app.pidroid:trusted", "pid": self.spawned.load(Ordering::SeqCst),
            "atMs": now_ms(), "reason": "LOW_MEMORY", "status": 0, "description": "",
        }));
        self.output.lock().unwrap().take();
    }
}

fn pipe() -> (File, File) {
    let (read, write) = std::io::pipe().unwrap();
    (
        File::from(OwnedFd::from(read)),
        File::from(OwnedFd::from(write)),
    )
}

/// How long a test freeze lasts.
const FREEZE: Duration = Duration::from_secs(3600);

/// Freezes the app process: the clock jumps, and the supervisor has time to notice.
fn freeze(skew: &Mutex<Duration>) {
    *skew.lock().unwrap() += FREEZE;
    std::thread::sleep(Duration::from_millis(100));
}

impl TrustedPlatform for Fake {
    fn clock(&self) -> Instant {
        Instant::now() + *self.skew.lock().unwrap()
    }

    fn spawn(&self) -> Result<ChildProcess, String> {
        if self.freeze_spawn.swap(false, Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(50));
            freeze(&self.skew);
            return Err("timed out".into());
        }
        if self.refuse.load(Ordering::SeqCst) {
            return Err("refused".into());
        }
        let n = self.spawned.fetch_add(1, Ordering::SeqCst) + 1;
        let (mut child_in, to_child) = pipe();
        let (from_child, mut child_out) = pipe();
        let ready = TrustedChild::Ready {
            version: TRUSTED_VERSION,
            pid: n,
        };
        let load_freeze = self
            .freeze_load
            .swap(false, Ordering::SeqCst)
            .then(|| self.skew.clone());
        if load_freeze.is_none() {
            write_frame(&mut child_out, &ready, &[]).unwrap();
        }
        let output = self.output.clone();
        *output.lock().unwrap() = Some(child_out);
        let silent = self.silent.load(Ordering::SeqCst);
        let (ping_freeze, skew) = (self.freeze_ping.clone(), self.skew.clone());
        std::thread::spawn(move || {
            if let Some(skew) = load_freeze {
                std::thread::sleep(Duration::from_millis(50));
                freeze(&skew);
                if let Some(out) = output.lock().unwrap().as_mut() {
                    write_frame(out, &ready, &[]).unwrap();
                }
            }
            while let Ok((TrustedCore::Ping { id }, bufs)) = read_frame(&mut child_in) {
                if silent {
                    continue;
                }
                if ping_freeze.swap(false, Ordering::SeqCst) {
                    freeze(&skew);
                }
                if let Some(out) = output.lock().unwrap().as_mut() {
                    let pong = TrustedChild::Pong {
                        id,
                        pss_kb: Some(100),
                        private_kb: Some(50),
                        swap_pss_kb: Some(7),
                    };
                    let _ = write_frame(out, &pong, &bufs);
                }
            }
        });
        Ok(ChildProcess::new(to_child, from_child, Some(n), || {}))
    }

    fn facts(&self) -> Option<String> {
        let mut exits = self.exits.lock().unwrap().clone();
        let unknown = !exits.is_empty()
            && self
                .unknown_reads
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_ok();
        if unknown {
            for e in &mut exits {
                e["reason"] = "UNKNOWN".into();
            }
        }
        let facts = json!({
            "now": {"atMs": now_ms(), "availableBytes": 9, "thresholdBytes": 3, "screenOn": true},
            "phone": {"model": "m"},
            "exits": exits,
        });
        Some(facts.to_string())
    }
}

fn timing() -> Timing {
    let ms = Duration::from_millis;
    Timing {
        ping_every: ms(20),
        ready_within: ms(2000),
        slow_after: ms(50),
        dead_after: ms(150),
        backoff_first: ms(10),
        backoff_max: ms(40),
        steady_after: Duration::from_secs(60),
        facts_after_death: ms(10),
        tick: ms(10),
        paused_after: ms(1000),
    }
}

#[track_caller]
fn wait_for(path: &Path, what: &str, done: impl Fn(&Record) -> bool) -> Record {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let record = Record::load(path, 0);
        if done(&record) {
            return record;
        }
        assert!(Instant::now() < end, "no {what}: {record:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn start(fake: &Arc<Fake>, timing: Timing) -> (Supervisor, tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("process-record.json");
    let supervisor = Supervisor::new(fake.clone(), path.clone(), timing);
    supervisor.begin();
    (supervisor, dir, path)
}

#[test]
fn starts_the_process_and_records_pings_and_memory() {
    let fake = Arc::new(Fake::default());
    let (_s, _dir, path) = start(&fake, timing());
    let r = wait_for(&path, "pings", |r| r.big_ping_us.is_some());
    assert!(r.running);
    assert!(r.start_ms.is_some() && r.ping_us.is_some());
    assert_eq!(r.pss_kb.unwrap().latest, 100);
    assert_eq!(r.private_kb.unwrap().latest, 50);
    assert_eq!(r.available_bytes, Some(9));
    assert_eq!((r.app_starts, r.restarts), (1, 0));
}

#[test]
fn starts_it_again_when_it_ends() {
    let fake = Arc::new(Fake::default());
    let (_s, _dir, path) = start(&fake, timing());
    wait_for(&path, "pings", |r| r.big_ping_us.is_some());
    fake.die();
    let r = wait_for(&path, "a restart", |r| r.restarts == 1 && r.running);
    assert_eq!(fake.spawned.load(Ordering::SeqCst), 2);
    assert!(r.last_restart_ms.is_some());
    let restart = r.events.iter().find(|e| e["event"] == "restart").unwrap();
    assert_eq!(restart["state"]["screenOn"], true);
}

/// The restart and no other event about the trusted process's exit.
#[track_caller]
fn one_restart_with_its_reason(r: &Record) {
    let ends: Vec<&Value> = r
        .events
        .iter()
        .filter(|e| e["event"] == "restart" || e["event"] == "exit")
        .collect();
    assert_eq!(ends.len(), 1, "{ends:?}");
    assert_eq!(ends[0]["event"], "restart");
    assert_eq!(ends[0]["exit"]["reason"], "LOW_MEMORY");
}

#[test]
fn a_restart_keeps_a_reason_android_has_at_once() {
    let fake = Arc::new(Fake::default());
    let (_s, _dir, path) = start(&fake, timing());
    wait_for(&path, "pings", |r| r.big_ping_us.is_some());
    fake.die();
    let r = wait_for(&path, "the reason", |r| {
        r.restarts == 1 && r.events.iter().any(|e| e["exit"].is_object())
    });
    one_restart_with_its_reason(&r);
}

#[test]
fn a_restart_takes_the_reason_android_fills_in_later() {
    let fake = Arc::new(Fake::default());
    let (_s, _dir, path) = start(&fake, timing());
    wait_for(&path, "pings", |r| r.big_ping_us.is_some());
    fake.unknown_reads.store(3, Ordering::SeqCst);
    fake.die();
    let r = wait_for(&path, "the reason", |r| {
        r.events
            .iter()
            .any(|e| e["exit"]["reason"] == "LOW_MEMORY" || e["event"] == "exit")
    });
    one_restart_with_its_reason(&r);
}

#[test]
fn a_process_that_cannot_start_is_counted_and_tried_again() {
    let fake = Arc::new(Fake::default());
    fake.refuse.store(true, Ordering::SeqCst);
    let (_s, _dir, path) = start(&fake, timing());
    let r = wait_for(&path, "failures", |r| r.spawn_failures >= 3);
    assert!(!r.running);
    fake.refuse.store(false, Ordering::SeqCst);
    wait_for(&path, "a start", |r| r.running);
}

#[test]
fn ends_a_process_that_stops_answering() {
    let fake = Arc::new(Fake::default());
    fake.silent.store(true, Ordering::SeqCst);
    let (_s, _dir, path) = start(&fake, timing());
    let r = wait_for(&path, "a restart", |r| r.restarts >= 1);
    assert!(r.unanswered >= 1);
}

#[test]
fn coming_to_the_front_starts_it_at_once_and_times_it() {
    let fake = Arc::new(Fake::default());
    let slow = Timing {
        backoff_first: Duration::from_secs(600),
        backoff_max: Duration::from_secs(600),
        ..timing()
    };
    let (s, _dir, path) = start(&fake, slow);
    wait_for(&path, "pings", |r| r.big_ping_us.is_some());
    fake.die();
    wait_for(&path, "the end", |r| r.restarts == 1);
    assert_eq!(fake.spawned.load(Ordering::SeqCst), 1);
    s.ui_visible(true);
    let r = wait_for(&path, "a ready time", |r| r.ready_after_return_ms.is_some());
    assert!(r.running);
}

#[test]
fn the_real_child_answers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("process-record.json");
    let exe = crate::runtime_child::beside_current_exe(crate::runtime_child::RUNTIME_CHILD_EXE);
    let supervisor = Supervisor::new(
        Arc::new(DesktopTrusted(exe)),
        path.clone(),
        Timing::default(),
    );
    supervisor.begin();
    let r = wait_for(&path, "pings", |r| r.big_ping_us.is_some());
    assert!(r.running);
    assert!(r.pss_kb.is_some());
}

/// Timing under which a ping held up by a test's freeze is not late by itself.
fn patient() -> Timing {
    Timing {
        slow_after: Duration::from_millis(600),
        dead_after: Duration::from_secs(5),
        ..timing()
    }
}

fn events<'a>(r: &'a Record, what: &str) -> Vec<&'a Value> {
    r.events.iter().filter(|e| e["event"] == what).collect()
}

#[track_caller]
fn one_freeze(r: &Record, during: &str) {
    let frozen = events(r, "frozen");
    assert_eq!(frozen.len(), 1, "{frozen:?}");
    assert_eq!(frozen[0]["during"], during);
    let ms = frozen[0]["ms"].as_u64().unwrap();
    assert!(ms >= FREEZE.as_millis() as u64 - 100, "{ms}");
    assert_eq!((r.spawn_failures, r.restarts, r.unanswered), (0, 0, 0));
}

#[test]
fn a_freeze_during_a_start_is_no_failure() {
    let fake = Arc::new(Fake::default());
    fake.freeze_spawn.store(true, Ordering::SeqCst);
    let (_s, _dir, path) = start(&fake, patient());
    let r = wait_for(&path, "pings", |r| r.big_ping_us.is_some());
    one_freeze(&r, "start");
}

#[test]
fn a_freeze_during_loading_keeps_the_process_and_drops_the_timing() {
    let fake = Arc::new(Fake::default());
    fake.freeze_load.store(true, Ordering::SeqCst);
    let (_s, _dir, path) = start(&fake, patient());
    let r = wait_for(&path, "pings", |r| r.big_ping_us.is_some());
    one_freeze(&r, "load");
    assert_eq!(fake.spawned.load(Ordering::SeqCst), 1);
    assert_eq!(r.start_ms, None);
}

#[test]
fn a_freeze_during_a_ping_is_not_counted_or_timed() {
    let fake = Arc::new(Fake::default());
    fake.freeze_ping.store(true, Ordering::SeqCst);
    let (_s, _dir, path) = start(&fake, patient());
    let r = wait_for(&path, "pings", |r| r.ping_us.is_some());
    one_freeze(&r, "ping");
    assert!(r.ping_us.unwrap().highest < 1_000_000_000, "{r:?}");
}

#[test]
fn a_start_is_an_event_with_its_time() {
    let fake = Arc::new(Fake::default());
    let (_s, _dir, path) = start(&fake, timing());
    let r = wait_for(&path, "pings", |r| r.big_ping_us.is_some());
    assert!(events(&r, "started")[0]["ms"].is_u64(), "{r:?}");
}

#[test]
fn repeated_start_failures_are_one_event_and_facts_are_read() {
    let fake = Arc::new(Fake::default());
    fake.refuse.store(true, Ordering::SeqCst);
    let (_s, _dir, path) = start(&fake, timing());
    let r = wait_for(&path, "failures", |r| r.spawn_failures >= 3);
    let failed = events(&r, "startFailed");
    assert_eq!(failed.len(), 1);
    assert!(failed[0]["count"].as_u64().unwrap() >= 3);
    assert!(r.phone.is_some());
}

#[test]
fn memory_is_read_after_a_return_and_while_in_front() {
    let fake = Arc::new(Fake::default());
    let (s, _dir, path) = start(&fake, timing());
    let r = wait_for(&path, "pings", |r| r.big_ping_us.is_some());
    assert_eq!((&r.after_return, &r.in_front), (&None, &None));
    s.ui_visible(true);
    let r = wait_for(&path, "readings", |r| {
        r.after_return.is_some() && r.in_front.is_some()
    });
    let back = r.after_return.as_ref().unwrap();
    assert_eq!(back["pssKb"], 100);
    assert_eq!(back["swapPssKb"], 7);
    assert_eq!(back["availableBytes"], 9);
    assert_eq!(back["thresholdBytes"], 3);
    assert_eq!(r.swap_pss_kb.unwrap().latest, 7);
    assert_eq!(r.threshold_bytes, Some(3));
    assert_eq!(events(&r, "returnReading").len(), 1);
}
