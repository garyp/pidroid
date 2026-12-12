//! PiDroid's JavaScript as source on the phone (Phase 7): the base the APK carries
//! ([`source`]), unpacked into `<data>/js/base/`, and the JS data directory's version.

pub mod cache;
pub mod derived;
pub mod pipeline;
pub mod source;
#[cfg(all(feature = "test-hooks", feature = "convert-child"))]
pub mod test_support;

/// How long one bundle may take (30 s): [`pidroid_convert_wire::BUNDLE_DEADLINE`]. Build through
/// [`crate::convert::Converter::bundle`], which runs Rolldown in the converter, never here.
pub use pidroid_convert_wire::BUNDLE_DEADLINE as BUNDLE_TIMEOUT;

pub use cache::{BytecodeCache, CacheKey, CachedBuild};
pub use derived::{
    check_catalogs, Derived, DerivedError, DerivedRegistry, JsDerived, SkillFiles, CATALOG_REFUSAL,
};
pub use pipeline::{
    compile_error, load_effective, BundleCompiler, CompileError, JsStatus, JsStatusHub, Loaded, Phase, PipelineEnv,
    PipelineError, RuntimeCompiler,
};
pub use source::{
    install_base, open_js_dir, BaseManifest, BaseTree, JsDirError, BASE_SHA256, BASE_TGZ,
    JS_DATA_VERSION,
};
