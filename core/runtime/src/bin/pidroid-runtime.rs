//! The JS runtime's child process on desktop (pidroid-core's `runtime_child::DesktopSpawner`):
//! frames in on stdin, frames out on stdout. It links only this crate, never pidroid-core.
//!
//! The frames go out on a duplicate of stdout, and descriptor 1 is then pointed at stderr: a
//! library that prints (rquickjs does, for a promise it fails to settle, as happens to a timer
//! still settling when its engine is stopped) would otherwise write into the frame pipe, and the
//! core would kill the child for a bad frame.
//!
//! - `pidroid-runtime sandbox`: one sandbox job ([`pidroid_runtime::child::serve_sandbox`]).
//! - `pidroid-runtime runtime`: the agent's runtime ([`pidroid_runtime::child::serve_runtime`]).
//! - `pidroid-runtime trusted`: the trusted process ([`pidroid_runtime::trusted_child`]).
//! - `pidroid-runtime hostile <case>` and `hostile-runtime <case>` (test hooks only): send the core
//!   bad frames; `hostile-runtime ignore-stop` is the agent's runtime that never answers a Stop.

use std::fs::File;
use std::os::fd::{AsFd, OwnedFd};

/// This process's stdin or stdout as a `File` of its own (a duplicate of the descriptor).
fn file(fd: std::os::fd::BorrowedFd<'_>) -> File {
    match fd.try_clone_to_owned() {
        Ok(fd) => File::from(OwnedFd::from(fd)),
        Err(_) => std::process::exit(2),
    }
}

fn main() {
    let input = file(std::io::stdin().as_fd());
    let output = file(std::io::stdout().as_fd());
    // SAFETY: both are this process's own standard descriptors, and nothing else is running yet.
    if unsafe { libc::dup2(libc::STDERR_FILENO, libc::STDOUT_FILENO) } < 0 {
        std::process::exit(2);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["sandbox"] => pidroid_runtime::child::serve_sandbox(input, output),
        // A library printing to stdout, as rquickjs does for a promise it fails to settle.
        #[cfg(feature = "test-hooks")]
        ["sandbox", "print"] => {
            println!("printed by a library");
            pidroid_runtime::child::serve_sandbox(input, output)
        }
        ["runtime"] => pidroid_runtime::child::serve_runtime(input, output),
        ["trusted"] => pidroid_runtime::trusted_child::serve_trusted(input, output),
        #[cfg(feature = "test-hooks")]
        ["hostile", case] => pidroid_runtime::child::serve_hostile(case, input, output),
        #[cfg(feature = "test-hooks")]
        ["hostile-runtime", "ignore-stop"] => {
            pidroid_runtime::child::serve_runtime_ignoring_export(input, output, "stopConversation")
        }
        #[cfg(feature = "test-hooks")]
        ["hostile-runtime", case] => {
            pidroid_runtime::child::serve_hostile_runtime(case, input, output)
        }
        _ => {
            eprintln!("usage: pidroid-runtime sandbox|runtime|trusted");
            std::process::exit(2)
        }
    }
}
