//! The agent bundle (spec C24): `runtime-js/dist/agent/`, embedded by `build.rs`, and the Pi
//! Durable version it is built from. Only the versions ([`DURABLE_VERSION`], [`INTERFACE_VERSION`]), the bundle's digest
//! ([`BUNDLE_SHA256`]) and the chunks' names ([`BUNDLE_CHUNK_NAMES`]) build without the `engine` feature; the bundle's bytes (and, for test
//! hooks, its source) come with the engine that runs them.

/// The version of `@earendil-works/pi-durable` installed in `runtime-js` (the pin in
/// `runtime-js/package.json`), read by `build.rs`.
pub const DURABLE_VERSION: &str = env!("PIDROID_DURABLE_VERSION");

/// The interface between this core and PiDroid's JavaScript: the host-function list and the
/// wire types ([`crate::wire`]). The JS side has the same number (`runtime-js/src/interface-version.ts`,
/// exported by the entry as `interfaceVersion()`). A runtime child's `Start` answer carries it
/// and the core refuses a child that differs; the core refuses JavaScript whose number differs
/// (this is what refuses an edited overlay). Bump both when `core/pidroid-core/tests/interface_pin.rs`
/// fails, then update `interface.pin`.
pub const INTERFACE_VERSION: u32 = 2;

/// Lowercase hex SHA-256 over the agent bundle's files (`build.rs` `embed_bundle_digest`), in
/// every build. No longer compared (the interface version replaced the check); goes with the
/// digest embed in a later task.
pub const BUNDLE_SHA256: &str = env!("PIDROID_BUNDLE_SHA256");

/// The most bytes of the Durable version a `Start` answer may carry
/// ([`crate::wire::RuntimeChild::Started`]).
pub const MAX_DURABLE_VERSION_BYTES: usize = 64;

/// The agent bundle's entry as QuickJS bytecode, compiled by `build.rs` with `strip_source` (no
/// function source text inside). Every agent boots from it; its chunks ([`BUNDLE_CHUNKS`]) load
/// through [`AgentChunks`](crate::runtime::AgentChunks) when it imports them (spec C24).
#[cfg(feature = "engine")]
pub const BUNDLE_BYTECODE: &[u8] = include_bytes!(env!("PIDROID_AGENT_BYTECODE"));

// `BUNDLE_CHUNKS` and (test hooks) `BUNDLE_CHUNK_SOURCES`, written by `build.rs`.
#[cfg(feature = "engine")]
include!(concat!(env!("OUT_DIR"), "/agent_chunks.rs"));

// `BUNDLE_CHUNK_NAMES`, written by `build.rs` in every build.
include!(concat!(env!("OUT_DIR"), "/agent_chunk_names.rs"));

/// The bytes the core hands [`AgentRuntime::load_bytecode`](crate::runtime::AgentRuntime) for the
/// bundle's entry: [`BUNDLE_BYTECODE`] with the engine. Without it this library holds none of
/// the bundle's bytes, and this is empty: only a runtime child, which loads its own embedded copy
/// by name ([`AgentRuntime::load_embedded_bytecode`](crate::runtime::AgentRuntime)), can boot the
/// agent until the core compiles the bytecode itself (Phase 7 Task 8).
#[cfg(feature = "engine")]
pub const ENTRY_BYTECODE: &[u8] = BUNDLE_BYTECODE;
#[cfg(not(feature = "engine"))]
pub const ENTRY_BYTECODE: &[u8] = &[];

/// Chunk `name`'s bytecode as [`ENTRY_BYTECODE`] gives the entry's: its embedded bytes with the
/// engine, empty without; `None` if `name` is no chunk of the manifest.
pub fn chunk_bytecode(name: &str) -> Option<&'static [u8]> {
    #[cfg(feature = "engine")]
    {
        BUNDLE_CHUNKS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, b)| *b)
    }
    #[cfg(not(feature = "engine"))]
    {
        BUNDLE_CHUNK_NAMES.contains(&name).then_some(&[][..])
    }
}

/// The embedded bytecode of module `name`: [`BUNDLE_BYTECODE`] as `agent`, a chunk under its
/// manifest name; `None` for any other name. Transitional (Phase 7 Task 8 removes the embedded
/// bytecode): what [`AgentRuntime::load_embedded_bytecode`](crate::runtime::AgentRuntime) loads.
#[cfg(feature = "engine")]
pub fn embedded_bytecode(name: &str) -> Option<&'static [u8]> {
    if name == crate::runtime::AGENT_MODULE {
        return Some(BUNDLE_BYTECODE);
    }
    chunk_bytecode(name)
}

/// The agent bundle entry's source, from the checked copy `build.rs` writes to `OUT_DIR`. Embedded
/// only in test-hooks builds (pidroid-core's `AgentConfig::debug_boot_from_source`), with its
/// chunks' ([`BUNDLE_CHUNK_SOURCES`]); the shipped build has no JS source.
#[cfg(feature = "test-hooks")]
pub const BUNDLE: &str = include_str!(env!("PIDROID_AGENT_BUNDLE"));
