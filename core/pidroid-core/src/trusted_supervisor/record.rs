//! What the supervisor keeps about the trusted process and Android's stopping of PiDroid's
//! processes: one small JSON file beside the data directory, which no other build reads. It holds
//! process names, times, sizes and Android's exit reasons, and nothing of a conversation.

use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The record's format; a file of another is started over.
const VERSION: u32 = 1;
/// Events kept, newest last. At a few hundred bytes each the file stays around 100 KB, which
/// bounds its cost in the bug report and in storage.
pub const MAX_EVENTS: usize = 200;
/// The events of ordinary use.
const ROUTINE_EVENTS: [&str; 6] = [
    "appStart",
    "started",
    "returnReading",
    "readyAfterReturn",
    "frozen",
    "slowPing",
];
/// Exits remembered so that one Android reports again is counted once: more than the history
/// Android keeps for one app (`config_app_exit_info_history_list_size`, 16 per UID).
const MAX_SEEN: usize = 256;
/// How far apart an exit's time and a death's snapshot may be and still be one event.
const SNAPSHOT_MS: u64 = 10_000;
/// How long Android may report an exit's reason as UNKNOWN before it fills it in: it writes the
/// record at the death and the reason when it has worked it out. A minute is a wide margin over
/// that, not a measured figure.
const UNKNOWN_SETTLE_MS: u64 = 60_000;
/// The signals of a fault in the process: ILL, TRAP, ABRT, BUS, FPE, SEGV, SYS.
const CRASH_SIGNALS: [i64; 7] = [4, 5, 6, 7, 8, 11, 31];
const SIGKILL: i64 = 9;

/// The record's path for the data directory `data_dir`.
pub fn path(data_dir: &Path) -> PathBuf {
    data_dir
        .parent()
        .unwrap_or(data_dir)
        .join("process-record.json")
}

/// The trusted process's own memory figures, kB.
#[derive(Debug, Clone, Copy, Default)]
pub struct Memory {
    pub pss_kb: Option<u64>,
    pub private_kb: Option<u64>,
    pub swap_pss_kb: Option<u64>,
}

/// A latest value and the largest (or, for free memory, any other extreme) seen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Range {
    pub latest: u64,
    pub highest: u64,
}

impl Range {
    fn add(range: &mut Option<Range>, value: u64) {
        let highest = range.map_or(value, |r| r.highest.max(value));
        *range = Some(Range {
            latest: value,
            highest,
        });
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Record {
    pub version: u32,
    /// When the record began (ms since the epoch); exits before it are not counted.
    pub since_ms: u64,
    /// Whether the trusted process is answering, as of the last write.
    pub running: bool,
    /// The phone's model, Android version and total memory.
    pub phone: Option<Value>,
    pub app_starts: u32,
    /// Times the trusted process ended while the app process lived.
    pub restarts: u32,
    pub last_restart_ms: Option<u64>,
    pub spawn_failures: u32,
    /// Pings not answered in time.
    pub unanswered: u32,
    /// The other processes Android stopped, by kind (`runtime`, `codemode`, `convert`).
    pub other_stops: BTreeMap<String, u32>,
    /// The other processes that crashed or stopped responding, by kind.
    pub other_crashes: BTreeMap<String, u32>,
    /// When a record that could not be read was started over.
    pub reset_ms: Option<u64>,
    /// From asking for the process to its bundle being loaded, ms.
    pub start_ms: Option<Range>,
    /// From the app coming to the front with the process ended to its being ready, ms.
    pub ready_after_return_ms: Option<Range>,
    /// Ping round trips in microseconds: a few bytes, and [`super::BIG_PING_BYTES`].
    pub ping_us: Option<Range>,
    pub big_ping_us: Option<Range>,
    pub pss_kb: Option<Range>,
    pub private_kb: Option<Range>,
    /// The process's proportional share of swapped-out memory.
    pub swap_pss_kb: Option<Range>,
    /// The phone's available memory at the latest reading, bytes.
    pub available_bytes: Option<u64>,
    /// The available memory below which Android counts the phone as low on memory, bytes.
    pub threshold_bytes: Option<u64>,
    /// The latest reading taken just after the app came to the front, and the latest taken
    /// while it stayed there.
    pub after_return: Option<Value>,
    pub in_front: Option<Value>,
    seen: VecDeque<(u64, i64)>,
    pub events: VecDeque<Value>,
}

/// The process an exit record names: `None` for one the record does not follow.
fn kind_of(process: &str) -> Option<&'static str> {
    let Some((_, rest)) = process.split_once(':') else {
        return Some("app");
    };
    // An isolated instance's name follows its process's (`app:runtime:runtime_3`).
    match rest.split(':').next() {
        Some("trusted") => Some("trusted"),
        Some("runtime") => Some("runtime"),
        Some("codemode") => Some("codemode"),
        Some("convert") => Some("convert"),
        _ => None,
    }
}

/// Whether PiDroid itself ended the process: unbinding an isolated process makes Android kill it
/// as "isolated not needed", and a child whose pipe closed exits with status 0.
///
/// The count of the other processes' stops can be too low by this: a stop of Android's own that
/// it describes the same way is not told apart. The trusted process's own restarts are counted
/// as the supervisor sees them, so this takes nothing from them.
fn intended(kind: &str, exit: &Value) -> bool {
    if kind == "app" {
        return false;
    }
    let reason = exit["reason"].as_str().unwrap_or_default();
    (reason == "OTHER"
        && exit["description"]
            .as_str()
            .is_some_and(|d| d.contains("isolated not needed")))
        || (reason == "EXIT_SELF" && exit["status"].as_i64() == Some(0))
}

#[derive(Debug, PartialEq, Eq)]
enum Cause {
    Android,
    Crash,
    /// PiDroid's own doing, the user's, or unknown.
    Other,
}

/// Who or what ended one of the other processes. The converter's watchdog ends it with SIGKILL
/// (`ConvertService`), so that signal is not counted as Android's there.
fn cause(kind: &str, exit: &Value) -> Cause {
    let status = exit["status"].as_i64().unwrap_or_default();
    match exit["reason"].as_str().unwrap_or_default() {
        "CRASH" | "CRASH_NATIVE" | "ANR" | "INITIALIZATION_FAILURE" => Cause::Crash,
        "SIGNALED" if CRASH_SIGNALS.contains(&status) => Cause::Crash,
        "SIGNALED" if status == SIGKILL && kind != "convert" => Cause::Android,
        "LOW_MEMORY"
        | "EXCESSIVE_RESOURCE_USAGE"
        | "FREEZER"
        | "DEPENDENCY_DIED"
        | "PERMISSION_CHANGE"
        | "OTHER" => Cause::Android,
        _ => Cause::Other,
    }
}

impl Record {
    /// The record at `path`, or a new one starting at `now_ms`. A file that is there and cannot
    /// be read as this format is logged, and the new record says it was started over.
    pub fn load(path: &Path, now_ms: u64) -> Record {
        let fresh = Record {
            version: VERSION,
            since_ms: now_ms,
            ..Record::default()
        };
        let why = match std::fs::read(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return fresh,
            Err(e) => e.to_string(),
            Ok(bytes) => match serde_json::from_slice::<Record>(&bytes) {
                Ok(record) if record.version == VERSION => return record,
                Ok(record) => format!("its version is {}", record.version),
                Err(e) => e.to_string(),
            },
        };
        log::warn!("the process record is started over: {why}");
        let mut record = Record {
            reset_ms: Some(now_ms),
            ..fresh
        };
        record.event(now_ms, "recordReset", json!({"why": why}));
        record
    }

    /// Writes the record, replacing the file whole, and waits for it to reach storage.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let tmp = path.with_extension("json.tmp");
        let mut file = File::create(&tmp)?;
        file.write_all(&serde_json::to_vec(self)?)?;
        file.sync_all()?;
        std::fs::rename(tmp, path)?;
        match path.parent() {
            Some(dir) => File::open(dir)?.sync_all(),
            None => Ok(()),
        }
    }

    pub fn event(&mut self, at_ms: u64, what: &str, mut detail: Value) {
        if let Some(o) = detail.as_object_mut() {
            o.insert("atMs".into(), json!(at_ms));
            o.insert("event".into(), json!(what));
        }
        self.events.push_back(detail);
        // The oldest routine event goes first, so that opening the app often does not push out
        // what happened to a process.
        while self.events.len() > MAX_EVENTS {
            let routine = self
                .events
                .iter()
                .position(|e| ROUTINE_EVENTS.iter().any(|kind| e["event"] == *kind));
            self.events.remove(routine.unwrap_or(0));
        }
    }

    /// A start that gave no process. One that fails the same way again and again is one event
    /// with a count, so that it does not push the others out of the record.
    pub fn start_failed(&mut self, at_ms: u64, why: &str) {
        let last = self.events.iter_mut().rev().find(|e| e["event"] != "exit");
        if let Some(last) = last.filter(|e| e["event"] == "startFailed" && e["why"] == why) {
            let count = last["count"].as_u64().unwrap_or(1);
            last["count"] = (count + 1).into();
            last["atMs"] = at_ms.into();
            return;
        }
        self.event(at_ms, "startFailed", json!({"why": why, "count": 1}));
    }

    pub fn started(&mut self, ms: u64) {
        Range::add(&mut self.start_ms, ms);
    }

    pub fn ready_after_return(&mut self, ms: u64) {
        Range::add(&mut self.ready_after_return_ms, ms);
    }

    pub fn ping(&mut self, big: bool, micros: u64) {
        Range::add(
            if big {
                &mut self.big_ping_us
            } else {
                &mut self.ping_us
            },
            micros,
        );
    }

    pub fn memory(&mut self, memory: Memory) {
        for (range, value) in [
            (&mut self.pss_kb, memory.pss_kb),
            (&mut self.private_kb, memory.private_kb),
            (&mut self.swap_pss_kb, memory.swap_pss_kb),
        ] {
            if let Some(v) = value {
                Range::add(range, v);
            }
        }
    }

    /// Keeps a reading taken with the app at the front: the process's `memory` and the phone's,
    /// as of the latest [`Record::facts`]. `returned` for the first after the app came back,
    /// which is also an event.
    pub fn front_reading(&mut self, at_ms: u64, returned: bool, memory: Memory) {
        let reading = json!({
            "atMs": at_ms,
            "pssKb": memory.pss_kb,
            "privateKb": memory.private_kb,
            "swapPssKb": memory.swap_pss_kb,
            "availableBytes": self.available_bytes,
            "thresholdBytes": self.threshold_bytes,
        });
        if returned {
            self.event(at_ms, "returnReading", reading.clone());
            self.after_return = Some(reading);
        } else {
            self.in_front = Some(reading);
        }
    }

    /// The trusted process (`pid`) ended while the app process lived; `state` is the app's then.
    pub fn restarted(&mut self, at_ms: u64, pid: Option<u32>, why: &str, state: Value) {
        self.restarts += 1;
        self.last_restart_ms = Some(at_ms);
        self.event(
            at_ms,
            "restart",
            json!({"process": "trusted", "pid": pid, "why": why, "state": state}),
        );
    }

    /// Takes in Android's facts (`ProcessFacts.kt`): the phone, its memory, and the exit
    /// records not seen before, each with the app's state at its death when it was watched.
    /// `running` is the trusted process's pid while the supervisor still counts it as running.
    ///
    /// An exit is left for a later reading while Android has not filled in its reason, or while
    /// it is `running`'s, whose restart is to be recorded first.
    pub fn facts(&mut self, facts: &Value, running: Option<u32>) {
        if facts["phone"].is_object() {
            self.phone = Some(facts["phone"].clone());
        }
        if let Some(v) = facts["now"]["availableBytes"].as_u64() {
            self.available_bytes = Some(v);
        }
        if let Some(v) = facts["now"]["thresholdBytes"].as_u64() {
            self.threshold_bytes = Some(v);
        }
        let now = facts["now"]["atMs"].as_u64().unwrap_or_default();
        let snapshots = facts["deaths"].as_array().cloned().unwrap_or_default();
        let mut exits = facts["exits"].as_array().cloned().unwrap_or_default();
        exits.sort_by_key(|e| e["atMs"].as_u64());
        for mut exit in exits {
            let (Some(at), Some(pid)) = (exit["atMs"].as_u64(), exit["pid"].as_i64()) else {
                continue;
            };
            if at < self.since_ms || self.seen.contains(&(at, pid)) {
                continue;
            }
            let kind = kind_of(exit["process"].as_str().unwrap_or_default());
            let pending = (exit["reason"] == "UNKNOWN"
                && now.saturating_sub(at) < UNKNOWN_SETTLE_MS)
                || (kind == Some("trusted") && running.map(i64::from) == Some(pid));
            if pending {
                continue;
            }
            self.seen.push_back((at, pid));
            while self.seen.len() > MAX_SEEN {
                self.seen.pop_front();
            }
            let Some(kind) = kind else {
                continue;
            };
            // Before `intended`: a restart keeps whatever Android says of it, also when
            // PiDroid ended a process that no longer answered.
            if kind == "trusted" && self.join_restart(pid, at, &exit) {
                continue;
            }
            if intended(kind, &exit) {
                continue;
            }
            let state = snapshots
                .iter()
                .filter_map(|s| Some((s["atMs"].as_u64()?.abs_diff(at), s)))
                .filter(|(gap, _)| *gap <= SNAPSHOT_MS)
                .min_by_key(|(gap, _)| *gap)
                .map(|(_, s)| s.clone());
            if matches!(kind, "runtime" | "codemode" | "convert") {
                let counts = match cause(kind, &exit) {
                    Cause::Android => Some(&mut self.other_stops),
                    Cause::Crash => Some(&mut self.other_crashes),
                    Cause::Other => None,
                };
                if let Some(counts) = counts {
                    *counts.entry(kind.to_string()).or_default() += 1;
                }
            }
            if let Some(o) = exit.as_object_mut() {
                o.remove("atMs");
            }
            self.event(
                at,
                "exit",
                json!({"process": kind, "exit": exit, "state": state}),
            );
        }
    }

    /// Adds Android's record of `pid`'s exit at `at` to the restart already recorded for it;
    /// `false` when there is none. A restart stamped well after the exit was noticed late
    /// (the app process was frozen), so it takes Android's time and drops the state it read.
    fn join_restart(&mut self, pid: i64, at: u64, exit: &Value) -> bool {
        let Some(restart) = self.events.iter_mut().rev().find(|e| {
            e["event"] == "restart"
                && e["pid"].as_i64() == Some(pid)
                && e["exit"].is_null()
                // Not an earlier process that had the same pid.
                && e["atMs"].as_u64().is_some_and(|t| t + SNAPSHOT_MS >= at)
        }) else {
            return false;
        };
        restart["exit"] = exit.clone();
        let noticed = restart["atMs"].as_u64().unwrap_or_default();
        if noticed > at + SNAPSHOT_MS {
            restart["atMs"] = at.into();
            restart["state"] = json!({"unknown": "the app was frozen"});
            if self.last_restart_ms == Some(noticed) {
                self.last_restart_ms = Some(at);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exit(
        process: &str,
        pid: i64,
        at: u64,
        reason: &str,
        status: i64,
        description: &str,
    ) -> Value {
        json!({"process": process, "pid": pid, "atMs": at, "reason": reason, "status": status,
               "description": description})
    }

    fn record() -> Record {
        Record {
            version: VERSION,
            since_ms: 1000,
            ..Record::default()
        }
    }

    #[test]
    fn counts_each_unexpected_exit_once_and_skips_those_pidroid_caused() {
        let mut r = record();
        let facts = json!({
            "phone": {"model": "m"},
            "now": {"availableBytes": 5},
            "deaths": [{"atMs": 2001, "screenOn": false}],
            "exits": [
                exit("app.pidroid:runtime:runtime_1", 1, 2000, "LOW_MEMORY", 0, ""),
                exit("app.pidroid:runtime:runtime_2", 2, 2100, "OTHER", 0, "isolated not needed"),
                exit("app.pidroid:codemode:codemode1", 3, 2200, "EXIT_SELF", 0, ""),
                exit("app.pidroid:convert", 4, 2300, "SIGNALED", 9, ""),
                // Before the record began.
                exit("app.pidroid:convert", 5, 500, "SIGNALED", 9, ""),
                exit("app.pidroid:restore", 6, 2400, "SIGNALED", 9, ""),
                exit("app.pidroid", 7, 2500, "OTHER", 0, "isolated not needed"),
            ],
        });
        r.facts(&facts, None);
        r.facts(&facts, None);
        assert_eq!(r.other_stops.get("runtime"), Some(&1));
        assert_eq!(r.other_stops.get("convert"), None);
        assert_eq!(r.other_stops.get("codemode"), None);
        assert_eq!(r.restarts, 0);
        let processes: Vec<&str> = r
            .events
            .iter()
            .map(|e| e["process"].as_str().unwrap())
            .collect();
        assert_eq!(processes, ["runtime", "convert", "app"]);
        assert_eq!(r.events[0]["state"]["screenOn"], false);
        assert_eq!(r.events[0]["atMs"], 2000);
        assert_eq!(r.available_bytes, Some(5));
    }

    #[test]
    fn androids_reason_joins_the_restart_already_recorded() {
        let mut r = record();
        r.restarted(2000, Some(42), "its pipe closed", json!({}));
        let exits = json!({"exits": [exit("app.pidroid:trusted", 42, 2001, "SIGNALED", 9, "")]});
        r.facts(&exits, None);
        assert_eq!(r.restarts, 1);
        assert_eq!(r.events.len(), 1);
        assert_eq!(r.events[0]["exit"]["reason"], "SIGNALED");
    }

    #[test]
    fn the_trusted_process_keeps_androids_reason_even_for_our_own_kill() {
        let mut r = record();
        r.restarted(2000, Some(1), "no answer to a ping", json!({}));
        r.restarted(30_000, Some(2), "its pipe closed", json!({}));
        let exits = json!({"exits": [
            exit("app.pidroid:trusted", 1, 2000, "OTHER", 0, "isolated not needed"),
            exit("app.pidroid:trusted", 2, 30_000, "EXIT_SELF", 0, ""),
        ]});
        r.facts(&exits, None);
        assert_eq!(r.events.len(), 2);
        assert_eq!(r.events[0]["exit"]["description"], "isolated not needed");
        assert_eq!(r.events[1]["exit"]["reason"], "EXIT_SELF");
    }

    #[test]
    fn a_restart_noticed_after_a_freeze_takes_androids_time() {
        let mut r = record();
        r.restarted(
            900_000,
            Some(1),
            "its pipe closed",
            json!({"screenOn": true}),
        );
        let exits = json!({"exits": [exit("app.pidroid:trusted", 1, 20_000, "LOW_MEMORY", 0, "")]});
        r.facts(&exits, None);
        assert_eq!(r.events.len(), 1);
        assert_eq!(r.events[0]["atMs"], 20_000);
        assert_eq!(r.last_restart_ms, Some(20_000));
        assert_eq!(
            r.events[0]["state"],
            json!({"unknown": "the app was frozen"})
        );
    }

    #[test]
    fn counts_androids_stops_apart_from_crashes_and_our_own_kills() {
        let mut r = record();
        let p = |n| format!("app.pidroid:{n}");
        r.facts(
            &json!({"exits": [
                exit(&p("runtime"), 1, 2000, "LOW_MEMORY", 0, ""),
                exit(&p("runtime"), 2, 2001, "SIGNALED", 9, ""),
                exit(&p("codemode"), 3, 2002, "OTHER", 0, "empty for too long"),
                exit(&p("codemode"), 4, 2003, "FREEZER", 0, ""),
                exit(&p("runtime"), 5, 2004, "CRASH_NATIVE", 6, ""),
                exit(&p("convert"), 6, 2005, "SIGNALED", 6, ""),
                exit(&p("codemode"), 7, 2006, "CRASH", 0, ""),
                // The converter's watchdog, an exit of its own, the user.
                exit(&p("convert"), 8, 2007, "SIGNALED", 9, ""),
                exit(&p("runtime"), 9, 2008, "EXIT_SELF", 1, ""),
                exit(&p("runtime"), 10, 2009, "USER_REQUESTED", 0, ""),
            ]}),
            None,
        );
        assert_eq!(r.other_stops.values().sum::<u32>(), 4);
        assert_eq!(r.other_crashes.values().sum::<u32>(), 3);
    }

    #[test]
    fn an_exit_is_left_for_later_while_its_reason_or_its_restart_is_pending() {
        let mut r = record();
        let facts = |now: u64, reason: &str| {
            json!({"now": {"atMs": now},
                   "exits": [exit("app.pidroid:runtime", 1, 2000, reason, 0, "")]})
        };
        r.facts(&facts(3000, "UNKNOWN"), None);
        assert!(r.events.is_empty());
        r.facts(&facts(4000, "LOW_MEMORY"), None);
        assert_eq!(r.other_stops.get("runtime"), Some(&1));
        // An UNKNOWN that stays is taken as it is.
        let mut r = record();
        r.facts(&facts(2000 + UNKNOWN_SETTLE_MS, "UNKNOWN"), None);
        assert_eq!(r.events.len(), 1);
        // The running process's exit waits for the restart to be noticed.
        let mut r = record();
        let exits = json!({"exits": [exit("app.pidroid:trusted", 7, 2000, "LOW_MEMORY", 0, "")]});
        r.facts(&exits, Some(7));
        assert!(r.events.is_empty());
        r.restarted(2001, Some(7), "its pipe closed", json!({}));
        r.facts(&exits, None);
        assert_eq!(r.events.len(), 1);
        assert_eq!(r.events[0]["exit"]["reason"], "LOW_MEMORY");
    }

    #[test]
    fn routine_events_do_not_push_out_a_death() {
        let mut r = record();
        r.event(1, "restart", json!({}));
        for i in 0..MAX_EVENTS as u64 + 5 {
            r.event(2 + i, "returnReading", json!({}));
        }
        assert_eq!(r.events.len(), MAX_EVENTS);
        assert_eq!(r.events[0]["event"], "restart");
    }

    #[test]
    fn a_record_that_cannot_be_read_is_started_over_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("process-record.json");
        assert_eq!(Record::load(&file, 5).reset_ms, None);
        std::fs::write(&file, b"{\"version\":1,").unwrap();
        let r = Record::load(&file, 9);
        assert_eq!((r.since_ms, r.reset_ms), (9, Some(9)));
        assert_eq!(r.events[0]["event"], "recordReset");
    }

    #[test]
    fn events_are_bounded_and_the_file_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let file = path(&dir.path().join("pidroid"));
        assert_eq!(file, dir.path().join("process-record.json"));
        let mut r = Record::load(&file, 7);
        assert_eq!(r.since_ms, 7);
        for i in 0..MAX_EVENTS as u64 + 5 {
            r.event(i, "exit", json!({}));
        }
        r.ping(false, 10);
        r.ping(false, 4);
        assert_eq!(
            r.ping_us,
            Some(Range {
                latest: 4,
                highest: 10
            })
        );
        r.save(&file).unwrap();
        let again = Record::load(&file, 99);
        assert_eq!(again, r);
        assert_eq!(again.events.len(), MAX_EVENTS);
        assert_eq!(again.events[0]["atMs"], 5);
        std::fs::write(&file, b"not json").unwrap();
        assert_eq!(Record::load(&file, 99).since_ms, 99);
    }
}
