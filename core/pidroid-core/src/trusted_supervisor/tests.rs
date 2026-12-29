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
    /// The newest child's output, which dropping ends the child.
    output: Arc<Mutex<Option<File>>>,
}

impl Fake {
    fn die(&self) {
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

impl TrustedPlatform for Fake {
    fn spawn(&self) -> Result<ChildProcess, String> {
        if self.refuse.load(Ordering::SeqCst) {
            return Err("refused".into());
        }
        let n = self.spawned.fetch_add(1, Ordering::SeqCst) + 1;
        let (mut child_in, to_child) = pipe();
        let (from_child, mut child_out) = pipe();
        write_frame(
            &mut child_out,
            &TrustedChild::Ready {
                version: TRUSTED_VERSION,
                pid: n,
            },
            &[],
        )
        .unwrap();
        let output = self.output.clone();
        *output.lock().unwrap() = Some(child_out);
        let silent = self.silent.load(Ordering::SeqCst);
        std::thread::spawn(move || {
            while let Ok((TrustedCore::Ping { id }, bufs)) = read_frame(&mut child_in) {
                if silent {
                    continue;
                }
                if let Some(out) = output.lock().unwrap().as_mut() {
                    let pong = TrustedChild::Pong {
                        id,
                        pss_kb: Some(100),
                        private_kb: Some(50),
                    };
                    let _ = write_frame(out, &pong, &bufs);
                }
            }
        });
        Ok(ChildProcess::new(to_child, from_child, Some(n), || {}))
    }

    fn facts(&self) -> Option<String> {
        Some(
            r#"{"now":{"availableBytes":9,"screenOn":true},"phone":{"model":"m"},"exits":[]}"#
                .into(),
        )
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
