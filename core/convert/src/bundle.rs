//! PiDroid's JS build on the phone (Phase 7 Task 5): Rolldown runs here, in the converter's
//! isolated process (the desktop child, Android's `ConvertService`), and never in
//! `libpidroid_core.so`. The input is a tree's tar (`pidroid_bundle::Tree::to_tar`: the agent's
//! `src`, the `node_modules` closure and `build-config.json`); the output is
//! [`pidroid_convert_wire::encode_bundle`]'s: the build, or the build's error text, which an
//! agent that edited the tree reads.
//!
//! **Where Rolldown links.** `pidroid-bundle`'s `build` feature is enabled by this crate alone;
//! pidroid-core and `pidroid-convert-wire` use the crate without it. `scripts/release-check.sh`
//! greps the release `libpidroid_core.so` for Rolldown (it must hold none).
//!
//! **Limits** (Phase 7 spike, Task 1; the numbers the constants and the callers' limits come from):
//!
//! - the input is capped at [`MAX_INPUT_BYTES`], 64 MiB;
//! - the base tree's tar is about 10.9 MB raw (1,272 files) and the build's output about 7.6 MB;
//! - a cold build takes 0.81 to 0.94 s on the Android emulator (so [`BUNDLE_DEADLINE`], 30 s, which
//!   is three times the transpile op's 10 s, leaves room for a slow phone and a bind);
//! - the isolated process peaks at +228 MB of resident memory;
//! - on desktop, `RLIMIT_AS` of 768 MiB fails the build and 1 GiB passes with little room, so
//!   `Op::Bundle` gets 2 GiB (`pidroid-core`'s `BUNDLE_CHILD_MEMORY_BYTES`);
//! - on Android no extra cap is needed: the service process is already isolated, and its
//!   watchdog and the system's low-memory killer bound it.

use pidroid_bundle::{build_agent, Tree};
use pidroid_convert_wire::encode_bundle;

pub use pidroid_convert_wire::{BUNDLE_DEADLINE, BUNDLE_MAX_INPUT as MAX_INPUT_BYTES};

/// Builds the tree in `tar` and returns the wire output, or an error that is not a crash. A tree
/// that does not build, or output over `max_out` bytes, is a refusal on the wire, not an error.
pub fn bundle(tar: &[u8], max_out: usize) -> Result<Vec<u8>, String> {
    let built = Tree::from_tar(tar)
        // `build_agent` blocks on its own Tokio runtime, so it must never run inside one. This is
        // the converter's own thread (the desktop child's main thread, or the Android service's
        // converter thread): a plain thread, no runtime. Do not call `run` from async code.
        .and_then(|tree| build_agent(&tree))
        .map_err(|e| e.to_string());
    let mut wire = encode_bundle(&built);
    if wire.len() > max_out {
        wire = encode_bundle(&Err(format!(
            "the build's output is over {max_out} bytes ({} bytes)",
            wire.len()
        )));
    }
    Ok(wire)
}
