//! The agent bundle (spec C24): `runtime-js/dist/agent/`, embedded by `build.rs`, and the Pi
//! Durable version it is built from. Only the version builds without the `engine` feature; the
//! bundle's bytes (and, for test hooks, its source) come with the engine that runs them.

/// The version of `@earendil-works/pi-durable` installed in `runtime-js` (the pin in
/// `runtime-js/package.json`), read by `build.rs`.
pub const DURABLE_VERSION: &str = env!("PIDROID_DURABLE_VERSION");

/// The agent bundle's entry as QuickJS bytecode, compiled by `build.rs` with `strip_source` (no
/// function source text inside). Every agent boots from it; its chunks ([`BUNDLE_CHUNKS`]) load
/// through [`AgentChunks`](crate::runtime::AgentChunks) when it imports them (spec C24).
#[cfg(feature = "engine")]
pub const BUNDLE_BYTECODE: &[u8] = include_bytes!(env!("PIDROID_AGENT_BYTECODE"));

// `BUNDLE_CHUNKS` and (test hooks) `BUNDLE_CHUNK_SOURCES`, written by `build.rs`.
#[cfg(feature = "engine")]
include!(concat!(env!("OUT_DIR"), "/agent_chunks.rs"));

/// The agent bundle entry's source, from the checked copy `build.rs` writes to `OUT_DIR`. Embedded
/// only in test-hooks builds (pidroid-core's `AgentConfig::debug_boot_from_source`), with its
/// chunks' ([`BUNDLE_CHUNK_SOURCES`]); the shipped build has no JS source.
#[cfg(feature = "test-hooks")]
pub const BUNDLE: &str = include_str!(env!("PIDROID_AGENT_BUNDLE"));
