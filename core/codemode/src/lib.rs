//! Codemode scripts' VMs (plan 2c, option A′; Tasks 1 and 1b), outside the security boundary.
//!
//! - [`wire`] (always built, no QuickJS): the VM's message types and the frames on the pipes
//!   between the core and a child. pidroid-core links only this (`default-features = false`).
//! - [`vm`] (feature `vm`): upstream pi-codemode's prelude on a native rquickjs VM (Task 1).
//! - [`child`] (feature `vm`): one run in a process of its own, [`child::serve`]: the
//!   `pidroid-codemode` binary on desktop, and Android's isolated `CodemodeService` through
//!   `libpidroid_codemode.so` (feature `jni`).
//!
//! This crate must never depend on pidroid-core.

pub mod wire;

#[cfg(feature = "vm")]
mod alloc;
#[cfg(feature = "vm")]
pub mod child;
#[cfg(feature = "vm")]
pub mod vm;

#[cfg(all(feature = "jni", target_os = "android"))]
mod android;
