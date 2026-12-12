//! Phase 7 Task 7: the runtime compiles PiDroid's JS modules to QuickJS bytecode on request and
//! loads bytecode it is handed. The real tree (`runtime-js`) is built once per test process by
//! `pidroid-bundle` (Rolldown), as pidroid-core's `jsbuild::test_support` does.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use pidroid_bundle::{build_agent, BuildOutput, Tree};
use pidroid_runtime::bundle::INTERFACE_VERSION;
use pidroid_runtime::runtime::{
    AgentRuntime, HostTable, Message, ModuleCode, ModuleSource, RuntimeError, RuntimeHandle,
    RuntimeLimits, Trust, AGENT_MODULE,
};
use pidroid_runtime::wire::{MAX_COMPILE_FRAME_BYTES, MAX_COMPILE_MODULES};

/// `PIDROID_REQUIRE_REAL_TREE=1` (scripts/test.sh): a test that would skip panics with the reason.
fn skip(reason: &str) {
    if std::env::var("PIDROID_REQUIRE_REAL_TREE").as_deref() == Ok("1") {
        panic!("PIDROID_REQUIRE_REAL_TREE=1 and the test would be skipped: {reason}");
    }
    eprintln!("SKIPPED: {reason}");
}

/// The base build of `runtime-js`, once per process, or `None` (with a message) when the tree
/// cannot be read. `build_agent` blocks on a runtime of its own, so it runs on a plain thread,
/// never inside a test's Tokio runtime.
fn base_build() -> Option<&'static BuildOutput> {
    static BUILD: OnceLock<Result<BuildOutput, String>> = OnceLock::new();
    let built = BUILD.get_or_init(|| {
        std::thread::spawn(|| {
            let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js");
            if !root.join("node_modules").is_dir() {
                return Err("runtime-js/node_modules is absent (run `npm ci` there)".to_string());
            }
            let tree = Tree::from_dir(&root, None).map_err(|e| e.to_string())?;
            build_agent(&tree).map_err(|e| e.to_string())
        })
        .join()
        .unwrap_or_else(|_| Err("the build panicked".into()))
    });
    match built {
        Ok(out) => Some(out),
        Err(e) => {
            skip(e);
            None
        }
    }
}

/// The base's sources as `compile_bundle` takes them: the entry and `(name, source)` chunks.
fn sources(out: &BuildOutput) -> (String, Vec<(String, String)>) {
    let text = |b: &[u8]| String::from_utf8(b.to_vec()).expect("a build output is UTF-8");
    (
        text(&out.entry_source),
        out.chunks
            .iter()
            .map(|(n, b)| (n.clone(), text(b)))
            .collect(),
    )
}

/// The base's bytecode, compiled once per process.
fn base_bytecode() -> Option<&'static Vec<(String, Vec<u8>)>> {
    static BYTECODE: OnceLock<Vec<(String, Vec<u8>)>> = OnceLock::new();
    let out = base_build()?;
    Some(BYTECODE.get_or_init(|| {
        let (entry, chunks) = sources(out);
        pidroid_runtime::runtime::compile_modules(&entry, &chunks).expect("the base compiles")
    }))
}

/// Serves compiled chunks to the imports of a loaded entry: relative names against the importer's
/// directory, bytecode from the map.
struct Compiled(HashMap<String, &'static [u8]>);

impl ModuleSource for Compiled {
    fn resolve(&self, base: &str, name: &str) -> Result<String, String> {
        if !(name.starts_with("./") || name.starts_with("../")) {
            return Ok(name.to_string());
        }
        let mut parts: Vec<&str> = base.split('/').collect();
        parts.pop();
        for seg in name.split('/') {
            match seg {
                "." => {}
                ".." => {
                    parts.pop();
                }
                s => parts.push(s),
            }
        }
        Ok(parts.join("/"))
    }

    fn load(&self, name: &str) -> Result<ModuleCode, String> {
        self.0
            .get(name)
            .map(|b| ModuleCode::Bytecode(b))
            .ok_or_else(|| format!("no module {name}"))
    }
}

fn spawn(modules: Arc<dyn ModuleSource>) -> RuntimeHandle {
    RuntimeHandle::spawn_with_modules(RuntimeLimits::default(), HostTable::new(), modules).unwrap()
}

/// The base compiles; its entry loads from the compiled bytes (leaked by `load_bytecode`) with
/// its chunks served as compiled bytecode, and the booted entry answers `interfaceVersion`.
#[tokio::test(flavor = "multi_thread")]
async fn compiled_modules_load_and_boot() {
    let Some(base) = base_build() else { return };
    let (entry, chunks) = sources(base);
    let probe = spawn(Arc::new(Compiled(HashMap::new())));
    let compiled = AgentRuntime::compile_bundle(&probe, &entry, &chunks)
        .await
        .expect("compiles");
    probe.shutdown().await;
    assert_eq!(compiled[0].0, AGENT_MODULE);
    let names: Vec<&str> = compiled[1..].iter().map(|(n, _)| n.as_str()).collect();
    let want: Vec<&str> = chunks.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names, want,
        "the chunks come back under their manifest names, in order"
    );

    let served: HashMap<String, &'static [u8]> = compiled[1..]
        .iter()
        .map(|(n, b)| (n.clone(), &*Box::leak(b.clone().into_boxed_slice())))
        .collect();
    let rt = spawn(Arc::new(Compiled(served)));
    AgentRuntime::load_bytecode(&rt, AGENT_MODULE, compiled[0].1.clone(), Trust::Bundled)
        .await
        .unwrap_or_else(|e| panic!("the entry loads: {e:?}"));
    let version = rt
        .call(AGENT_MODULE, "interfaceVersion", Message::json("[]"))
        .await
        .expect("interfaceVersion");
    assert_eq!(version.json, INTERFACE_VERSION.to_string());
    rt.shutdown().await;
}

/// A small module's bytecode, for the tests that need no tree.
fn tiny() -> Vec<u8> {
    let out = pidroid_runtime::runtime::compile_modules("export function v() { return 7; }", &[])
        .unwrap();
    out.into_iter().next().unwrap().1
}

/// Bytes that cannot be this build's bytecode are an error, never an abort: random bytes, a wrong
/// version byte, an empty slice, and a real module cut short.
#[tokio::test]
async fn load_bytecode_rejects_garbage() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HostTable::new()).unwrap();
    let real = tiny();
    let mut wrong_version = real.clone();
    wrong_version[0] = wrong_version[0].wrapping_add(1);
    let mut random = vec![0u8; 512];
    // A deterministic spread, none of it a version byte of this build.
    for (i, b) in random.iter_mut().enumerate() {
        *b = (i.wrapping_mul(131) % 251) as u8 | 0x80;
    }
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("random", random),
        ("wrong version", wrong_version),
        ("empty", Vec::new()),
        ("truncated", real[..real.len() / 2].to_vec()),
        ("header only", real[..4].to_vec()),
    ];
    for (what, bytes) in cases {
        let res = AgentRuntime::load_bytecode(&rt, AGENT_MODULE, bytes, Trust::Bundled).await;
        assert!(matches!(res, Err(RuntimeError::Js(_))), "{what}: {res:?}");
    }
    // The runtime still works, and the real bytes load.
    AgentRuntime::load_bytecode(&rt, AGENT_MODULE, real, Trust::Bundled)
        .await
        .unwrap();
    assert_eq!(
        rt.call(AGENT_MODULE, "v", Message::json("[]"))
            .await
            .unwrap()
            .json,
        "7"
    );
    rt.shutdown().await;
}

/// QuickJS registers a module under the name compiled into its bytecode, so bytes load only
/// under that name.
#[tokio::test]
async fn bytecode_loads_only_under_the_name_compiled_in() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HostTable::new()).unwrap();
    let res = AgentRuntime::load_bytecode(&rt, "chunks/x.mjs", tiny(), Trust::Bundled).await;
    match res {
        Err(RuntimeError::Js(m)) => {
            assert!(
                m.contains("compiled as module \"agent\" cannot load as \"chunks/x.mjs\""),
                "{m}"
            )
        }
        other => panic!("{other:?}"),
    }
    AgentRuntime::load_bytecode(&rt, AGENT_MODULE, tiny(), Trust::Bundled)
        .await
        .unwrap();
    rt.shutdown().await;
}

/// The base fits the compile caps with room to spare; the sizes it measures are printed for
/// the record (`--nocapture`).
#[tokio::test(flavor = "multi_thread")]
async fn compile_frame_cap_fits_the_base() {
    let Some(base) = base_build() else { return };
    let Some(bytecode) = base_bytecode() else {
        return;
    };
    let (entry, chunks) = sources(base);
    let source_bytes = chunks.iter().fold(entry.len(), |n, (_, s)| n + s.len());
    let bytecode_bytes: usize = bytecode.iter().map(|(_, b)| b.len()).sum();
    eprintln!(
        "compile sizes: {source_bytes} bytes of source in ({} modules), {bytecode_bytes} bytes of bytecode out",
        chunks.len() + 1
    );
    assert!(source_bytes * 2 < MAX_COMPILE_FRAME_BYTES, "{source_bytes}");
    assert!(
        bytecode_bytes * 2 < MAX_COMPILE_FRAME_BYTES,
        "{bytecode_bytes}"
    );
    assert!(chunks.len() < MAX_COMPILE_MODULES / 2);
}

/// What a failed name check leaves behind: bytes compiled as `agent`, refused as `chunks/x.mjs`.
#[tokio::test]
async fn failed_name_check_leaves_no_stray_module() {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HostTable::new()).unwrap();
    let res = AgentRuntime::load_bytecode(&rt, "chunks/x.mjs", tiny(), Trust::Bundled).await;
    assert!(matches!(res, Err(RuntimeError::Js(_))), "{res:?}");
    let probe = rt
        .load_module(
            "probe",
            "import { v } from 'agent'; export const ok = typeof v;".into(),
        )
        .await;
    assert!(
        probe.is_err(),
        "a stray `agent` module was registered: {probe:?}"
    );
    // The runtime stays usable: the right name loads, and then the import finds it.
    AgentRuntime::load_bytecode(&rt, AGENT_MODULE, tiny(), Trust::Bundled)
        .await
        .unwrap();
    assert_eq!(
        rt.call(AGENT_MODULE, "v", Message::json("[]"))
            .await
            .unwrap()
            .json,
        "7"
    );
    rt.shutdown().await;
}
