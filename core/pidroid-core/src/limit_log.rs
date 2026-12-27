//! The record each runtime limit leaves (`runtime-limits.jsonl` in the data directory), which the
//! bug report includes. A line says which limit was hit, the heap in use and its cap, the call
//! that noticed, and what was running: live task counts by kind and built-in tool names. It holds
//! no content: no conversation or file text, names, addresses or ids, and a task kind or tool that
//! is not PiDroid's own is counted as `other`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};

use crate::runtime::LimitStats;

/// The record's file name in the data directory.
pub(crate) const FILE: &str = "runtime-limits.jsonl";

/// Lines kept: the most recent ones.
const KEPT: usize = 10;

/// The most live tasks one record counts.
const MAX_TASKS: usize = 10_000;

const OTHER: &str = "other";

/// The task kinds Pi Durable and PiDroid define. An extension chooses its own kinds' names, which
/// may say anything, so only these are recorded.
const KINDS: [&str; 6] = [
    "pi.codemode.deadline",
    "pi.compaction",
    "pi.generation",
    "pi.tool",
    "pidroid.ext-run",
    "pidroid.schedule",
];

/// Appends the record of a limit that `call` noticed. Best effort: a failure is logged, and never
/// keeps the runtime from restarting.
pub(crate) fn record(root: &Path, stats: LimitStats, heap_cap: usize, call: &str) {
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let running = running(root).unwrap_or_else(|e| {
        log::warn!(target: "pidroid::agent", "reading what ran at the limit: {e}");
        Running::default()
    });
    let line = json!({
        "atMs": at,
        "limit": if stats.cpu { "cpu" } else { "heap" },
        "heapUsedBytes": stats.heap_used,
        "heapCapBytes": heap_cap,
        "call": call,
        "tasks": running.tasks,
        "tools": running.tools,
    });
    if let Err(e) = append(&root.join(FILE), &line) {
        log::warn!(target: "pidroid::agent", "recording the runtime limit: {e}");
    }
}

fn append(path: &Path, line: &Value) -> std::io::Result<()> {
    let old = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let mut lines: Vec<String> = old.lines().map(str::to_owned).collect();
    lines.push(line.to_string());
    let from = lines.len().saturating_sub(KEPT);
    let mut text = lines[from..].join("\n");
    text.push('\n');
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, path)
}

#[derive(Default)]
struct Running {
    /// Live tasks by kind.
    tasks: BTreeMap<String, u32>,
    /// Live tool tasks by tool.
    tools: BTreeMap<String, u32>,
}

fn running(root: &Path) -> rusqlite::Result<Running> {
    let db = Connection::open_with_flags(
        root.join("db").join(crate::agent::HARNESS_DB),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    db.busy_timeout(Duration::from_secs(1))?;
    let derived = crate::jsbuild::derived::current();
    let builtin: BTreeSet<&str> = derived
        .builtins
        .values()
        .flatten()
        .map(String::as_str)
        .collect();
    let mut out = Running::default();
    let mut stmt =
        db.prepare("SELECT kind, record FROM tasks WHERE status <> 'terminal' LIMIT ?1")?;
    let mut rows = stmt.query([MAX_TASKS as i64])?;
    while let Some(row) = rows.next()? {
        let kind: String = row.get(0)?;
        if kind == "pi.tool" {
            let record: String = row.get(1)?;
            let name = tool_name(&db, &record)?;
            let name = name.as_deref().filter(|n| builtin.contains(n));
            *out.tools.entry(name.unwrap_or(OTHER).into()).or_default() += 1;
        }
        let kind = if KINDS.contains(&kind.as_str()) {
            kind
        } else {
            OTHER.into()
        };
        *out.tasks.entry(kind).or_default() += 1;
    }
    Ok(out)
}

/// The tool a `pi.tool` task calls (Pi Durable's `ToolTask` input): a nested call names it, and a
/// model's call is in the assistant entry that made it.
fn tool_name(db: &Connection, record: &str) -> rusqlite::Result<Option<String>> {
    let Ok(record) = serde_json::from_str::<Value>(record) else {
        return Ok(None);
    };
    let input = &record["input"];
    if let Some(name) = input["call"]["name"].as_str() {
        return Ok(Some(name.into()));
    }
    let (Some(entry), Some(call)) = (input["assistant"].as_i64(), input["callId"].as_str()) else {
        return Ok(None);
    };
    let entry: Option<String> = db
        .query_row("SELECT record FROM entries WHERE id = ?1", [entry], |r| {
            r.get(0)
        })
        .optional()?;
    let entry: Value = entry
        .and_then(|e| serde_json::from_str(&e).ok())
        .unwrap_or_default();
    Ok(entry["model"][0]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["type"] == "toolCall" && c["id"] == call)
        .and_then(|c| c["name"].as_str())
        .map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_extensions_task_kind_and_tool_are_counted_as_other() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("db")).unwrap();
        let db = Connection::open(dir.path().join("db").join(crate::agent::HARNESS_DB)).unwrap();
        db.execute_batch(
            r#"CREATE TABLE tasks (kind TEXT, status TEXT, record TEXT);
            INSERT INTO tasks VALUES
              ('pidroid.sync-acme/secret', 'running', '{}'),
              ('pi.tool', 'waiting', '{"input":{"kind":"nested","call":{"name":"acme_secret"}}}'),
              ('pi.generation', 'terminal', '{}');"#,
        )
        .unwrap();
        let stats = LimitStats {
            cpu: true,
            heap_used: None,
        };
        record(dir.path(), stats, 1, "submit");
        let text = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
        let line: Value = serde_json::from_str(text.trim()).unwrap();
        assert_eq!(line["tasks"], json!({"other": 1, "pi.tool": 1}), "{text}");
        assert_eq!(line["tools"], json!({"other": 1}), "{text}");
        assert!(!text.contains("acme"), "{text}");
    }

    #[test]
    fn only_the_most_recent_lines_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let stats = LimitStats {
            cpu: true,
            heap_used: None,
        };
        for n in 0..KEPT + 3 {
            record(dir.path(), stats, 1, &format!("call{n}"));
        }
        let text = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
        let calls: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap()["call"].clone())
            .collect();
        assert_eq!(calls.len(), KEPT);
        assert_eq!(calls[0], "call3");
        assert_eq!(calls[KEPT - 1], format!("call{}", KEPT + 2));
    }
}
