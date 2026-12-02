//! The desktop spawner (the CLI and tests): each script's VM in a `pidroid-codemode` child
//! process, frames on its stdin and stdout, its address space capped (`RLIMIT_AS`,
//! [`CODEMODE_CHILD_MEMORY_BYTES`]) as the converter's `ChildRunner` caps its child.

use std::path::{Path, PathBuf};

use super::wire::CODEMODE_CHILD_MEMORY_BYTES;
use super::{CodemodeChild, CodemodeSpawner};

/// The child binary's file name (the `pidroid-codemode` crate's binary).
pub const CHILD_EXE: &str = "pidroid-codemode";

/// Starts `pidroid-codemode` children.
#[derive(Debug, Clone)]
pub struct ChildSpawner {
    exe: PathBuf,
}

impl ChildSpawner {
    /// Runs `exe` (a `pidroid-codemode` binary).
    pub fn new(exe: impl Into<PathBuf>) -> Self {
        Self { exe: exe.into() }
    }

    /// `pidroid-codemode` next to the running executable (the CLI), or, for a test binary in
    /// `target/<profile>/deps`, in `target/<profile>`, as `convert::ChildRunner::beside_current_exe`
    /// finds the converter. Always an absolute path; missing, every spawn fails.
    pub fn beside_current_exe() -> Self {
        let exe = std::env::current_exe().ok();
        let dir = exe.as_deref().and_then(|e| e.parent());
        let mut candidates: Vec<PathBuf> = dir.iter().map(|d| d.join(CHILD_EXE)).collect();
        if let Some(d) = dir.filter(|d| d.file_name().is_some_and(|n| n == "deps")) {
            candidates.extend(d.parent().map(|p| p.join(CHILD_EXE)));
        }
        let found = candidates.iter().find(|c| c.is_file()).or(candidates.first()).cloned();
        // No executable path at all: an empty path, which never starts.
        Self::new(found.unwrap_or_default())
    }

    /// The binary this spawner starts.
    pub fn exe(&self) -> &Path {
        &self.exe
    }
}

impl CodemodeSpawner for ChildSpawner {
    #[cfg(unix)]
    fn spawn(&self) -> Result<CodemodeChild, String> {
        use std::fs::File;
        use std::os::fd::OwnedFd;
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};

        let mut cmd = Command::new(&self.exe);
        // Its stderr is not read: an untrusted child must not fill a pipe or the core's log.
        cmd.env_clear()
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // SAFETY: the closure runs in the forked child before exec; it only makes one
        // setrlimit system call (async-signal-safe) and allocates nothing.
        unsafe {
            cmd.pre_exec(|| {
                use rustix::process::{setrlimit, Resource, Rlimit};
                let cap = Rlimit {
                    current: Some(CODEMODE_CHILD_MEMORY_BYTES),
                    maximum: Some(CODEMODE_CHILD_MEMORY_BYTES),
                };
                setrlimit(Resource::As, cap)?;
                Ok(())
            });
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", self.exe.display()))?;
        let to_child = File::from(OwnedFd::from(child.stdin.take().expect("piped stdin")));
        let from_child = File::from(OwnedFd::from(child.stdout.take().expect("piped stdout")));
        let pid = child.id();
        Ok(CodemodeChild::new(to_child, from_child, Some(pid), move || {
            let _ = child.kill();
            let _ = child.wait();
        }))
    }

    #[cfg(not(unix))]
    fn spawn(&self) -> Result<CodemodeChild, String> {
        Err("codemode needs a Unix child process".into())
    }
}
