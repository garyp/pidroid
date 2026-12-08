//! The desktop spawner (the CLI and tests): each child a `pidroid-runtime` process, frames on
//! its stdin and stdout, its address space capped (`RLIMIT_AS`, [`RUNTIME_CHILD_MEMORY_BYTES`])
//! as codemode's `ChildSpawner` caps its child.

use std::path::{Path, PathBuf};

use super::{ChildKind, ChildProcess, RuntimeSpawner};

/// The child binary's file name (the `pidroid-runtime` crate's binary).
pub const RUNTIME_CHILD_EXE: &str = "pidroid-runtime";
/// The child's address space cap on the desktop (Caps: 768 MiB, the 256 MiB agent heap or the
/// 128 MiB sandbox heap, plus the engine and the bundle).
pub const RUNTIME_CHILD_MEMORY_BYTES: u64 = 768 << 20;

/// `name` next to the running executable (the CLI), or, for a test binary in
/// `target/<profile>/deps`, in `target/<profile>`, as `convert::ChildRunner::beside_current_exe`
/// finds the converter. Always an absolute path; missing, an empty path, which never starts.
pub(crate) fn beside_current_exe(name: &str) -> PathBuf {
    let exe = std::env::current_exe().ok();
    let dir = exe.as_deref().and_then(|e| e.parent());
    let mut candidates: Vec<PathBuf> = dir.iter().map(|d| d.join(name)).collect();
    if let Some(d) = dir.filter(|d| d.file_name().is_some_and(|n| n == "deps")) {
        candidates.extend(d.parent().map(|p| p.join(name)));
    }
    candidates
        .iter()
        .find(|c| c.is_file())
        .or(candidates.first())
        .cloned()
        .unwrap_or_default()
}

/// Starts `exe` with `args`: no environment, cwd `/`, stderr discarded (an untrusted child must
/// not fill a pipe or the core's log), its address space capped at `memory` bytes, in a process
/// group of its own; frames on its stdin and stdout. The kill ends the whole group, so nothing
/// the child forked keeps its pipes open.
#[cfg(unix)]
pub(crate) fn spawn_capped(exe: &Path, args: &[&str], memory: u64) -> Result<ChildProcess, String> {
    use std::fs::File;
    use std::os::fd::OwnedFd;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let mut cmd = Command::new(exe);
    cmd.args(args)
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    // SAFETY: the closure runs in the forked child before exec; it only makes one setrlimit
    // system call (async-signal-safe) and allocates nothing.
    unsafe {
        cmd.pre_exec(move || {
            use rustix::process::{setrlimit, Resource, Rlimit};
            let cap = Rlimit {
                current: Some(memory),
                maximum: Some(memory),
            };
            setrlimit(Resource::As, cap)?;
            Ok(())
        });
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", exe.display()))?;
    let to_child = File::from(OwnedFd::from(child.stdin.take().expect("piped stdin")));
    let from_child = File::from(OwnedFd::from(child.stdout.take().expect("piped stdout")));
    let pid = child.id();
    Ok(ChildProcess::new(
        to_child,
        from_child,
        Some(pid),
        move || {
            // The group's id is the child's pid, which stays taken until the wait below reaps it.
            if let Some(group) = rustix::process::Pid::from_raw(pid as i32) {
                let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
            }
            let _ = child.kill();
            let _ = child.wait();
        },
    ))
}

#[cfg(not(unix))]
pub(crate) fn spawn_capped(
    _exe: &Path,
    _args: &[&str],
    _memory: u64,
) -> Result<ChildProcess, String> {
    Err("a child process needs Unix".into())
}

/// Starts `pidroid-runtime` children.
#[derive(Debug, Clone)]
pub struct DesktopSpawner {
    exe: PathBuf,
    /// Test-only: the arguments every child gets instead of its kind's
    /// ([`DesktopSpawner::debug_args`]).
    #[cfg(feature = "test-hooks")]
    args: Option<Vec<String>>,
}

impl DesktopSpawner {
    /// Runs `exe` (a `pidroid-runtime` binary).
    pub fn new(exe: impl Into<PathBuf>) -> Self {
        Self {
            exe: exe.into(),
            #[cfg(feature = "test-hooks")]
            args: None,
        }
    }

    /// `pidroid-runtime` next to the running executable, or in `target/<profile>` for a test
    /// binary in `target/<profile>/deps`; missing, every spawn fails.
    pub fn beside_current_exe() -> Self {
        Self::new(beside_current_exe(RUNTIME_CHILD_EXE))
    }

    /// The binary this spawner starts.
    pub fn exe(&self) -> &Path {
        &self.exe
    }

    /// Test-only: start every child with `args` (such as `["hostile", "eof-mid-frame"]`).
    #[cfg(feature = "test-hooks")]
    pub fn debug_args(mut self, args: &[&str]) -> Self {
        self.args = Some(args.iter().map(|a| a.to_string()).collect());
        self
    }
}

impl RuntimeSpawner for DesktopSpawner {
    fn spawn(&self, kind: ChildKind) -> Result<ChildProcess, String> {
        let mode = match kind {
            ChildKind::Sandbox => "sandbox",
            ChildKind::Runtime => "runtime",
        };
        #[cfg(feature = "test-hooks")]
        if let Some(args) = &self.args {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            return spawn_capped(&self.exe, &args, RUNTIME_CHILD_MEMORY_BYTES);
        }
        spawn_capped(&self.exe, &[mode], RUNTIME_CHILD_MEMORY_BYTES)
    }
}
