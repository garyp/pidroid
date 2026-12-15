//! The plugins and checks over tiny in-memory trees.

mod common;

use common::{all_output, fixture, SURFACE};
use pidroid_bundle::{build_agent, BuildError};
use serde_json::json;

fn err_text(e: BuildError) -> String {
    e.to_string()
}

#[test]
fn pidroid_module_resolves_per_extension() {
    let tree = fixture(
        &[
            (
                "src/entry.ts",
                "export { a } from \"./builtins/a/index.ts\";\n",
            ),
            (
                "src/builtins/a/index.ts",
                "import { ext } from \"pidroid:surface\";\nexport const a = ext;\n",
            ),
            ("src/pidroid/surface.ts", SURFACE),
        ],
        json!({}),
    );
    let out = build_agent(&tree).expect("builds");
    assert_eq!(out.entry, "agent.mjs");
    assert!(
        all_output(&out).contains("bind(\"a\")"),
        "the instance of extension a: {}",
        all_output(&out)
    );

    // The same import from a file outside src/builtins/<ext>/ fails.
    let tree = fixture(
        &[
            ("src/entry.ts", "export { x } from \"./x.ts\";\n"),
            (
                "src/x.ts",
                "import { ext } from \"pidroid:surface\";\nexport const x = ext;\n",
            ),
            ("src/pidroid/surface.ts", SURFACE),
        ],
        json!({}),
    );
    let e = err_text(build_agent(&tree).expect_err("must fail"));
    assert!(e.contains("only a built-in extension"), "{e}");
    assert!(e.contains("src/x.ts"), "names the importer: {e}");
}

#[test]
fn unknown_pidroid_module_names_the_importer() {
    let tree = fixture(
        &[
            (
                "src/entry.ts",
                "export { a } from \"./builtins/a/index.ts\";\n",
            ),
            (
                "src/builtins/a/index.ts",
                "import { ext } from \"pidroid:nope\";\nexport const a = ext;\n",
            ),
        ],
        json!({}),
    );
    let e = err_text(build_agent(&tree).expect_err("must fail"));
    assert!(
        e.contains("unknown module pidroid:nope, imported from src/builtins/a/index.ts"),
        "{e}"
    );
}

const VM_JS: &str = "export function run() { return 1; }\nconsole.log(\"__vm_loaded (function (bridge, x) {})\");\n";
const CODEMODE: [(&str, &str); 3] = [
    ("node_modules/pi-codemode/package.json", "{\"name\":\"pi-codemode\",\"version\":\"1.0.0\",\"main\":\"dist/index.js\"}\n"),
    ("node_modules/pi-codemode/dist/index.js", "import { run } from \"./runtime/vm.js\";\nexport const kept = 1;\nexport const useRun = run;\n"),
    ("node_modules/pi-codemode/dist/runtime/vm.js", VM_JS),
];

fn codemode_tree(entry: &str, no_side_effects: serde_json::Value) -> pidroid_bundle::Tree {
    let mut files = vec![("src/entry.ts", entry)];
    files.extend(CODEMODE);
    fixture(&files, json!({ "noSideEffects": no_side_effects }))
}

#[test]
fn codemode_prelude_is_dropped() {
    let pattern = json!(["pi-codemode/dist/runtime/(vm|prelude-source).js"]);
    // No export of vm.js is used: the file, with its top-level side effect, disappears.
    let tree = codemode_tree(
        "import { kept } from \"pi-codemode\";\nexport const k = kept;\n",
        pattern.clone(),
    );
    let out = build_agent(&tree).expect("builds");
    assert!(
        !all_output(&out).contains("__vm_loaded"),
        "vm.js is dropped: {}",
        all_output(&out)
    );

    // Control: without the plugin's pattern the side effect keeps vm.js, and the prelude check fails.
    let tree = codemode_tree(
        "import { kept } from \"pi-codemode\";\nexport const k = kept;\n",
        json!([]),
    );
    let e = err_text(build_agent(&tree).expect_err("must fail"));
    assert!(e.contains("contains the codemode prelude"), "{e}");

    // A use of its export keeps it, and the build fails the prelude check.
    let tree = codemode_tree(
        "import { useRun } from \"pi-codemode\";\nexport const k = useRun;\n",
        pattern,
    );
    let e = build_agent(&tree).expect_err("must fail");
    assert!(matches!(e, BuildError::Prelude(_)), "{e:?}");
    assert!(
        e.to_string().contains("contains the codemode prelude"),
        "{e}"
    );
}

#[test]
fn banned_input_fails() {
    let files = [
        (
            "src/entry.ts",
            "import { o } from \"../node_modules/pi-mcp/dist/oauth/x.js\";\nexport const k = o;\n",
        ),
        (
            "node_modules/pi-mcp/dist/oauth/x.js",
            "export const o = 1;\nglobalThis.oauth = o;\n",
        ),
    ];
    let tree = fixture(&files, json!({ "banned": ["pi-mcp/dist/oauth/"] }));
    let e = build_agent(&tree).expect_err("must fail");
    assert!(matches!(e, BuildError::Banned(_)), "{e:?}");
    assert!(
        e.to_string().contains("holds pi-mcp's stdio or OAuth code"),
        "{e}"
    );
    assert!(
        e.to_string()
            .contains("node_modules/pi-mcp/dist/oauth/x.js"),
        "{e}"
    );

    // A missing required file.
    let tree = fixture(
        &[("src/entry.ts", "export const k = 1;\n")],
        json!({ "required": ["pi-mcp/dist/client.js"] }),
    );
    let e = err_text(build_agent(&tree).expect_err("must fail"));
    assert!(e.contains("lacks pi-mcp's client"), "{e}");
    assert!(e.contains("pi-mcp/dist/client.js"), "{e}");
}

#[test]
fn public_builtin_importing_outside_the_map_fails() {
    let entry = (
        "src/entry.ts",
        "export { w } from \"./builtins/web-fetch/index.ts\";\n",
    );
    let config = json!({ "publicBuiltins": ["web-fetch"] });
    let tree = fixture(
        &[
            entry,
            (
                "src/builtins/web-fetch/index.ts",
                "import fs from \"node:fs\";\nexport const w = fs;\n",
            ),
        ],
        config.clone(),
    );
    let e = build_agent(&tree).expect_err("must fail");
    assert!(matches!(e, BuildError::Banned(_)), "{e:?}");
    assert!(
        e.to_string().contains("web-fetch/index.ts imports node:fs"),
        "{e}"
    );
    assert!(e.to_string().contains("outside the import map"), "{e}");

    // Only the map (virtual specs, pidroid:*) and its own files are fine.
    let tree = fixture(
        &[
            entry,
            (
                "src/builtins/web-fetch/index.ts",
                "import { ext } from \"pidroid:surface\";\nimport { v } from \"@virtual/spec\";\nimport { h } from \"./helper.ts\";\nexport const w = [ext, v, h];\n",
            ),
            ("src/builtins/web-fetch/helper.ts", "export const h = 1;\n"),
            ("src/pidroid/surface.ts", SURFACE),
            ("node_modules/@virtual/spec/package.json", "{\"name\":\"@virtual/spec\",\"version\":\"1.0.0\",\"main\":\"index.js\"}\n"),
            ("node_modules/@virtual/spec/index.js", "export const v = 1;\n"),
        ],
        config,
    );
    build_agent(&tree).expect("an installed extension's imports are allowed");
}

#[test]
fn browser_builds_use_the_packages_browser_files() {
    let pkg = r#"{
        "name": "dual",
        "type": "module",
        "browser": { "./dist/index.js": "./dist/index.browser.js", "./dist/net.js": "./dist/net.browser.js" },
        "exports": { ".": { "browser": "./dist/index.browser.js", "import": "./dist/index.js" } }
    }"#;
    let files = [
        ("src/entry.ts", "export { kind } from \"dual\";\n"),
        ("node_modules/dual/package.json", pkg),
        (
            "node_modules/dual/dist/index.js",
            "export { net as kind } from \"./net.js\";\n",
        ),
        (
            "node_modules/dual/dist/index.browser.js",
            "export { net as kind } from \"./net.js\";\n",
        ),
        (
            "node_modules/dual/dist/net.js",
            "export const net = \"node build\";\n",
        ),
        (
            "node_modules/dual/dist/net.browser.js",
            "export const net = \"browser build\";\n",
        ),
    ];
    // Listed: the bare import takes the browser entry, and a relative import a file the browser map replaces.
    let out = build_agent(&fixture(&files, json!({ "browserBuilds": ["dual"] }))).expect("builds");
    let text = all_output(&out);
    assert!(text.contains("browser build"), "{text}");
    assert!(!text.contains("node build"), "{text}");
    assert!(out
        .inputs
        .iter()
        .any(|p| p == "node_modules/dual/dist/index.browser.js"));
    // Not listed: the package resolves as usual.
    let out = build_agent(&fixture(&files, json!({}))).expect("builds");
    assert!(all_output(&out).contains("node build"));
}
