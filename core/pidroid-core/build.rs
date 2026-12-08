use std::path::Path;

#[path = "src/resources_pack.rs"]
mod resources_pack;

fn main() {
    generate_wire_types();
    embed_resources();
    siwc_cfg();
}

/// Sign in with ChatGPT is compiled in only with `test-hooks` or a client id (Decision 17, F17):
/// `PIDROID_OPENAI_SIWC_CLIENT_ID` set and not empty sets `cfg(pidroid_siwc)`; empty counts as
/// unset. Without either, the release library has no ChatGPT method and no
/// `dynamic_agent_client` (scripts/release-check.sh greps the `.so`).
fn siwc_cfg() {
    println!("cargo::rustc-check-cfg=cfg(pidroid_siwc)");
    println!("cargo:rerun-if-env-changed=PIDROID_OPENAI_SIWC_CLIENT_ID");
    if std::env::var("PIDROID_OPENAI_SIWC_CLIENT_ID").is_ok_and(|v| !v.is_empty()) {
        println!("cargo:rustc-cfg=pidroid_siwc");
    }
}

/// Packs `runtime-js/dist/resources` (the `/resources` mount, assembled by
/// `runtime-js/scripts/resources.mjs`) into the deterministic gzip tar `OUT_DIR/resources.tar.gz`
/// that `resources::RESOURCES_TGZ` embeds, and sets `PIDROID_RESOURCES_SHA256` to its SHA-256
/// (`resources::RESOURCES_SHA256`). Cargo reruns this when anything under the directory changes.
fn embed_resources() {
    use sha2::{Digest, Sha256};

    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/dist/resources");
    println!("cargo:rerun-if-changed={}", dir.display());
    if !dir.join("README.md").is_file() {
        panic!(
            "{} is missing or incomplete: run `npm run build` in runtime-js first",
            dir.display()
        );
    }
    let archive =
        resources_pack::pack_dir(&dir).unwrap_or_else(|e| panic!("packing {}: {e}", dir.display()));
    let digest: String = Sha256::digest(&archive)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("resources.tar.gz");
    std::fs::write(&out, &archive).expect("write resources.tar.gz");
    println!("cargo:rustc-env=PIDROID_RESOURCES_SHA256={digest}");
}

/// Writes `OUT_DIR/wire.rs` from the capability schema (spec §6.3); `broker::wire`
/// includes it. Running typify here, not through `import_types!`, keeps it a build-only
/// dependency.
fn generate_wire_types() {
    let schema_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../schema/capabilities.schema.json");
    println!("cargo:rerun-if-changed={}", schema_path.display());
    let text = std::fs::read_to_string(&schema_path).expect("read capability schema");
    let schema: schemars::schema::RootSchema =
        serde_json::from_str(&text).expect("capability schema is a JSON Schema");
    let mut space = typify::TypeSpace::new(&typify::TypeSpaceSettings::default());
    space
        .add_root_schema(schema)
        .expect("typify accepts the capability schema");
    let code = space.to_stream().expect("typify generates the wire types");
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("wire.rs");
    std::fs::write(out, code.to_string()).expect("write wire.rs");
}
