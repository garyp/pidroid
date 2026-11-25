use std::path::Path;

fn main() {
    let bundle = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/dist/agent.mjs");
    println!("cargo:rerun-if-changed={}", bundle.display());
    if !bundle.exists() {
        panic!("{} is missing: run `npm run build` in runtime-js first", bundle.display());
    }
}
