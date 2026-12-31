//! PiDroid core: embeds QuickJS and runs the Pi harness.

/// Hides modules from flutter_rust_bridge_codegen, which reads the whole crate (cargo expand
/// with `--cfg frb_expand`) and would otherwise parse every type and trait impl in it (it
/// panics on unit structs with trait impls, and matches types by bare name). The doc is the
/// encoded form of `#[frb(ignore)]` (hex), which the codegen decodes; `#[frb]` itself cannot
/// annotate a `mod x;` declaration. Only `ui` (the bridge's `crate::ui::api`) stays visible.
macro_rules! frb_hidden {
    ($($(#[$meta:meta])* $vis:vis mod $name:ident;)*) => {
        $(
            $(#[$meta])*
            #[cfg_attr(frb_expand, doc = "frb_encoded(235b6672622869676e6f7265295d)")]
            $vis mod $name;
        )*
    };
}

/// What typify's generated types call by path (`build.rs`).
mod generated_serde {
    use serde::{Deserialize, Deserializer};

    /// An optional property that is present holds a value: `null` is refused unless `T` takes it.
    pub(crate) fn deserialize_some<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
    where
        D: Deserializer<'de>,
        T: Deserialize<'de>,
    {
        T::deserialize(deserializer).map(Some)
    }
}

frb_hidden! {
    pub mod a2ui;
    pub mod agent;
    pub mod anytype;
    pub mod app;
    pub mod awake;
    mod asks;
    pub mod backup;
    pub mod broker;
    pub mod codemode;
    #[cfg(feature = "test-hooks")]
    pub mod conformance;
    pub mod datadir;
    pub mod device;
    pub mod convert;
#[cfg(feature = "test-hooks")]
pub mod convert_probe;
    pub mod diag;
    pub mod disk_space;
    pub mod egress;
    mod exchange;
    pub mod export;
    pub mod ext;
    pub mod gateway;
    mod host_args;
    pub mod html_text;
    pub mod images;
    pub mod zone;
    pub mod jsbuild;
    mod limit_log;
    pub mod mcp;
    pub mod media;
    pub mod models;
    #[cfg(target_os = "android")]
    mod jni;
    #[cfg(feature = "test-hooks")]
    pub mod perf;
    pub mod pi_package;
    pub mod policy;
    pub mod providers;
    pub mod redact;
    mod rename;
    pub mod resources;
    pub mod review;
    mod staged;
    pub mod runtime_child;
    pub mod secrets;
    pub mod signin;
    pub mod skills;
    pub mod storage;
    pub mod surfaces;
    pub mod templates;
    mod trusted;
    pub mod trusted_supervisor;
    pub mod ui_runs;
    pub mod ui_slots;
    pub mod vfs;
    pub mod waker;
}
mod frb_generated;
pub mod ui;

// The JS runtime lives in its own crate (Phase 4 Task 3), which never depends on this one; these
// keep its modules at their old paths.
#[cfg(feature = "in-process-runtime")]
pub use pidroid_runtime::shims;
pub use pidroid_runtime::{boundary, runtime};

/// Routes `log` to logcat (tag `pidroid`); called on every JNI entry, effective once.
#[cfg(target_os = "android")]
fn init_android_logging() {
    android_logger::init_once(
        android_logger::Config::default()
            .with_tag("pidroid")
            .with_max_level(log::LevelFilter::Info),
    );
}
