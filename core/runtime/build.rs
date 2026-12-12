use std::path::Path;

fn main() {
    // Every build lists the chunks' names (`bundle::BUNDLE_CHUNK_NAMES`): pidroid-core resolves a
    // runtime child's imports against them. Only the engine embeds the bundle's bytes; without it
    // (pidroid-core's build when the runtime runs in a process of its own) no bytecode is
    // compiled, and rquickjs, the compiler, is not built.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(AGENT_DIR);
    let chunks = read_manifest(&dir);
    write_chunk_names(&chunks);
    embed_bundle_digest(&dir, &chunks);
    #[cfg(feature = "engine")]
    embed_bundle(&dir, chunks);
    embed_durable_version();
}

/// Writes `OUT_DIR/agent_chunk_names.rs`: `BUNDLE_CHUNK_NAMES`, the manifest's chunk names.
fn write_chunk_names(chunks: &[String]) {
    let list: String = chunks.iter().map(|n| format!("    {n:?},\n")).collect();
    let code = format!(
        "/// The agent bundle's chunks (`runtime-js/dist/agent/manifest.json`), by manifest name.\n\
         pub const BUNDLE_CHUNK_NAMES: &[&str] = &[\n{list}];\n"
    );
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    std::fs::write(out_dir.join("agent_chunk_names.rs"), code).expect("write agent_chunk_names.rs");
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

/// Reads one file of the agent bundle after checking it is complete (non-empty, ends with a
/// newline), and copies it to `OUT_DIR/<out>`. Embedding a snapshot taken by this run keeps a
/// half-written or stale path from reaching the binary. Returns the checked source and the copy.
#[cfg(feature = "engine")]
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
/// (`PIDROID_AGENT_BUNDLE`, which `bundle::BUNDLE`, test-hooks builds only, embeds) and compiled
/// to `OUT_DIR/agent.qbc` as module `agent` (`PIDROID_AGENT_BYTECODE`, `bundle::BUNDLE_BYTECODE`).
/// Each manifest chunk is checked the same way, copied to `OUT_DIR/agent/<name>` and compiled to
/// `OUT_DIR/agent/<name>.qbc` as the module named by its manifest name (`chunks/<file>.mjs`), and
/// `OUT_DIR/agent_chunks.rs` lists them: `BUNDLE_CHUNKS` (name → bytecode) and, for test-hooks
/// builds, `BUNDLE_CHUNK_SOURCES` (name → source, for the source boot). `bundle.rs` includes it.
#[cfg(feature = "engine")]
fn embed_bundle(dir: &Path, chunks: Vec<String>) {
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
         /// The chunks' sources, for the source boot (pidroid-core's\n\
         /// `AgentConfig::debug_boot_from_source`).\n\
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
#[cfg(feature = "engine")]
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
