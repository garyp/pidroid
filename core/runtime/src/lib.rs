//! PiDroid's JS runtime: QuickJS with PiDroid's Web API shims, the boundary encoding of the
//! messages that cross it, and the embedded agent bundle. pidroid-core drives it, in process or
//! (Android's isolated `:runtime` service) in a process of its own; this crate never depends on
//! pidroid-core.

pub mod boundary;
pub mod bundle;
#[cfg(feature = "engine")]
pub mod child;
pub mod runtime;
#[cfg(feature = "engine")]
pub mod shims;
#[cfg(feature = "engine")]
pub mod trusted_child;
pub mod trusted_wire;
pub mod wire;

#[cfg(all(feature = "jni", target_os = "android"))]
mod android;
