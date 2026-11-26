use std::path::Path;

fn main() {
    embed_bundle();
    generate_wire_types();
}

/// Copies `runtime-js/dist/agent.mjs` into `OUT_DIR` after checking it is a complete bundle
/// (non-empty, ends with a newline), and points `PIDROID_AGENT_BUNDLE` at the copy, which
/// `agent::BUNDLE` embeds with `include_str!`. Embedding a snapshot taken by this run keeps a
/// half-written or stale path from reaching the binary.
fn embed_bundle() {
    let bundle = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/dist/agent.mjs");
    println!("cargo:rerun-if-changed={}", bundle.display());
    let text = std::fs::read_to_string(&bundle).unwrap_or_else(|e| {
        panic!(
            "{}: {e}: run `npm run build` in runtime-js first",
            bundle.display()
        )
    });
    if text.is_empty() || !text.ends_with('\n') {
        panic!(
            "{} is empty or truncated (no final newline): run `npm run build` in runtime-js again",
            bundle.display()
        );
    }
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("agent.mjs");
    std::fs::write(&out, text).expect("copy agent.mjs to OUT_DIR");
    println!("cargo:rustc-env=PIDROID_AGENT_BUNDLE={}", out.display());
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
