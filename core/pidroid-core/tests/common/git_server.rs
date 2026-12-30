//! The loopback git smart-HTTP server of `tests/fixtures/git_server.mjs`, run as a child process.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::Value;

/// Whether `text`, a tool result, holds the line a script printed for a `git` call that returned `{ok: true}`.
pub fn script_git_ok(text: &str) -> bool {
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .any(|out| out["result"]["ok"] == true)
}

/// The Node fixture server, ended when dropped.
pub struct GitServer {
    child: Child,
    /// `None` once it is told to end.
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    pub url: String,
}

impl GitServer {
    pub fn start() -> GitServer {
        GitServer::with_args(&[])
    }

    /// A server whose repository also holds enough data that indexing its pack takes seconds.
    pub fn start_large() -> GitServer {
        GitServer::with_args(&["large"])
    }

    /// A server that also has a repository `largest`, whose pack has `objects` objects.
    pub fn start_largest(objects: usize) -> GitServer {
        GitServer::with_args(&[&format!("largest={objects}")])
    }

    /// A server whose repository also holds a small-on-the-wire object too large for the
    /// runtime: `"bomb"` a plain one, `"delta-bomb"` one sent as a delta.
    pub fn start_with(bomb: &str) -> GitServer {
        GitServer::with_args(&[bomb])
    }

    /// A server with the fixture's arguments `args` (see `tests/fixtures/git_server.mjs`).
    pub fn with_args(args: &[&str]) -> GitServer {
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/git_server.mjs");
        let mut child = Command::new("node")
            .arg(script)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("node starts the git fixture server");
        let stdin = child.stdin.take();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        let read = stdout.read_line(&mut line).unwrap();
        assert!(
            read > 0,
            "the git fixture server exited before it printed its URL (see its stderr above)"
        );
        let url = serde_json::from_str::<Value>(&line).unwrap()["url"]
            .as_str()
            .unwrap()
            .to_string();
        GitServer {
            child,
            stdin,
            stdout,
            url,
        }
    }

    /// A new commit on `main` that changes the body of the skill `skills/trip-notes` to `body`.
    pub fn commit_skill(&mut self, body: &str) {
        writeln!(self.stdin.as_mut().unwrap(), "commit {body}").unwrap();
        self.stdin.as_mut().unwrap().flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
    }

    /// The `authorization` header of every request the server has received so far, in order (`None` when absent).
    pub fn authorizations(&mut self) -> Vec<Option<String>> {
        writeln!(self.stdin.as_mut().unwrap(), "requests").unwrap();
        self.stdin.as_mut().unwrap().flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str::<Vec<Value>>(&line)
            .expect("the fixture answers `requests` with a JSON line")
            .iter()
            .map(|h| h["authorization"].as_str().map(String::from))
            .collect()
    }
}

impl Drop for GitServer {
    fn drop(&mut self) {
        // The fixture removes its repositories, which may be large, when its input ends.
        self.stdin = None;
        for _ in 0..500 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
