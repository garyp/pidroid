//! Plugin build script: Tauri's command permissions, plus the C++ `common_chat_*`
//! shim we own.
//!
//! The shim exists because `llama-cpp-2` deleted its OpenAI-compat tool-calling
//! FFI in 0.1.153 and upstream declined to restore it (PR #1048, closed
//! unmerged). `shim/chat_shim.cpp` compiles against llama.cpp's own
//! `common/chat.h` and links `common_chat_*` out of `libllama-common.a`, which
//! `llama-cpp-sys-2`'s default `common` feature still builds. See
//! `docs/superpowers/decisions/2026-08-01-llama-cpp-version-choice.md`.

use std::path::{Path, PathBuf};

const COMMANDS: &[&str] = &[
    "load_model", "generate", "cancel_generation", "unload_model", "status", "get_device_soc",
];

/// The vendored-source directory name, and therefore the `=` pin in Cargo.toml
/// spelled a second time. Deliberately version-literal: if anyone relaxes either
/// pin, this build script fails loudly with the message below instead of
/// silently compiling the shim against headers from a different llama.cpp.
const LLAMA_SYS_CRATE_DIR: &str = "llama-cpp-sys-2-0.1.153";

/// Escape hatch for vendored / offline registries, where the crate source does
/// not live under `$CARGO_HOME/registry/src`. Point it at the *extracted crate
/// root* (the directory containing `llama.cpp/`).
const SRC_OVERRIDE_ENV: &str = "PIDROID_LLAMA_CPP_SYS_SRC";

/// Target OSes whose dependency table in Cargo.toml carries `llama-cpp-2`.
/// Must stay in sync with the `cfg(any(...))` there — everywhere we ship.
const LLAMA_TARGET_OS: &[&str] = &["android", "linux", "macos", "windows"];

fn main() {
    tauri_plugin::Builder::new(COMMANDS).android_path("android").build();

    // `CARGO_CFG_TARGET_OS` is the *target*, which is what decides whether the
    // llama.cpp crates are in the graph at all. A `#[cfg]` here would ask about
    // the host, which is the wrong question.
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();

    // One cfg for the whole crate instead of repeating the four-way `cfg(any(…))`
    // from Cargo.toml at every `mod`/`match` arm — and, more importantly, one
    // place where it can go out of sync, guarded by LLAMA_TARGET_OS above.
    println!("cargo::rustc-check-cfg=cfg(llama_cpp)");
    if !LLAMA_TARGET_OS.contains(&target_os.as_str()) {
        println!(
            "cargo:warning=target_os={target_os} is outside the llama.cpp dependency table; \
             skipping the chat shim"
        );
        return;
    }
    println!("cargo:rustc-cfg=llama_cpp");

    compile_chat_shim(&llama_cpp_src_root().join("llama.cpp"));
}

/// Mirrors the include set `llama-cpp-sys-2/build.rs:571-583` uses for its own
/// `wrapper_common.cpp`, because the shim includes the same headers.
fn compile_chat_shim(llama_cpp: &Path) {
    let chat_h = llama_cpp.join("common/chat.h");
    assert!(
        chat_h.is_file(),
        "expected {} to exist — the located llama.cpp tree does not look like a \
         {LLAMA_SYS_CRATE_DIR} checkout",
        chat_h.display(),
    );

    println!("cargo:rerun-if-changed=shim/chat_shim.cpp");
    println!("cargo:rerun-if-changed=shim/chat_shim.h");
    println!("cargo:rerun-if-env-changed={SRC_OVERRIDE_ENV}");

    cc::Build::new()
        .cpp(true)
        .file("shim/chat_shim.cpp")
        .include("shim")
        .include(llama_cpp)
        .include(llama_cpp.join("common"))
        .include(llama_cpp.join("include"))
        .include(llama_cpp.join("ggml/include"))
        // nlohmann/json, which common/chat.h includes.
        .include(llama_cpp.join("vendor"))
        .flag_if_supported("-std=c++17")
        // The shim links into a cdylib; every translation unit in it must be PIC.
        .pic(true)
        .compile("pidroid_chat_shim");
}

/// `llama-cpp-sys-2` declares `links = "llama"` but emits **no** include path:
/// the only variable it sets is `DEP_LLAMA_ROOT` (its `OUT_DIR`), whose
/// `include/` holds `ggml*.h`, `gguf.h`, `llama.h` and `llama-cpp.h` — and
/// nothing from `common/`. `find $DEP_LLAMA_ROOT -name chat.h` comes back empty.
/// So the vendored tree has to be located by hand, in the registry.
///
/// See trap T5-B in the decision doc.
fn llama_cpp_src_root() -> PathBuf {
    if let Some(override_path) = std::env::var_os(SRC_OVERRIDE_ENV) {
        let path = PathBuf::from(override_path);
        assert!(
            path.is_dir(),
            "{SRC_OVERRIDE_ENV} points at {} which is not a directory",
            path.display(),
        );
        return path;
    }

    let registry_src = cargo_home().join("registry/src");
    let mut found: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&registry_src) {
        for entry in entries.flatten() {
            let candidate = entry.path().join(LLAMA_SYS_CRATE_DIR);
            if candidate.is_dir() {
                found.push(candidate);
            }
        }
    }

    // Both failure arms abort the build rather than falling back to something
    // plausible: a wrong header set here surfaces as an inscrutable C++ compile
    // error, or worse, as an ABI mismatch that only shows up at runtime.
    match found.len() {
        1 => found.pop().expect("length checked"),
        0 => panic!(
            "could not find {LLAMA_SYS_CRATE_DIR} under {}.\n\
             The chat shim compiles against llama.cpp's vendored common/chat.h, which \
             llama-cpp-sys-2 does not export an include path for (it emits only \
             DEP_LLAMA_ROOT, its OUT_DIR).\n\
             If the crate source lives elsewhere (vendored or offline registry), set \
             {SRC_OVERRIDE_ENV} to the extracted crate root.\n\
             If llama-cpp-sys-2 was bumped off 0.1.153, update LLAMA_SYS_CRATE_DIR in \
             this build script AND both `=` pins in Cargo.toml together.",
            registry_src.display(),
        ),
        n => panic!(
            "found {n} copies of {LLAMA_SYS_CRATE_DIR} under {}: {found:?}.\n\
             Cannot tell which one cargo built; set {SRC_OVERRIDE_ENV} to disambiguate.",
            registry_src.display(),
        ),
    }
}

fn cargo_home() -> PathBuf {
    if let Some(home) = std::env::var_os("CARGO_HOME") {
        return PathBuf::from(home);
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .expect("neither CARGO_HOME nor HOME/USERPROFILE is set; cannot locate the cargo registry");
    PathBuf::from(home).join(".cargo")
}
