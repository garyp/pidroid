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
        // The entries below are on the allowlist but the WASM binaries have not
        // yet been bundled; they will return a "not bundled yet" error at runtime
        // rather than a panic at compile time.
        _ => None,
    }
}

#[tauri::command]
pub async fn asset_serving(_app: tauri::AppHandle, name: String) -> Result<Vec<u8>, String> {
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
    }
}
