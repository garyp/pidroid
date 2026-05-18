//! asset_serving: read bundled WASM/asset files by allowlisted name and
//! return raw bytes over IPC. Used by BashToolEnv to load WASM modules
//! without granting JS direct filesystem access.

use tauri::{AppHandle, Manager};

const ALLOWED: &[&str] = &[
    "wash.wasm",
    "coreutils.wasm",
    "findutils.wasm",
    "diffutils.wasm",
    "ripgrep.wasm",
    "tiny-exit.wasm",
];

#[tauri::command]
pub async fn asset_serving(app: AppHandle, name: String) -> Result<Vec<u8>, String> {
    if !ALLOWED.contains(&name.as_str()) {
        return Err(format!("asset_serving: name not allowlisted: {name}"));
    }
    let path = app
        .path()
        .resolve(
            &format!("resources/wasm/{name}"),
            tauri::path::BaseDirectory::Resource,
        )
        .map_err(|e| format!("asset_serving: cannot resolve {name}: {e}"))?;
    std::fs::read(&path)
        .map_err(|e| format!("asset_serving: failed to read {name} from {}: {e}", path.display()))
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
