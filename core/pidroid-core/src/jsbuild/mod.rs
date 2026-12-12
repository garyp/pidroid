//! PiDroid's JavaScript as source on the phone (Phase 7): the base the APK carries
//! ([`source`]), unpacked into `<data>/js/base/`, and the JS data directory's version.

pub mod source;

pub use source::{
    install_base, open_js_dir, BaseManifest, BaseTree, JsDirError, BASE_SHA256, BASE_TGZ,
    JS_DATA_VERSION,
};
