use std::path::Path;

fn main() {
    // Pi Durable's version only. The agent bundle's code is built from source on the phone
    // (Phase 7 `pidroid-core::jsbuild`) and never embedded here, and the interface version is a
    // plain constant (`bundle::INTERFACE_VERSION`).
    embed_durable_version();
}

/// Sets `PIDROID_DURABLE_VERSION` (`bundle::DURABLE_VERSION`) to the version of the Pi Durable
/// package installed in `runtime-js/node_modules`, which the agent bundle is built from.
fn embed_durable_version() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime-js/node_modules/@earendil-works/pi-durable/package.json");
    println!("cargo:rerun-if-changed={}", path.display());
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}: run `npm ci` in runtime-js first", path.display()));
    let package: serde_json::Value = serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("{}: {e}: run `npm ci` in runtime-js again", path.display()));
    let version = package["version"]
        .as_str()
        .unwrap_or_else(|| panic!("{}: no version", path.display()));
    println!("cargo:rustc-env=PIDROID_DURABLE_VERSION={version}");
}
