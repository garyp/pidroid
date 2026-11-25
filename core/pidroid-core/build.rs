use std::path::Path;

fn main() {
    embed_bundle();
    generate_wire_types();
}

fn embed_bundle() {
    let bundle = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/dist/agent.mjs");
    println!("cargo:rerun-if-changed={}", bundle.display());
    if !bundle.exists() {
        panic!(
            "{} is missing: run `npm run build` in runtime-js first",
            bundle.display()
        );
    }
    // `agent::BUNDLE` embeds it with `include_str!(env!("PIDROID_AGENT_BUNDLE"))`.
    let bundle = bundle.canonicalize().expect("canonical bundle path");
    println!("cargo:rustc-env=PIDROID_AGENT_BUNDLE={}", bundle.display());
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
