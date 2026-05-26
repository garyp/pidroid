// src-tauri/src/mount/mod.rs
//
// Filesystem mount mechanism. See docs/superpowers/specs/2026-05-26-fs-mount-mechanism-design.md.

// Modules and exports populated incrementally by Tasks 1.2-1.8.

mod capabilities;
mod error;
mod path;
pub use capabilities::Capabilities;
pub use error::FsError;
pub use path::RelPath;
