//! PiDroid core: embeds QuickJS and runs the Pi harness.

pub mod agent;
pub mod app;
pub mod boundary;
pub mod broker;
#[cfg(feature = "test-hooks")]
pub mod conformance;
pub mod datadir;
pub mod diag;
pub mod egress;
pub mod export;
pub mod gateway;
mod host_args;
#[cfg(target_os = "android")]
mod jni;
pub mod policy;
pub mod runtime;
pub mod secrets;
pub mod shims;
pub mod storage;
pub mod surfaces;
pub mod ui;
pub mod vfs;
pub mod waker;

/// Routes `log` to logcat (tag `pidroid`); called on every JNI entry, effective once.
#[cfg(target_os = "android")]
fn init_android_logging() {
    android_logger::init_once(
        android_logger::Config::default()
            .with_tag("pidroid")
            .with_max_level(log::LevelFilter::Info),
    );
}
