//! What the runtime knows of the agent bundle: the Pi Durable version it is built from and the
//! interface version. The bundle's code is not here: the core builds it from source
//! on the phone (`pidroid-core`'s `jsbuild`) and hands its bytecode to the runtime
//! ([`AgentRuntime::load_bytecode`](crate::runtime::AgentRuntime)).

/// The version of `@earendil-works/pi-durable` installed in `runtime-js` (the pin in
/// `runtime-js/package.json`), read by `build.rs`.
pub const DURABLE_VERSION: &str = env!("PIDROID_DURABLE_VERSION");

/// The interface between this core and PiDroid's JavaScript: the host-function list and the
/// wire types ([`crate::wire`]). The JS side has the same number (`runtime-js/src/interface-version.ts`,
/// exported by the entry as `interfaceVersion()`). A runtime child's `Start` answer carries it
/// and the core refuses a child that differs; the core refuses JavaScript whose number differs
/// (a user's edit that changes it, say). Bump both when `core/pidroid-core/tests/interface_pin.rs`
/// fails, then update `interface.pin`. A host function whose arguments or reply change incompatibly gets a new name, and
/// the old one is listed in `pidroid-core`'s `RETIRED_HOST_FUNCTIONS`: an update carries the user's edits over unless
/// they name a retired function or fail their check.
pub const INTERFACE_VERSION: u32 = 10;

/// The most bytes of the Durable version a `Start` answer may carry
/// ([`crate::wire::RuntimeChild::Started`]).
pub const MAX_DURABLE_VERSION_BYTES: usize = 64;
