//! The desktop spawner (the CLI and tests): each script's VM in a `pidroid-codemode` child
//! process, frames on its stdin and stdout, its address space capped (`RLIMIT_AS`,
//! [`CODEMODE_CHILD_MEMORY_BYTES`]) as the converter's `ChildRunner` caps its child.

use std::path::{Path, PathBuf};

use super::wire::CODEMODE_CHILD_MEMORY_BYTES;
use super::{ChildProcess, CodemodeSpawner};
use crate::runtime_child::spawn_capped;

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
        Self::new(crate::runtime_child::beside_current_exe(CHILD_EXE))
    }

    /// The binary this spawner starts.
    pub fn exe(&self) -> &Path {
        &self.exe
    }
}

impl CodemodeSpawner for ChildSpawner {
    fn spawn(&self) -> Result<ChildProcess, String> {
        spawn_capped(&self.exe, &[], CODEMODE_CHILD_MEMORY_BYTES)
    }
}
