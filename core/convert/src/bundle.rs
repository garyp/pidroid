//! PiDroid's JS build on the phone: Rolldown runs here, in the converter's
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
//! **Limits** (measured; the numbers the constants and the callers' limits come from):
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
    init_threads();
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

/// Builds the build's threads, rayon's global pool (which Rolldown runs on) and the Tokio runtime
/// the build blocks on ([`pidroid_bundle::runtime`]), before the tree is read or built. Started
/// later, they would be created when the memory cap may be nearly spent (each thread that has
/// allocated holds an allocator arena of up to 64 MiB of address space): thread creation then
/// fails, and rayon panics
/// or the build reports an error, either of which reads as a fault in the input. Built here, the
/// threads' stacks are reserved while memory is free, so a build that exhausts the cap later is
/// stopped by the cap (the allocator aborts) as any other overrun is. Threads that cannot be
/// created are out of memory (or threads) in the same way, so that aborts too. A pool that already
/// exists (built by an earlier use in this process, as on the Android service, which calls
/// `bundle` many times) is fine: only an I/O error, the one kind that has a source, is a failure
/// to build.
fn init_threads() {
    static BUILT: std::sync::Once = std::sync::Once::new();
    BUILT.call_once(|| {
        if let Err(e) = rayon::ThreadPoolBuilder::new().build_global() {
            if std::error::Error::source(&e).is_some() {
                eprintln!("building the thread pool: {e}");
                std::process::abort();
            }
        }
        if let Err(e) = pidroid_bundle::runtime() {
            eprintln!("building the build runtime: {e}");
            std::process::abort();
        }
    });
}
