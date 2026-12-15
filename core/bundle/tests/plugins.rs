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

#[test]
fn alias_applies_only_to_its_importer() {
    let files = [
        (
            "src/entry.ts",
            "export { a } from \"./a.ts\";\nexport { b } from \"./b.ts\";\n",
        ),
        // Both import `heavy`; only the file under the alias's importer path gets the stand-in.
        (
            "src/a.ts",
            "import { heavy } from \"heavy\";\nexport const a = heavy;\n",
        ),
        (
            "node_modules/pkg/index.js",
            "import { heavy } from \"heavy\";\nexport const b = heavy;\n",
        ),
        (
            "src/b.ts",
            "export { b } from \"../node_modules/pkg/index.js\";\n",
        ),
        (
            "node_modules/heavy/index.js",
            "export const heavy = \"the real heavy\";\n",
        ),
        (
            "node_modules/heavy/package.json",
            "{\"name\":\"heavy\",\"main\":\"index.js\"}",
        ),
        ("src/stub.ts", "export const heavy = \"the stand-in\";\n"),
    ];
    let tree = fixture(
        &files,
        json!({ "aliases": [{ "importer": "node_modules/pkg/", "specifier": "heavy", "to": "src/stub.ts" }] }),
    );
    let out = all_output(&build_agent(&tree).expect("builds"));
    assert!(out.contains("the stand-in"), "{out}");
    assert!(out.contains("the real heavy"), "{out}");

    // A relative specifier is matched as written, and a config entry missing a field is refused.
    let bad = fixture(
        &files,
        json!({ "aliases": [{ "importer": "node_modules/pkg/" }] }),
    );
    let e = err_text(build_agent(&bad).expect_err("must fail"));
    assert!(e.contains("`specifier`"), "{e}");
}

#[test]
fn patch_gives_a_module_its_own_global() {
    let tree = fixture(
        &[
            (
                "src/entry.ts",
                "export { fromEsm } from \"./esm.js\";\nexport { fromCjs } from \"./cjs.cjs\";\nexport const plain = typeof fetch;\n",
            ),
            ("src/esm.js", "export const fromEsm = () => fetch(\"x\");\n"),
            (
                "src/cjs.cjs",
                "exports.fromCjs = function () { return fetch(\"y\"); };\n",
            ),
            (
                "src/my-fetch.ts",
                "export const fetch = (url: string) => `patched ${url}`;\n",
            ),
        ],
        json!({ "patches": [
            { "file": "src/esm.js", "name": "fetch", "from": "src/my-fetch.ts", "format": "esm" },
            { "file": "src/cjs.cjs", "name": "fetch", "from": "src/my-fetch.ts", "format": "cjs" },
        ] }),
    );
    let out = all_output(&build_agent(&tree).expect("builds"));
    assert!(out.contains("patched ${"), "the stand-in is bundled: {out}");
    // The ESM module's call is the stand-in's (renamed) binding. The CommonJS module's `fetch` is bound from the
    // stand-in's exports just above the function that calls it, so the call inside it is the stand-in too.
    assert!(out.contains("fetch$1(\"x\")"), "{out}");
    let bound = out.find("const { fetch } = (init_my_fetch(), __requireESM(my_fetch_exports));");
    let call = out.find("return fetch(\"y\")");
    assert!(
        matches!((bound, call), (Some(b), Some(c)) if b < c),
        "{out}"
    );
    // The entry's own `fetch` stays the global one.
    assert!(out.contains("typeof fetch"), "{out}");

    let bad = fixture(
        &[("src/entry.ts", "export const x = 1;\n")],
        json!({ "patches": [{ "file": "a", "name": "fetch", "from": "b", "format": "amd" }] }),
    );
    let e = err_text(build_agent(&bad).expect_err("must fail"));
    assert!(e.contains("esm"), "{e}");
}

const ALIAS_FILES: [(&str, &str); 4] = [
    (
        "src/entry.ts",
        "export { a } from \"../node_modules/pkg-evil/index.js\";\n",
    ),
    (
        "node_modules/pkg-evil/index.js",
        "import { heavy } from \"heavy\";\nexport const a = heavy;\n",
    ),
    (
        "node_modules/heavy/index.js",
        "export const heavy = \"the real heavy\";\n",
    ),
    ("src/stub.ts", "export const heavy = \"the stand-in\";\n"),
];

#[test]
fn alias_importer_names_a_directory_or_a_file_not_a_prefix() {
    // `node_modules/pkg` must not reach into `node_modules/pkg-evil/`; the entry then also matched nothing.
    let tree = fixture(
        &ALIAS_FILES,
        json!({ "aliases": [{ "importer": "node_modules/pkg", "specifier": "heavy", "to": "src/stub.ts" }] }),
    );
    let e = err_text(build_agent(&tree).expect_err("the alias matched nothing"));
    assert!(e.contains("matched nothing") && e.contains("heavy"), "{e}");

    // The directory form applies, the file form applies to exactly that file.
    for importer in ["node_modules/pkg-evil/", "node_modules/pkg-evil/index.js"] {
        let tree = fixture(
            &ALIAS_FILES,
            json!({ "aliases": [{ "importer": importer, "specifier": "heavy", "to": "src/stub.ts" }] }),
        );
        let out = all_output(&build_agent(&tree).expect("builds"));
        assert!(
            out.contains("the stand-in") && !out.contains("the real heavy"),
            "{importer}: {out}"
        );
    }
}

#[test]
fn unused_alias_and_patch_entries_fail_the_full_build() {
    let tree = fixture(
        &[
            ("src/entry.ts", "export const x = 1;\n"),
            ("src/stub.ts", "export const fetch = 1;\n"),
        ],
        json!({ "aliases": [{ "importer": "node_modules/gone/", "specifier": "x", "to": "src/stub.ts" }] }),
    );
    let e = err_text(build_agent(&tree).expect_err("unused alias"));
    assert!(
        e.contains("matched nothing") && e.contains("node_modules/gone/"),
        "{e}"
    );

    let tree = fixture(
        &[
            ("src/entry.ts", "export const x = 1;\n"),
            ("src/stub.ts", "export const fetch = 1;\n"),
        ],
        json!({ "patches": [{ "file": "node_modules/gone/index.js", "name": "fetch", "from": "src/stub.ts", "format": "esm" }] }),
    );
    let e = err_text(build_agent(&tree).expect_err("unused patch"));
    assert!(
        e.contains("matched nothing") && e.contains("node_modules/gone/index.js"),
        "{e}"
    );
}

#[test]
fn patch_name_must_be_an_identifier() {
    for name in ["fetch(); evil", "a-b", "", "1x"] {
        let tree = fixture(
            &[("src/entry.ts", "export const x = 1;\n")],
            json!({ "patches": [{ "file": "a.js", "name": name, "from": "b.ts", "format": "esm" }] }),
        );
        let e = err_text(build_agent(&tree).expect_err("must fail"));
        assert!(e.contains("identifier"), "{name:?}: {e}");
    }
}
