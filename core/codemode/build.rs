use std::path::Path;

fn main() {
    // Only the VM evaluates the prelude; the wire module alone (pidroid-core's build) needs
    // nothing from runtime-js.
    if std::env::var_os("CARGO_FEATURE_VM").is_some() {
        embed_codemode_prelude();
    }
}

/// Copies `runtime-js/dist/codemode-prelude.js` (upstream pi-codemode's `PRELUDE_SOURCE`, written
/// by `runtime-js/build.mjs`) into `OUT_DIR`, as pidroid-core's `build.rs` copies the agent
/// bundle, and points `PIDROID_CODEMODE_PRELUDE` at the copy, which `vm` embeds. The text is
/// taken byte for byte (no newline is added or required); a file that is empty or does not start
/// like the prelude's function expression fails the build.
fn embed_codemode_prelude() {
    let prelude =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/dist/codemode-prelude.js");
    println!("cargo:rerun-if-changed={}", prelude.display());
    let text = std::fs::read_to_string(&prelude).unwrap_or_else(|e| {
        panic!(
            "{}: {e}: run `npm run build` in runtime-js first",
            prelude.display()
        )
    });
    if !text.starts_with("(function (bridge,") || !text.trim_end().ends_with(')') {
        panic!(
            "{} is not pi-codemode's prelude (or is truncated): run `npm run build` in runtime-js again",
            prelude.display()
        );
    }
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("codemode-prelude.js");
    std::fs::write(&out, &text).expect("copy codemode-prelude.js to OUT_DIR");
    println!("cargo:rustc-env=PIDROID_CODEMODE_PRELUDE={}", out.display());
}
