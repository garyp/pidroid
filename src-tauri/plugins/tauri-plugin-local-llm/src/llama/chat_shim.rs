//! Rust side of the `common_chat_*` C++ shim.
//!
//! Task 5 declares exactly one entry point — the linkage canary. Task 6 grows
//! this module into the real marshalling layer (`CString`/`CStr`, serde types
//! for the inputs/result/msg/diff JSON, an RAII handle for `common_chat_templates`).
//! The C surface it will grow into is written out in `shim/chat_shim.h`.

use std::os::raw::c_int;
use std::sync::OnceLock;

use super::Error;

extern "C" {
    /// See `shim/chat_shim.h`. Returns 2 on success, negative on failure.
    fn pidroid_chat_smoke() -> c_int;
}

/// Runs the shim's render-with-tools -> parse round trip once per process.
///
/// # Why this is called from a real code path, not just a test
///
/// `libpidroid_lib.so` is a **cdylib**, and rustc passes no `-Wl,--no-undefined`
/// for cdylibs. If nothing in this crate referenced `llama_cpp_2`, rustc would
/// drop the `llama-cpp-2`/`llama-cpp-sys-2` rlibs from the cdylib link line and
/// with them the `cargo:rustc-link-lib=static=llama-common` flag the sys build
/// script emits — the link would succeed **silently** with every `common_chat_*`
/// symbol undefined, and the failure would surface only as a `dlopen` error on
/// device, at model-load time, far from its cause. The Task 4 spike produced
/// exactly that: a 487 KB `.so` with four undefined symbols and exit status 0,
/// where the correct build is 4.88 MB with zero.
///
/// Two defences, both required (decision doc §7, trap T5-A):
///
/// 1. `scripts/check-llama-shim-symbols.sh` asserts the built `.so` has zero
///    undefined `common_chat_*`. It runs automatically after every
///    `npm run test:android:build` / `npm run build:apk` via the npm `post*`
///    hooks, which is also how CI's `apk-build` job picks it up.
/// 2. This function, called from `LlamaCppEngine::load`, is the runtime half:
///    it makes the reference real (so the archive member is genuinely linked,
///    and the symbol check above is not vacuous) and turns a broken link into a
///    clear "chat shim self-check" error at load time rather than a mystery
///    crash later.
///
/// Cost is one chatml render, paid once per process and memoised below.
pub(crate) fn verify_linkage() -> Result<(), Error> {
    static RESULT: OnceLock<Result<(), String>> = OnceLock::new();

    RESULT
        .get_or_init(|| {
            // SAFETY: no arguments, no pointers; the C++ side catches every
            // exception and returns a code, so nothing unwinds across the
            // boundary.
            let rc = unsafe { pidroid_chat_smoke() };
            if rc == 2 {
                Ok(())
            } else {
                Err(format!(
                    "pidroid_chat_smoke returned {rc} (expected 2). The common_chat_* shim is \
                     linked but not working; see shim/chat_shim.cpp"
                ))
            }
        })
        .clone()
        .map_err(|message| Error::Llama { op: "chat shim self-check", message })
}

#[cfg(test)]
mod tests {
    use super::verify_linkage;

    /// The host half of trap T5-A: proves the shim compiled, linked, and that
    /// `common_chat_templates_init` -> `templates_apply` (with a tool) ->
    /// `common_chat_parse` actually run. The Android half is
    /// `scripts/check-llama-shim-symbols.sh`.
    #[test]
    fn chat_shim_links_and_round_trips() {
        verify_linkage().expect("the common_chat_* shim must link and run");
    }
}
