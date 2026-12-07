//! The JS runtime's child process on desktop (pidroid-core's `runtime_child::DesktopSpawner`):
//! frames in on stdin, frames out on stdout. It links only this crate, never pidroid-core.
//!
//! - `pidroid-runtime sandbox`: one sandbox job ([`pidroid_runtime::child::serve_sandbox`]).
//! - `pidroid-runtime hostile <case>` (test hooks only): sends the core a bad frame.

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
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["sandbox"] => pidroid_runtime::child::serve_sandbox(input, output),
        #[cfg(feature = "test-hooks")]
        ["hostile", case] => pidroid_runtime::child::serve_hostile(case, input, output),
        _ => {
            eprintln!("usage: pidroid-runtime sandbox");
            std::process::exit(2)
        }
    }
}
