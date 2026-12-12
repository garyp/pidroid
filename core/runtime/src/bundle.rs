//! What the runtime knows of the agent bundle: the Pi Durable version it is built from, the
//! interface version and a digest. The bundle's code is not here: the core builds it from source
//! on the phone (Phase 7, `pidroid-core`'s `jsbuild`) and hands its bytecode to the runtime
//! ([`AgentRuntime::load_bytecode`](crate::runtime::AgentRuntime)).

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
