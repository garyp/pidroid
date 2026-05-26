// src-tauri/src/mount/driver.rs
use serde::{Deserialize, Serialize};

use crate::mount::{Capabilities, FsError, RelPath};

#[derive(Clone, Copy, Debug, Default)]
pub struct FsCallContext {
    /// Present iff the call originated from a WASI process.
    /// SET BY THE DISPATCHER from authoritative host state (getProcessState().pid
    /// on the worker side; analogous on the Rust side if ever needed). Never set
    /// from caller-supplied syscall arguments — that would let one WASI process
    /// read another's per-process state (e.g., MemFS /tmp).
    pub process_id: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DirEntry {
    pub name: String,
    pub is_file: bool,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileStats {
    pub is_file: bool,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: Option<u64>,
}

pub trait FsDriver: Send + Sync {
    /// Stable identifier for this driver kind. Goes into mount snapshots and
    /// layer-policy allowlists. Must match snake_case convention
    /// (e.g. "sandbox", "bundled_resources").
    fn kind(&self) -> &'static str;
    fn capabilities(&self) -> Capabilities;
    fn read_file(&self, rel: &RelPath, ctx: &FsCallContext) -> Result<Vec<u8>, FsError>;
    fn write_file(&self, rel: &RelPath, content: &[u8], ctx: &FsCallContext) -> Result<(), FsError>;
    fn exists(&self, rel: &RelPath, ctx: &FsCallContext) -> Result<bool, FsError>;
    fn stat(&self, rel: &RelPath, ctx: &FsCallContext) -> Result<FileStats, FsError>;
    fn readdir(&self, rel: &RelPath, ctx: &FsCallContext) -> Result<Vec<DirEntry>, FsError>;
    fn mkdir(&self, rel: &RelPath, ctx: &FsCallContext) -> Result<(), FsError>;
    fn unlink(&self, rel: &RelPath, ctx: &FsCallContext) -> Result<(), FsError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoopDriver;
    impl FsDriver for NoopDriver {
        fn kind(&self) -> &'static str { "noop" }
        fn capabilities(&self) -> Capabilities { Capabilities::READ_ONLY }
        fn read_file(&self, _: &RelPath, _: &FsCallContext) -> Result<Vec<u8>, FsError> { Err(FsError::NotSupported) }
        fn write_file(&self, _: &RelPath, _: &[u8], _: &FsCallContext) -> Result<(), FsError> { Err(FsError::ReadOnly) }
        fn exists(&self, _: &RelPath, _: &FsCallContext) -> Result<bool, FsError> { Ok(false) }
        fn stat(&self, _: &RelPath, _: &FsCallContext) -> Result<FileStats, FsError> { Err(FsError::NotFound) }
        fn readdir(&self, _: &RelPath, _: &FsCallContext) -> Result<Vec<DirEntry>, FsError> { Ok(vec![]) }
        fn mkdir(&self, _: &RelPath, _: &FsCallContext) -> Result<(), FsError> { Err(FsError::ReadOnly) }
        fn unlink(&self, _: &RelPath, _: &FsCallContext) -> Result<(), FsError> { Err(FsError::ReadOnly) }
    }

    #[test]
    fn driver_trait_compiles_and_is_object_safe() {
        let _: Box<dyn FsDriver> = Box::new(NoopDriver);
    }
}
