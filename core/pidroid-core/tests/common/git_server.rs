//! The loopback git smart-HTTP server of `tests/fixtures/git_server.mjs`, run as a child process.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::Value;

/// The Node fixture server, killed when dropped.
pub struct GitServer {
    child: Child,
    stdin: ChildStdin,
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

    fn with_args(args: &[&str]) -> GitServer {
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/git_server.mjs");
        let mut child = Command::new("node")
            .arg(script)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("node starts the git fixture server");
        let stdin = child.stdin.take().unwrap();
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

    /// The `authorization` header of every request the server has received so far, in order (`None` when absent).
    pub fn authorizations(&mut self) -> Vec<Option<String>> {
        self.headers()
            .iter()
            .map(|h| h["authorization"].as_str().map(String::from))
            .collect()
    }

    /// The headers of every request the server has received so far, in order.
    pub fn headers(&mut self) -> Vec<Value> {
        writeln!(self.stdin, "requests").unwrap();
        self.stdin.flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).expect("the fixture answers `requests` with a JSON line")
    }
}

impl Drop for GitServer {
    fn drop(&mut self) {
        // The fixture removes its repositories when it exits; killing it leaves a temp folder at worst.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
