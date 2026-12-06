use std::path::Path;

#[path = "src/resources_pack.rs"]
mod resources_pack;

fn main() {
    embed_bundle();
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

/// The agent bundle (spec C24, plan 2g Decision 24): `runtime-js/dist/agent/`, an entry
/// (`agent.mjs`) and the chunks esbuild split off, all listed by `manifest.json`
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

/// Reads one file of the agent bundle after checking it is complete (non-empty, ends with a
/// newline), and copies it to `OUT_DIR/<out>`. Embedding a snapshot taken by this run keeps a
/// half-written or stale path from reaching the binary. Returns the checked source and the copy.
fn read_bundle_file(path: &Path, out: &str) -> (String, std::path::PathBuf) {
    println!("cargo:rerun-if-changed={}", path.display());
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| {
        panic!(
            "{}: {e}: run `npm run build` in runtime-js first",
            path.display()
        )
    });
    if text.is_empty() || !text.ends_with('\n') {
        panic!(
            "{} is empty or truncated (no final newline): run `npm run build` in runtime-js again",
            path.display()
        );
    }
    let copy = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join(out);
    std::fs::create_dir_all(copy.parent().expect("a parent")).expect("create the copy's directory");
    std::fs::write(&copy, &text).unwrap_or_else(|e| panic!("copy {out} to OUT_DIR: {e}"));
    (text, copy)
}

/// Embeds the agent bundle. The entry is copied to `OUT_DIR/agent.mjs`
/// (`PIDROID_AGENT_BUNDLE`, which `agent::BUNDLE`, test-hooks builds only, embeds) and compiled
/// to `OUT_DIR/agent.qbc` as module `agent` (`PIDROID_AGENT_BYTECODE`, `agent::BUNDLE_BYTECODE`).
/// Each manifest chunk is checked the same way, copied to `OUT_DIR/agent/<name>` and compiled to
/// `OUT_DIR/agent/<name>.qbc` as the module named by its manifest name (`chunks/<file>.mjs`), and
/// `OUT_DIR/agent_chunks.rs` lists them: `BUNDLE_CHUNKS` (name → bytecode) and, for test-hooks
/// builds, `BUNDLE_CHUNK_SOURCES` (name → source, for the source boot). `agent.rs` includes it.
fn embed_bundle() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(AGENT_DIR);
    let chunks = read_manifest(&dir);
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let (entry, copy) = read_bundle_file(&dir.join("agent.mjs"), "agent.mjs");
    println!("cargo:rustc-env=PIDROID_AGENT_BUNDLE={}", copy.display());
    let chunks: Vec<(String, String, std::path::PathBuf)> = chunks
        .into_iter()
        .map(|name| {
            let (source, copy) = read_bundle_file(&dir.join(&name), &format!("agent/{name}"));
            (name, source, copy)
        })
        .collect();
    let sources: Vec<(&str, &str)> = chunks
        .iter()
        .map(|(n, s, _)| (n.as_str(), s.as_str()))
        .collect();
    let qbc = out_dir.join("agent.qbc");
    std::fs::write(&qbc, compile_module("agent", &entry, &sources)).expect("write agent.qbc");
    println!("cargo:rustc-env=PIDROID_AGENT_BYTECODE={}", qbc.display());
    let mut bytecode_list = String::new();
    let mut source_list = String::new();
    for (name, source, copy) in &chunks {
        let qbc = out_dir.join(format!("agent/{name}.qbc"));
        std::fs::write(&qbc, compile_module(name, source, &sources))
            .unwrap_or_else(|e| panic!("write {}: {e}", qbc.display()));
        bytecode_list += &format!(
            "    ({name:?}, include_bytes!({:?})),\n",
            qbc.display().to_string()
        );
        source_list += &format!(
            "    ({name:?}, include_str!({:?})),\n",
            copy.display().to_string()
        );
    }
    let code = format!(
        "/// The agent bundle's chunks (`runtime-js/dist/agent/manifest.json`), by manifest name, as\n\
         /// QuickJS bytecode compiled by `build.rs` under that name.\n\
         pub const BUNDLE_CHUNKS: &[(&str, &[u8])] = &[\n{bytecode_list}];\n\n\
         /// The chunks' sources, for the source boot ([`AgentConfig::debug_boot_from_source`]).\n\
         #[cfg(feature = \"test-hooks\")]\n\
         pub const BUNDLE_CHUNK_SOURCES: &[(&str, &str)] = &[\n{source_list}];\n"
    );
    std::fs::write(out_dir.join("agent_chunks.rs"), code).expect("write agent_chunks.rs");
}

/// Compiles module `name` (the entry as `agent`, a chunk under its manifest name) to QuickJS
/// bytecode. QuickJS registers a module loaded from bytecode under the name compiled into it, and
/// a dynamic `import()` resolves against the name of the function that runs it (its debug file
/// name, kept below), so both must be the name the runtime's loader knows the module by.
///
/// QuickJS resolves and loads a module's static imports when it compiles it (quickjs-ng
/// `__JS_EvalInternal` calls `js_resolve_module` also for `JS_EVAL_FLAG_COMPILE_ONLY`), so each
/// module is compiled in a runtime of its own whose loader declares the `chunks` it imports from
/// their source: upstream's `BuiltinResolver` (relative names against the importer's directory,
/// as the runtime's `AgentChunks`) and `BuiltinLoader` (rquickjs 0.14.0
/// `src/loader/builtin_{resolver,loader}.rs`). Only the module's own function is written; its
/// imports stay names, resolved again at load by the runtime.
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
/// kept for readable stack traces and for `import()`'s base name. `strip_source` only makes a
/// difference because `strip_debug` is false: stripping debug info would drop the source text
/// as well.
fn compile_module(name: &str, source: &str, chunks: &[(&str, &str)]) -> Vec<u8> {
    use rquickjs::loader::{BuiltinLoader, BuiltinResolver};
    use rquickjs::{Context, Module, Runtime, WriteOptions, WriteOptionsEndianness};

    let rt = Runtime::new().expect("QuickJS runtime");
    let mut resolver = BuiltinResolver::default();
    let mut loader = BuiltinLoader::default();
    for (n, s) in chunks {
        resolver.add_module(*n);
        loader.add_module(*n, *s);
    }
    rt.set_loader(resolver, loader);
    let ctx = Context::full(&rt).expect("QuickJS context");
    ctx.with(|ctx| {
        let module = Module::declare(ctx.clone(), name, source).unwrap_or_else(|e| {
            let detail = ctx.catch();
            panic!("compiling {name}: {e}: {detail:?}")
        });
        module
            .write(WriteOptions {
                endianness: WriteOptionsEndianness::Little,
                strip_source: true,
                strip_debug: false,
                ..Default::default()
            })
            .unwrap_or_else(|e| panic!("write {name} bytecode: {e}"))
    })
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
