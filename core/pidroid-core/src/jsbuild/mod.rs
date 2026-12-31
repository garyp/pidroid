//! PiDroid's JavaScript as source on the phone: the base the APK carries
//! ([`source`]), unpacked into `<data>/js/base/`, and the JS data directory's version.

pub mod cache;
pub mod candidate;
pub mod card;
pub mod derived;
pub mod follow;
pub mod generations;
pub mod git;
pub mod history;
mod host_compat;
pub mod install;
pub mod overlay;
pub mod packages;
pub mod pipeline;
/// The host tool that prefills the base's cache entry: Rolldown and the engine, so never in a release library.
#[cfg(all(feature = "convert-child", feature = "in-process-runtime"))]
pub mod prefill;
pub mod proposal;
pub(crate) mod proposal_recovery;
pub(crate) mod proposal_store;
pub mod publish;
pub mod reconcile;
pub mod repo;
mod retry;
pub mod source;
#[cfg(all(feature = "test-hooks", feature = "convert-child"))]
pub mod test_support;
pub mod watchdog;

/// How long one bundle may take (30 s): [`pidroid_convert_wire::BUNDLE_DEADLINE`]. Build through
/// [`crate::convert::Converter::bundle`], which runs Rolldown in the converter, never here.
pub use pidroid_convert_wire::BUNDLE_DEADLINE as BUNDLE_TIMEOUT;

pub use cache::{BytecodeCache, CacheKey, CachedBuild};
pub use candidate::{evaluate_candidate, CandidateEnv, CandidateReport, SmokeStep};
pub use card::{card, SourceCard};
pub(crate) use derived::derive_archive;
pub use derived::{
    check_catalogs, Derived, DerivedError, DerivedRegistry, JsDerived, SkillFiles, CATALOG_REFUSAL,
};
pub use generations::{
    Change, GenMeta, GenSummary, GenerationStore, SmokeResult, SmokeResults, OVERLAY_VERSION,
};
pub use host_compat::RETIRED_HOST_FUNCTIONS;
pub use install::{
    install_snapshot, list_generations, set_generation, set_generation_offline, InstallEnv,
    InstallError, InstallHost, RestartFailure,
};
pub use overlay::{Overlay, OverlayEntry, OverlayError};
pub use pipeline::{
    build_and_compile, compile_error, load_effective, load_effective_lazy, BundleCompiler,
    CompileError, JsStatus, JsStatusHub, Loaded, Phase, PipelineEnv, PipelineError,
    RuntimeCompiler,
};
pub use proposal::{ProposedCommit, SourceProposals, StagedSource};
pub use reconcile::{
    check_waiting, clear_deferred, clear_notice_record, reconcile, reconcile_on_start,
    reconcile_with, replaced_by, Evaluate, Outcome, ReconcileEnv, Reconciled, Replaced,
    StartReport, UpdateNotice,
};
pub use retry::{try_again, try_again_offline};
#[cfg(feature = "test-hooks")]
pub(crate) use source::install_base_unsynced;
pub use source::{
    install_base, install_base_unseeded, open_js_dir, BaseManifest, BaseTree, JsDirError,
    BASE_SHA256, BASE_TGZ, JS_DATA_VERSION, QUICKJS_VERSION,
};
pub use watchdog::{Begun, BootWatchdog, ParkReason, MAX_FAILED_BOOTS};
