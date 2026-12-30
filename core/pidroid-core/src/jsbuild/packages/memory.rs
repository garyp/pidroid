//! What the builds limited to the phone's free memory expected to need and got, for Settings → Diagnostics and the bug
//! report: the estimate that refuses a build ([`crate::convert::bundle_memory_need`]) was measured on an emulator, and
//! these are the readings from real phones. Sizes and times only, never names or content.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// The record's file, in the data directory. It is about this device, so it is kept out of backups: an export leaves
/// it out, and the app takes no part in Android's backup.
const FILE: &str = "build-memory.json";
/// The format of the file, which is never in a backup; one of another format is read as empty.
const FORMAT: u32 = 1;
/// The most builds kept, the oldest dropped. It bounds the file on storage (about 200 bytes a build) and the rows in
/// Diagnostics; a phone builds once for each install, update and PiDroid release, so this covers months.
const KEPT: usize = 20;

/// How a memory-limited build ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BuildOutcome {
    Built,
    /// Refused before it started: it was expected to need more than was free.
    NotStarted,
    /// The converter died under its limit: it ran out of memory or crashed.
    RanOut,
    /// The user, or PiDroid closing, stopped it.
    Stopped,
    /// It gave no build for another reason: an error in the code, no storage, no time.
    Failed,
}

/// One memory-limited build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildMemory {
    /// When it ended, in ms since the epoch.
    pub at_ms: i64,
    /// The build's input, and of it the packages.
    pub input_bytes: u64,
    pub set_bytes: u64,
    /// What it was expected to need, and what was free: the converter's limit.
    pub needed_bytes: u64,
    pub free_bytes: u64,
    /// The most the converter's memory grew by, when it lived to say.
    pub peak_bytes: Option<u64>,
    pub outcome: BuildOutcome,
}

#[derive(Serialize, Deserialize)]
struct Record {
    format: u32,
    /// The newest first.
    builds: Vec<BuildMemory>,
}

/// The builds recorded in the data directory `root`, the newest first.
pub fn recorded_builds(root: &Path) -> Vec<BuildMemory> {
    fs::read(root.join(FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Record>(&bytes).ok())
        .filter(|record| record.format == FORMAT)
        .map_or_else(Vec::new, |record| record.builds)
}

/// Adds `build` to the record in `root`. A record that cannot be written is only logged: it is no part of the build.
pub(super) fn record_build(root: &Path, build: BuildMemory) {
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let mut builds = recorded_builds(root);
    builds.insert(0, build);
    builds.truncate(KEPT);
    let written = serde_json::to_vec(&Record {
        format: FORMAT,
        builds,
    })
    .map_err(io::Error::other)
    .and_then(|bytes| {
        let part = root.join(format!("{FILE}.part"));
        fs::write(&part, bytes)?;
        fs::rename(part, root.join(FILE))
    });
    if let Err(e) = written {
        log::warn!(target: "pidroid::jsbuild", "recording a build's memory: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(at_ms: i64) -> BuildMemory {
        BuildMemory {
            at_ms,
            input_bytes: 2,
            set_bytes: 1,
            needed_bytes: 3,
            free_bytes: 4,
            peak_bytes: None,
            outcome: BuildOutcome::Built,
        }
    }

    #[test]
    fn keeps_the_newest_first_and_drops_the_oldest() {
        let dir = tempfile::tempdir().unwrap();
        assert!(recorded_builds(dir.path()).is_empty());
        for at in 0..=KEPT as i64 {
            record_build(dir.path(), build(at));
        }
        let kept = recorded_builds(dir.path());
        assert_eq!(
            (kept.len(), kept[0].at_ms, kept[KEPT - 1].at_ms),
            (KEPT, KEPT as i64, 1)
        );
    }

    #[test]
    fn a_record_that_cannot_be_read_is_started_over() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(FILE), b"{").unwrap();
        record_build(dir.path(), build(1));
        assert_eq!(recorded_builds(dir.path()), [build(1)]);
    }
}
