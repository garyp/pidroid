//! asset_serving: read bundled WASM/asset files by allowlisted name and
//! return raw bytes over IPC. Used by BashToolEnv to load WASM modules
//! without granting JS direct filesystem access.
//!
//! # Platform portability
//!
//! `BaseDirectory::Resource` resolves to a real filesystem path on desktop but
//! returns an `asset://localhost/…` URL on Android (where resources live inside
//! the APK and `std::fs::read` cannot open URLs). To work on both platforms we
//! embed the WASM bytes at compile time with `include_bytes!`, which is zero-cost
//! at runtime and requires no platform-specific code paths.
//!
//! # Optional binaries
//!
//! coreutils and diffutils are included only when their .wasm files are present
//! in `resources/wasm/` at build time. `build.rs` generates `wasm_bundles.rs`
//! (in OUT_DIR) with an `optional_wasm()` function that returns `Some(bytes)`
//! or `None` accordingly. wash and tiny-exit are always required; their absence
//! causes a compile-time error via `include_bytes!`.
//!
//! findutils and ripgrep remain in the ALLOWED list so the runtime error message
//! is accurate ("not bundled yet"), but they are deferred pending upstream WASI
//! support: findutils has deep Unix syscall deps (getgrnam, sysconf(ARG_MAX))
//! with no WASI equivalent; ripgrep has no official WASI build.

// Include the build.rs-generated file that handles optional WASM binaries.
include!(concat!(env!("OUT_DIR"), "/wasm_bundles.rs"));

const ALLOWED: &[&str] = &[
    "wash.wasm",
    "coreutils.wasm",
    "findutils.wasm",
    "diffutils.wasm",
    "ripgrep.wasm",
    "tiny-exit.wasm",
];

/// Return the compile-time-embedded bytes for a bundled WASM, or `None` if the
/// file was not present in `resources/wasm/` at build time.
fn embedded_wasm(name: &str) -> Option<&'static [u8]> {
    match name {
        "wash.wasm" => Some(include_bytes!("../resources/wasm/wash.wasm")),
        "tiny-exit.wasm" => Some(include_bytes!("../resources/wasm/tiny-exit.wasm")),
        // coreutils, diffutils: conditionally included by build.rs.
        // findutils, ripgrep: deferred — no WASI-compatible upstream version.
        other => optional_wasm(other),
    }
}

#[tauri::command]
pub async fn asset_serving(name: String) -> Result<Vec<u8>, String> {
    if !ALLOWED.contains(&name.as_str()) {
        return Err(format!("asset_serving: name not allowlisted: {name}"));
    }
    embedded_wasm(&name)
        .map(|bytes| bytes.to_vec())
        .ok_or_else(|| format!("asset_serving: {name} is not bundled yet"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_constant_is_what_we_expect() {
        // Tripwire: if the allowlist changes accidentally, this test fires
        // and the developer must confirm the change.
        assert_eq!(ALLOWED.len(), 6);
        assert!(ALLOWED.contains(&"tiny-exit.wasm"));
        assert!(ALLOWED.contains(&"wash.wasm"));
        assert!(ALLOWED.contains(&"coreutils.wasm"));
        assert!(ALLOWED.contains(&"findutils.wasm"));
        assert!(ALLOWED.contains(&"diffutils.wasm"));
    }

    #[test]
    fn always_present_binaries_are_embedded() {
        assert!(embedded_wasm("wash.wasm").is_some(), "wash.wasm must be embedded");
        assert!(embedded_wasm("tiny-exit.wasm").is_some(), "tiny-exit.wasm must be embedded");
    }

    #[test]
    fn unlisted_name_is_rejected() {
        // Non-allowlisted names must not be served.
        assert!(embedded_wasm("../../etc/passwd").is_none());
    }
}
