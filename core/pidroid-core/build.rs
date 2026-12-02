use std::path::Path;

#[path = "src/resources_pack.rs"]
mod resources_pack;

fn main() {
    let source = embed_bundle();
    compile_bundle(&source);
    embed_codemode_prelude();
    generate_wire_types();
    embed_resources();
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

/// Copies `runtime-js/dist/agent.mjs` into `OUT_DIR` after checking it is a complete bundle
/// (non-empty, ends with a newline), and points `PIDROID_AGENT_BUNDLE` at the copy, which
/// `agent::BUNDLE` (test-hooks builds only) embeds with `include_str!`. Embedding a snapshot
/// taken by this run keeps a half-written or stale path from reaching the binary. Returns the
/// checked source.
fn embed_bundle() -> String {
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
    std::fs::write(&out, &text).expect("copy agent.mjs to OUT_DIR");
    println!("cargo:rustc-env=PIDROID_AGENT_BUNDLE={}", out.display());
    text
}

/// Copies `runtime-js/dist/codemode-prelude.js` (upstream pi-codemode's `PRELUDE_SOURCE`, written
/// by `runtime-js/build.mjs`) into `OUT_DIR`, as [`embed_bundle`] copies the bundle, and points
/// `PIDROID_CODEMODE_PRELUDE` at the copy, which `runtime::codemode_vm` embeds. The text is taken
/// byte for byte (no newline is added or required); a file that is empty or does not start like
/// the prelude's function expression fails the build.
fn embed_codemode_prelude() {
    let prelude =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/dist/codemode-prelude.js");
    println!("cargo:rerun-if-changed={}", prelude.display());
    let text = std::fs::read_to_string(&prelude).unwrap_or_else(|e| {
        panic!(
            "{}: {e}: run `npm run build` in runtime-js first",
            prelude.display()
        )
    });
    if !text.starts_with("(function (bridge,") || !text.trim_end().ends_with(')') {
        panic!(
            "{} is not pi-codemode's prelude (or is truncated): run `npm run build` in runtime-js again",
            prelude.display()
        );
    }
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("codemode-prelude.js");
    std::fs::write(&out, &text).expect("copy codemode-prelude.js to OUT_DIR");
    println!("cargo:rustc-env=PIDROID_CODEMODE_PRELUDE={}", out.display());
}

/// Compiles the bundle to QuickJS bytecode in `OUT_DIR/agent.qbc` and points
/// `PIDROID_AGENT_BYTECODE` at it; `agent::BUNDLE_BYTECODE` embeds it.
///
/// The compiler is the host build of the same pinned `rquickjs` (`=0.14.0`, one
/// `rquickjs-sys` in `Cargo.lock`, so the same QuickJS C source and `BC_VERSION`) that the
/// target links; no `rquickjs-sys` feature that changes the C build is enabled on either side
/// (`bindgen` only generates the Rust bindings). The bytecode is written little-endian, as
/// every target ABI is. A version mismatch would make the target's `JS_ReadObject` fail,
/// which is a boot error, never a fallback to source.
///
/// `strip_source` keeps the functions' source text out of the bytecode (Q13), so
/// `Function.prototype.toString` cannot return it; debug info (file names, line numbers) is
/// kept for readable stack traces. `strip_source` only makes a difference because
/// `strip_debug` is false: stripping debug info would drop the source text as well.
fn compile_bundle(source: &str) {
    use rquickjs::{Context, Module, Runtime, WriteOptions, WriteOptionsEndianness};

    let rt = Runtime::new().expect("QuickJS runtime");
    let ctx = Context::full(&rt).expect("QuickJS context");
    let bytes = ctx.with(|ctx| {
        let module = Module::declare(ctx.clone(), "agent", source).unwrap_or_else(|e| {
            let detail = ctx.catch();
            panic!("compiling agent.mjs: {e}: {detail:?}")
        });
        module
            .write(WriteOptions {
                endianness: WriteOptionsEndianness::Little,
                strip_source: true,
                strip_debug: false,
                ..Default::default()
            })
            .expect("write agent bytecode")
    });
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("agent.qbc");
    std::fs::write(&out, bytes).expect("write agent.qbc");
    println!("cargo:rustc-env=PIDROID_AGENT_BYTECODE={}", out.display());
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
