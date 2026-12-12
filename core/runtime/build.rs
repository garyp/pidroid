use std::path::Path;

fn main() {
    // The bundle's digest and Pi Durable's version only. The bundle's code is built from source
    // on the phone (Phase 7 `pidroid-core::jsbuild`), never embedded here; the digest embed goes
    // in a later task.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(AGENT_DIR);
    let chunks = read_manifest(&dir);
    embed_bundle_digest(&dir, &chunks);
    embed_durable_version();
}

/// Sets `PIDROID_BUNDLE_SHA256` (`bundle::BUNDLE_SHA256`) in every build: the lowercase hex
/// SHA-256 over the bundle's files as the manifest lists them (`manifest.json`, `agent.mjs`, then
/// each chunk in manifest order), each as its name, a NUL, its length as 8 bytes little-endian
/// and its bytes. The core and a runtime child built from the same bundle hold the same value;
/// the child's `Start` answer carries it as a build-consistency check (Phase 4b G8), not a
/// security control: a hostile child can echo it.
fn embed_bundle_digest(dir: &Path, chunks: &[String]) {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    let names = ["manifest.json", "agent.mjs"]
        .into_iter()
        .chain(chunks.iter().map(String::as_str));
    for name in names {
        let path = dir.join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        let bytes = std::fs::read(&path).unwrap_or_else(|e| {
            panic!(
                "{}: {e}: run `npm run build` in runtime-js first",
                path.display()
            )
        });
        hasher.update(name.as_bytes());
        hasher.update([0]);
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    println!("cargo:rustc-env=PIDROID_BUNDLE_SHA256={hex}");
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

/// The agent bundle (spec C24, plan 2g Decision 24): `runtime-js/dist/agent/`, an entry
/// (`agent.mjs`) and the chunks the bundler splits off, all listed by `manifest.json`
/// (`{ "entry": "agent.mjs", "chunks": ["chunks/<name>-<hash>.mjs", …] }`, written by
/// `runtime-js/build.mjs`).
const AGENT_DIR: &str = "../../runtime-js/dist/agent";

/// Reads `runtime-js/dist/agent/manifest.json` and returns its chunk names, each checked to be a
/// plain `chunks/<file>.mjs` path (no `..`, no other directory).
fn read_manifest(dir: &Path) -> Vec<String> {
    let path = dir.join("manifest.json");
    println!("cargo:rerun-if-changed={}", path.display());
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "{}: {e}: run `npm run build` in runtime-js first",
            path.display()
        )
    });
    let manifest: serde_json::Value = serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("{}: {e}: run `npm run build` again", path.display()));
    assert_eq!(
        manifest["entry"],
        "agent.mjs",
        "{}: the entry is not agent.mjs",
        path.display()
    );
    manifest["chunks"]
        .as_array()
        .unwrap_or_else(|| panic!("{}: no chunk list", path.display()))
        .iter()
        .map(|c| {
            let c = c.as_str().expect("a chunk name is a string");
            let file = c.strip_prefix("chunks/").unwrap_or("");
            let plain = file.ends_with(".mjs")
                && file
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
                && !file.starts_with('.');
            assert!(plain, "{}: bad chunk name {c:?}", path.display());
            c.to_string()
        })
        .collect()
}
