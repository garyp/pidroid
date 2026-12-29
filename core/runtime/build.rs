use std::path::Path;

fn main() {
    // Pi Durable's version only. The agent bundle's code is built from source on the phone
    // (`pidroid-core::jsbuild`) and never embedded here, and the interface version is a
    // plain constant (`bundle::INTERFACE_VERSION`).
    embed_durable_version();
    #[cfg(feature = "engine")]
    compile_trusted_bundle();
}

/// Bytes of generated code the `trusted-filler` feature adds to the trusted bundle's source, so
/// the loaded process costs about what a real trusted side would (`PIDROID_TRUSTED_FILLER_BYTES`
/// overrides it).
#[cfg(feature = "engine")]
const TRUSTED_FILLER_BYTES: usize = 1_000_000;

/// Functions shaped like small policy code, exported in one table so every one stays loaded.
#[cfg(feature = "engine")]
fn filler(bytes: usize) -> String {
    let mut out = String::new();
    let mut n = 0;
    while out.len() < bytes {
        out.push_str(&format!(
            "function rule{n}(request) {{\n  const name = String(request.name ?? \"item-{n}\");\n  \
             const parts = name.split(\"/\").filter((part) => part.length > {m});\n  \
             if (request.kind === \"kind-{n}\" && parts.length > 0) {{\n    \
             return {{ allow: false, reason: `rule {n} refused ${{parts.join(\", \")}}` }};\n  }}\n  \
             return {{ allow: true, count: parts.length + {n}, tags: [\"a{n}\", \"b{n}\"] }};\n}}\n",
            m = n % 7,
        ));
        n += 1;
    }
    out.push_str("export const rules = [");
    for i in 0..n {
        out.push_str(&format!("rule{i},"));
    }
    out.push_str("];\n");
    out
}

/// Compiles `runtime-js/trusted/index.js` (outside `src`, so it is not part of the JavaScript
/// PiDroid ships as editable source) and the filler to stripped bytecode in `OUT_DIR`
/// (`trusted_child` embeds it). QuickJS bytecode from a little-endian host loads on the phone.
#[cfg(feature = "engine")]
fn compile_trusted_bundle() {
    use rquickjs::{Context, Module, Runtime, WriteOptions, WriteOptionsEndianness};

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/trusted/index.js");
    println!("cargo:rerun-if-changed={}", path.display());
    println!("cargo:rerun-if-env-changed=PIDROID_TRUSTED_FILLER_BYTES");
    let bytes = match std::env::var("PIDROID_TRUSTED_FILLER_BYTES") {
        _ if std::env::var_os("CARGO_FEATURE_TRUSTED_FILLER").is_none() => 0,
        Ok(v) => v
            .parse()
            .expect("PIDROID_TRUSTED_FILLER_BYTES is not a number"),
        Err(_) => TRUSTED_FILLER_BYTES,
    };
    let mut source =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    source.push_str(&filler(bytes));
    let rt = Runtime::new().expect("QuickJS runtime");
    let ctx = Context::full(&rt).expect("QuickJS context");
    let code = ctx.with(|ctx| {
        Module::declare(ctx.clone(), "trusted", source)
            .and_then(|m| {
                m.write(WriteOptions {
                    endianness: WriteOptionsEndianness::Little,
                    strip_source: true,
                    strip_debug: false,
                    ..Default::default()
                })
            })
            .unwrap_or_else(|e| panic!("compiling the trusted bundle: {e}: {:?}", ctx.catch()))
    });
    let out = std::env::var_os("OUT_DIR").expect("OUT_DIR");
    std::fs::write(Path::new(&out).join("trusted.qbc"), code).expect("writing trusted.qbc");
}

/// Sets `PIDROID_DURABLE_VERSION` (`bundle::DURABLE_VERSION`) to the version of the Pi Durable
/// package installed in `runtime-js/node_modules`, which the agent bundle is built from.
fn embed_durable_version() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime-js/node_modules/@earendil-works/pi-durable/package.json");
    println!("cargo:rerun-if-changed={}", path.display());
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}: run `npm ci` in runtime-js first", path.display()));
    let package: serde_json::Value = serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("{}: {e}: run `npm ci` in runtime-js again", path.display()));
    let version = package["version"]
        .as_str()
        .unwrap_or_else(|| panic!("{}: no version", path.display()));
    println!("cargo:rustc-env=PIDROID_DURABLE_VERSION={version}");
}
