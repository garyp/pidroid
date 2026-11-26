//! Headless PiDroid agent.
//!
//! ```text
//! pidroid-cli --data <dir> [--origin-rewrite <url>] [--request-id <id>] turn <text>
//! pidroid-cli --data <dir> [--origin-rewrite <url>] resume
//! pidroid-cli --data <dir> budget
//! pidroid-cli --data <dir> [--origin-rewrite <url>] usage
//! ```
//!
//! The Anthropic key is the secret `anthropic` sealed in `<dir>/keys/secrets.sealed` (key file
//! `<dir>/keys/secret.key`). When `ANTHROPIC_API_KEY` is set and not empty, it is imported as
//! that secret before the agent starts. Both commands print the transcript as JSON lines
//! (`{"role": ..., "text": ...}`). `--origin-rewrite` sends requests for
//! `https://api.anthropic.com` to another origin (a loopback mock); it needs a build with the
//! `test-hooks` feature and is refused otherwise.
//!
//! The read-only `budget` command prints the model budget of the current local day as one JSON
//! line, `{"day", "requests", "bytes", "limits": {"daily_requests", "daily_bytes"}}`, without
//! starting the agent; the caps are changed only from the trusted UI. `usage` boots the agent
//! and prints Durable's spend, `{"day", "usage": {"models", "tools"}}`. Both name the local day
//! (`YYYY-MM-DD`) the budget counts in.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use pidroid_core::agent::{store_provider_key, Agent, AgentConfig};
use pidroid_core::broker::{local_day, SystemClock};
use pidroid_core::datadir::DataDir;
use pidroid_core::gateway::ModelBudget;
use pidroid_core::policy::PolicyStore;
use pidroid_core::secrets::FileKeyCipher;
use serde_json::json;

const USAGE: &str = "usage: pidroid-cli --data <dir> [--origin-rewrite <url>] [--request-id <id>] (turn <text> | resume | budget | usage)";

#[derive(Debug, PartialEq)]
enum Command {
    Turn { text: String, request_id: String },
    Resume,
    Budget,
    Usage,
}

#[derive(Debug, PartialEq)]
struct Args {
    data: PathBuf,
    origin_rewrite: Option<String>,
    command: Command,
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut data = None;
    let mut origin_rewrite = None;
    let mut request_id = None;
    let mut rest = Vec::new();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let mut value = |flag: &str| it.next().ok_or_else(|| format!("{flag} needs a value"));
        match a.as_str() {
            "--data" => data = Some(PathBuf::from(value("--data")?)),
            "--origin-rewrite" => origin_rewrite = Some(value("--origin-rewrite")?),
            "--request-id" => request_id = Some(value("--request-id")?),
            s if s.starts_with("--") => return Err(format!("unknown flag {s}")),
            _ => rest.push(a),
        }
    }
    let data = data.ok_or("--data is required")?;
    let command = match rest.as_slice() {
        [c, text] if c == "turn" => Command::Turn {
            text: text.clone(),
            request_id: request_id.unwrap_or_else(default_request_id),
        },
        [c] if matches!(c.as_str(), "resume" | "budget" | "usage") => {
            if request_id.is_some() {
                return Err("--request-id applies to turn only".into());
            }
            match c.as_str() {
                "resume" => Command::Resume,
                "budget" => Command::Budget,
                _ => Command::Usage,
            }
        }
        _ => return Err("expected `turn <text>`, `resume`, `budget` or `usage`".into()),
    };
    Ok(Args {
        data,
        origin_rewrite,
        command,
    })
}

/// A fresh request ID per invocation; pass `--request-id` to make a turn idempotent.
fn default_request_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("cli-{nanos}")
}

/// Prints today's model budget, read from `policy.db` under the data directory's lock.
fn budget(data: PathBuf) -> Result<(), String> {
    let dir = DataDir::open(data).map_err(|e| format!("data directory: {e}"))?;
    let policy = PolicyStore::open(&dir.policy_db()).map_err(|e| format!("policy: {e}"))?;
    let s = ModelBudget::new(policy, Arc::new(SystemClock)).status();
    println!(
        "{}",
        json!({
            "day": s.day,
            "requests": s.requests,
            "bytes": s.bytes,
            "limits": s.limits,
        })
    );
    Ok(())
}

async fn run(args: Args) -> Result<(), String> {
    if args.command == Command::Budget {
        return budget(args.data);
    }
    let cipher = FileKeyCipher::open_or_create(&args.data.join("keys"))
        .map_err(|e| format!("key file: {e}"))?;
    let mut cfg = AgentConfig::new(args.data, Arc::new(cipher));
    let key = std::env::var(&cfg.provider.api_key_env).unwrap_or_default();
    if !key.is_empty() {
        store_provider_key(&cfg.data_dir, cfg.cipher.clone(), &cfg.provider, &key)
            .map_err(|e| format!("storing {}: {e}", cfg.provider.api_key_env))?;
    }
    // Fast retries only when talking to a test server.
    cfg.retry_base_delay_ms = args.origin_rewrite.is_some().then_some(100);
    if let Some(to) = args.origin_rewrite {
        cfg.origin_rewrites = vec![(cfg.provider.origin.clone(), to)];
    }
    let agent = Agent::start(cfg).await.map_err(|e| format!("start: {e}"))?;
    match &args.command {
        Command::Turn { text, request_id } => agent
            .submit(text, request_id)
            .await
            .map(|_| ())
            .map_err(|e| format!("turn: {e}"))?,
        Command::Resume => agent
            .resume()
            .await
            .map(|_| ())
            .map_err(|e| format!("resume: {e}"))?,
        Command::Usage => {
            let usage = agent.usage().await;
            let closed = agent.close().await.map_err(|e| format!("close: {e}"));
            let usage = usage.map_err(|e| format!("usage: {e}"))?;
            closed?;
            let day = local_day(&SystemClock);
            println!("{}", json!({ "day": day, "usage": usage }));
            return Ok(());
        }
        Command::Budget => unreachable!("handled without an agent"),
    }
    let transcript = agent
        .transcript()
        .await
        .map_err(|e| format!("transcript: {e}"))?;
    for (role, text) in transcript {
        println!("{}", serde_json::json!({ "role": role, "text": text }));
    }
    agent.close().await.map_err(|e| format!("close: {e}"))
}

fn main() -> ExitCode {
    let args = match parse(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("pidroid-cli: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("pidroid-cli: tokio runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    match rt.block_on(run(args)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("pidroid-cli: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(v: &[&str]) -> Result<Args, String> {
        parse(v.iter().map(|s| s.to_string()))
    }

    #[test]
    fn parses_turn_and_resume() {
        let a = p(&[
            "--data",
            "d",
            "--origin-rewrite",
            "http://x",
            "--request-id",
            "r1",
            "turn",
            "hi",
        ])
        .unwrap();
        assert_eq!(
            a,
            Args {
                data: "d".into(),
                origin_rewrite: Some("http://x".into()),
                command: Command::Turn {
                    text: "hi".into(),
                    request_id: "r1".into()
                },
            }
        );
        let a = p(&["resume", "--data", "d"]).unwrap();
        assert_eq!(a.command, Command::Resume);
        assert_eq!(a.origin_rewrite, None);
        assert_eq!(
            p(&["--data", "d", "budget"]).unwrap().command,
            Command::Budget
        );
        assert_eq!(
            p(&["--data", "d", "usage"]).unwrap().command,
            Command::Usage
        );
    }

    #[test]
    fn rejects_bad_args() {
        assert!(p(&["turn", "hi"]).is_err(), "missing --data");
        assert!(p(&["--data", "d"]).is_err(), "missing command");
        assert!(p(&["--data", "d", "turn"]).is_err(), "missing text");
        assert!(p(&["--data", "d", "--bogus", "turn", "x"]).is_err());
        assert!(p(&["--data"]).is_err());
        assert!(p(&["--data", "d", "--request-id", "r", "resume"]).is_err());
        assert!(p(&["--data", "d", "--request-id", "r", "budget"]).is_err());
        assert!(p(&["--data", "d", "budget", "x"]).is_err());
    }
}
