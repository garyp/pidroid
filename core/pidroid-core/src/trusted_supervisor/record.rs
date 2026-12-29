//! What the supervisor keeps about the trusted process and Android's stopping of PiDroid's
//! processes: one small JSON file beside the data directory, which no other build reads. It holds
//! process names, times, sizes and Android's exit reasons, and nothing of a conversation.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The record's format; a file of another is started over.
const VERSION: u32 = 1;
/// Events kept, newest last. At a few hundred bytes each the file stays around 100 KB, which
/// bounds its cost in the bug report and in storage.
pub const MAX_EVENTS: usize = 200;
/// Exits remembered so that one Android reports again is counted once: more than the history
/// Android keeps for one app (`config_app_exit_info_history_list_size`, 16 per UID).
const MAX_SEEN: usize = 256;
/// How far apart an exit's time and a death's snapshot may be and still be one event.
const SNAPSHOT_MS: u64 = 10_000;

/// The record's path for the data directory `data_dir`.
pub fn path(data_dir: &Path) -> PathBuf {
    data_dir
        .parent()
        .unwrap_or(data_dir)
        .join("process-record.json")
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
    /// Unexpected ends of the other processes, by kind (`runtime`, `codemode`, `convert`).
    pub other_stops: BTreeMap<String, u32>,
    /// From asking for the process to its bundle being loaded, ms.
    pub start_ms: Option<Range>,
    /// From the app coming to the front with the process ended to its being ready, ms.
    pub ready_after_return_ms: Option<Range>,
    /// Ping round trips in microseconds: a few bytes, and [`super::BIG_PING_BYTES`].
    pub ping_us: Option<Range>,
    pub big_ping_us: Option<Range>,
    pub pss_kb: Option<Range>,
    pub private_kb: Option<Range>,
    /// The phone's available memory at the latest reading, bytes.
    pub available_bytes: Option<u64>,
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

impl Record {
    /// The record at `path`, or a new one starting at `now_ms`.
    pub fn load(path: &Path, now_ms: u64) -> Record {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Record>(&b).ok())
            .filter(|r| r.version == VERSION)
            .unwrap_or_else(|| Record {
                version: VERSION,
                since_ms: now_ms,
                ..Record::default()
            })
    }

    /// Writes the record, replacing the file whole.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(self)?)?;
        std::fs::rename(tmp, path)
    }

    pub fn event(&mut self, at_ms: u64, what: &str, mut detail: Value) {
        if let Some(o) = detail.as_object_mut() {
            o.insert("atMs".into(), json!(at_ms));
            o.insert("event".into(), json!(what));
        }
        self.events.push_back(detail);
        while self.events.len() > MAX_EVENTS {
            self.events.pop_front();
        }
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

    pub fn memory(&mut self, pss_kb: Option<u64>, private_kb: Option<u64>) {
        if let Some(v) = pss_kb {
            Range::add(&mut self.pss_kb, v);
        }
        if let Some(v) = private_kb {
            Range::add(&mut self.private_kb, v);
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

    /// Takes in Android's facts (`ProcessFacts.kt`): the phone, the available memory, and the
    /// exit records not seen before, each with the app's state at its death when it was watched.
    pub fn facts(&mut self, facts: &Value) {
        if facts["phone"].is_object() {
            self.phone = Some(facts["phone"].clone());
        }
        if let Some(v) = facts["now"]["availableBytes"].as_u64() {
            self.available_bytes = Some(v);
        }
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
            self.seen.push_back((at, pid));
            while self.seen.len() > MAX_SEEN {
                self.seen.pop_front();
            }
            let Some(kind) = kind_of(exit["process"].as_str().unwrap_or_default()) else {
                continue;
            };
            if intended(kind, &exit) {
                continue;
            }
            let state = snapshots
                .iter()
                .filter_map(|s| Some((s["atMs"].as_u64()?.abs_diff(at), s)))
                .filter(|(gap, _)| *gap <= SNAPSHOT_MS)
                .min_by_key(|(gap, _)| *gap)
                .map(|(_, s)| s.clone());
            // A restart already recorded when it happened gets Android's reason added.
            if kind == "trusted" {
                if let Some(seen) = self
                    .events
                    .iter_mut()
                    .rev()
                    .find(|e| e["event"] == "restart" && e["pid"].as_i64() == Some(pid))
                {
                    seen["exit"] = exit;
                    continue;
                }
            }
            if matches!(kind, "runtime" | "codemode" | "convert") {
                *self.other_stops.entry(kind.to_string()).or_default() += 1;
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
        r.facts(&facts);
        r.facts(&facts);
        assert_eq!(r.other_stops.get("runtime"), Some(&1));
        assert_eq!(r.other_stops.get("convert"), Some(&1));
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
        r.facts(&json!({"exits": [exit("app.pidroid:trusted", 42, 2001, "SIGNALED", 9, "")]}));
        assert_eq!(r.restarts, 1);
        assert_eq!(r.events.len(), 1);
        assert_eq!(r.events[0]["exit"]["reason"], "SIGNALED");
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
