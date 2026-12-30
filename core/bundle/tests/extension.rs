//! [`build_extension`] over trees built here: the extension under `ext/`, its packages under `ext/node_modules/`.

use std::collections::BTreeMap;
use std::process::Command;

use pidroid_bundle::{build_extension, BuildError, BuildOutput, BuildRequest, Tree};
use serde_json::{json, Value};

fn config() -> Value {
    json!({
        "shims": {
            "node:fs": "src/node-shims/fs.ts", "fs": "src/node-shims/fs.ts",
            "node:crypto": "src/node-shims/crypto.ts", "crypto": "src/node-shims/crypto.ts",
            "node:path": "src/node-shims/path.ts", "path": "src/node-shims/path.ts",
            "pako": "src/pako-capped.ts"
        },
        "inject": ["src/node-shims/buffer-inject.ts"],
        "pidroidModules": {}, "publicBuiltins": [], "virtualSpecs": [], "banned": [], "required": [],
        "noSideEffects": [], "preludeMarker": "nothing", "browserBuilds": []
    })
}

/// The base's part of a tree, then `files` (paths under `ext/`).
fn tree(files: &[(&str, &str)]) -> Tree {
    let base = [
        ("build-config.json", config().to_string()),
        (
            "src/node-shims/buffer-inject.ts",
            "export { Buffer } from \"buffer\";\n".into(),
        ),
        (
            "src/node-shims/fs.ts",
            "export const readFileSync = () => \"shim of fs\";\nexport default { readFileSync };\n"
                .into(),
        ),
        (
            "src/node-shims/crypto.ts",
            "export const randomUUID = () => \"shim of crypto\";\nexport default { randomUUID };\n"
                .into(),
        ),
        (
            "src/node-shims/path.ts",
            "export const join = () => \"shim of path\";\nexport default { join };\n".into(),
        ),
        (
            "node_modules/buffer/package.json",
            r#"{"name":"buffer","main":"index.js"}"#.into(),
        ),
        (
            "node_modules/buffer/index.js",
            "export const Buffer = { from: () => \"base buffer\" };\n".into(),
        ),
    ];
    let mut all: BTreeMap<String, Vec<u8>> = base
        .into_iter()
        .map(|(p, s)| (p.to_string(), s.into_bytes()))
        .collect();
    for (path, text) in files {
        all.insert(format!("ext/{path}"), text.as_bytes().to_vec());
    }
    Tree { files: all }
}

const SCHEMA: &str = "@earendil-works/pi-schema";
const AI: &str = "@earendil-works/pi-ai";

fn request(entries: &[&str], test: Option<&str>) -> BuildRequest {
    let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect();
    BuildRequest {
        entries: entries.iter().map(|s| s.to_string()).collect(),
        test: test.map(str::to_string),
        shared: [
            (SCHEMA.to_string(), names(&["obj"])),
            (AI.to_string(), names(&["complete"])),
            ("node:path".to_string(), names(&["join", "default"])),
        ]
        .into(),
    }
}

fn build(files: &[(&str, &str)]) -> Result<BuildOutput, BuildError> {
    build_extension(&tree(files), &request(&["index.ts"], None))
}

fn refusal(files: &[(&str, &str)]) -> String {
    build(files).expect_err("must fail").to_string()
}

fn text(out: &BuildOutput) -> String {
    std::iter::once(&out.entry_source)
        .chain(out.chunks.iter().map(|(_, c)| c))
        .map(|c| String::from_utf8_lossy(c))
        .collect()
}

/// Runs `script`, which imports the build's files from `./out/`, in Node with stubs of the shared packages.
fn node(out: &BuildOutput, script: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let write = |path: &str, data: &[u8]| {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
    };
    write(&format!("out/{}", out.entry), &out.entry_source);
    for (name, code) in &out.chunks {
        write(&format!("out/{name}"), code);
    }
    write(
        &format!("node_modules/{SCHEMA}/package.json"),
        br#"{"type":"module","exports":"./index.js"}"#,
    );
    write(
        &format!("node_modules/{SCHEMA}/index.js"),
        b"export const obj = () => \"the host's obj\";\n",
    );
    write("run.mjs", script.as_bytes());
    let run = Command::new("node")
        .arg("run.mjs")
        .current_dir(dir.path())
        .output()
        .expect("node runs");
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    String::from_utf8(run.stdout).unwrap().trim().to_string()
}

const MANIFEST: (&str, &str) = ("package.json", r#"{"name":"e"}"#);

#[test]
fn esm_and_commonjs_dependencies_bundle_and_share_the_hosts_package() {
    let out = build(&[
        MANIFEST,
        (
            "index.ts",
            "import { e } from \"esm\";\nimport c from \"cjs\";\nimport type { T } from \"unlisted\";\n\
             export const both: string[] = [e(), c.run()];\n",
        ),
        (
            "node_modules/esm/package.json",
            r#"{"name":"esm","module":"m.js"}"#,
        ),
        (
            "node_modules/esm/m.js",
            "import { obj } from \"@earendil-works/pi-schema\";\nexport const e = () => \"esm \" + obj();\n",
        ),
        (
            "node_modules/cjs/package.json",
            r#"{"name":"cjs","main":"c.js"}"#,
        ),
        (
            "node_modules/cjs/c.js",
            "const s = require(\"@earendil-works/pi-schema\");\nexports.run = () => \"cjs \" + s.obj();\n",
        ),
    ])
    .expect("builds");
    assert_eq!(out.entry, "e0.mjs");
    assert_eq!(
        node(
            &out,
            "import { both } from './out/e0.mjs'; console.log(both.join(';'));"
        ),
        "esm the host's obj;cjs the host's obj"
    );
}

#[test]
fn another_module_of_a_shared_package_is_refused() {
    let e = refusal(&[
        MANIFEST,
        ("index.ts", "import \"@earendil-works/pi-ai/other\";\n"),
    ]);
    assert!(e.contains("@earendil-works/pi-ai/other"), "{e}");
    assert!(
        e.contains("only these of its modules can be imported: @earendil-works/pi-ai"),
        "{e}"
    );
}

#[test]
fn only_the_extensions_own_code_imports_pidroid_modules() {
    let out = build(&[
        MANIFEST,
        ("index.ts", "export { ui } from \"pidroid:ui\";\n"),
    ])
    .expect("builds");
    assert!(text(&out).contains("\"pidroid:ui\""), "{}", text(&out));

    let e = refusal(&[
        MANIFEST,
        ("index.ts", "import \"a\";\n"),
        (
            "node_modules/a/package.json",
            r#"{"name":"a","main":"a.js"}"#,
        ),
        ("node_modules/a/a.js", "import \"pidroid:ui\";\n"),
    ]);
    assert!(e.contains("the package a imports pidroid:ui"), "{e}");
}

#[test]
fn entries_and_a_test_share_one_chunk() {
    let tree = tree(&[
        MANIFEST,
        (
            "index.ts",
            "import { n } from \"a\";\nexport const x = n;\n",
        ),
        ("b.ts", "import { n } from \"a\";\nexport const y = n;\n"),
        (
            "index.test.ts",
            "import { n } from \"a\";\nexport const z = n;\n",
        ),
        (
            "node_modules/a/package.json",
            r#"{"name":"a","module":"a.js"}"#,
        ),
        (
            "node_modules/a/a.js",
            "export const n = \"the one copy\";\n",
        ),
    ]);
    let out = build_extension(
        &tree,
        &request(&["index.ts", "./b.ts"], Some("index.test.ts")),
    )
    .expect("builds");
    let names: Vec<&str> = out.chunks.iter().map(|(n, _)| n.as_str()).collect();
    assert!(
        names.contains(&"e1.mjs") && names.contains(&"test.mjs"),
        "{names:?}"
    );
    assert!(names.iter().any(|n| n.starts_with("chunk-")), "{names:?}");
    assert_eq!(text(&out).matches("the one copy").count(), 1);
}

#[test]
fn two_versions_of_a_package_are_both_in() {
    let out = build(&[
        MANIFEST,
        (
            "index.ts",
            "import { v } from \"a\";\nimport { w } from \"b\";\nexport const both = v + w;\n",
        ),
        (
            "node_modules/a/package.json",
            r#"{"name":"a","module":"a.js"}"#,
        ),
        ("node_modules/a/a.js", "export const v = \"first copy\";\n"),
        (
            "node_modules/b/package.json",
            r#"{"name":"b","module":"b.js"}"#,
        ),
        (
            "node_modules/b/b.js",
            "import { v } from \"a\";\nexport const w = v;\n",
        ),
        (
            "node_modules/b/node_modules/a/package.json",
            r#"{"name":"a","module":"a.js"}"#,
        ),
        (
            "node_modules/b/node_modules/a/a.js",
            "export const v = \"second copy\";\n",
        ),
    ])
    .expect("builds");
    assert!(text(&out).contains("first copy") && text(&out).contains("second copy"));
}

#[test]
fn a_packages_browser_field_is_honoured() {
    let out = build(&[
        MANIFEST,
        ("index.ts", "export { where } from \"a\";\n"),
        (
            "node_modules/a/package.json",
            r#"{"name":"a","module":"m.js","browser":{"./node.js":"./web.js","fs":false}}"#,
        ),
        (
            "node_modules/a/m.js",
            "import * as fs from \"fs\";\nimport { place } from \"./node.js\";\n\
             export const where = place + \" \" + Object.keys(fs).length;\n",
        ),
        (
            "node_modules/a/node.js",
            "export const place = \"in node\";\n",
        ),
        (
            "node_modules/a/web.js",
            "export const place = \"in a browser\";\n",
        ),
    ])
    .expect("builds");
    assert!(text(&out).contains("in a browser"), "{}", text(&out));
    assert!(!text(&out).contains("in node"), "{}", text(&out));
    assert!(!text(&out).contains("shim of fs"), "{}", text(&out));
}

#[test]
fn a_package_gets_the_shims_and_buffer_and_no_other_node_module() {
    let out = build(&[
        MANIFEST,
        ("index.ts", "export { read } from \"a\";\n"),
        (
            "node_modules/a/package.json",
            r#"{"name":"a","module":"m.js"}"#,
        ),
        (
            "node_modules/a/m.js",
            "import fs from \"node:fs\";\nimport { randomUUID } from \"crypto\";\n\
             export const read = () => [fs.readFileSync(), randomUUID(), Buffer.from(\"x\")];\n",
        ),
    ])
    .expect("builds");
    for part in ["shim of fs", "shim of crypto", "base buffer"] {
        assert!(text(&out).contains(part), "{part}: {}", text(&out));
    }

    let e = refusal(&[
        MANIFEST,
        ("index.ts", "import \"a\";\n"),
        (
            "node_modules/a/package.json",
            r#"{"name":"a","module":"m.js"}"#,
        ),
        ("node_modules/a/m.js", "import \"node:net\";\n"),
    ]);
    assert!(e.contains("the package a needs Node's node:net"), "{e}");
}

#[test]
fn the_extensions_own_code_has_node_path_alone() {
    let out = build(&[
        MANIFEST,
        (
            "index.ts",
            "import p from \"path\";\nimport { join } from \"node:path\";\nexport const j = [p, join];\n",
        ),
    ])
    .expect("builds");
    assert!(text(&out).contains("\"node:path\""), "{}", text(&out));
    assert!(!text(&out).contains("shim of path"), "{}", text(&out));
    for spec in ["fs", "node:fs"] {
        let e = refusal(&[MANIFEST, ("index.ts", &format!("import \"{spec}\";\n"))]);
        assert!(e.contains("may import only node:path"), "{e}");
    }
}

#[test]
fn a_missing_optional_package_throws_when_it_is_required() {
    let out = build(&[
        MANIFEST,
        ("index.ts", "import a from \"a\";\nexport const said = a;\n"),
        (
            "node_modules/a/package.json",
            r#"{"name":"a","main":"a.js"}"#,
        ),
        (
            "node_modules/a/a.js",
            "try { require(\"missing\"); module.exports = \"found\"; }\n\
             catch (e) { module.exports = e.message; }\n",
        ),
    ])
    .expect("builds");
    assert_eq!(
        node(
            &out,
            "import { said } from './out/e0.mjs'; console.log(said);"
        ),
        "Cannot find package \"missing\""
    );
}

#[test]
fn nothing_outside_the_extension_and_its_lock_is_bundled() {
    for (spec, says) in [
        // The base has it; the lock does not.
        ("buffer", "may import only node:path"),
        ("unlisted", "the extension's lock does not bring"),
        ("../src/node-shims/fs.ts", "outside the extension"),
        ("/pidroid/src/node-shims/fs.ts", "outside the extension"),
    ] {
        let e = refusal(&[MANIFEST, ("index.ts", &format!("import \"{spec}\";\n"))]);
        assert!(e.contains(says), "{spec}: {e}");
    }
    let e = refusal(&[
        MANIFEST,
        ("index.ts", "import \"a\";\n"),
        (
            "node_modules/a/package.json",
            r#"{"name":"a","module":"m.js"}"#,
        ),
        ("node_modules/a/m.js", "import \"unlisted\";\n"),
    ]);
    assert!(e.contains("the package a imports unlisted"), "{e}");

    // What resolving ends at counts, however the import is written.
    let shim = "../../../src/node-shims/fs.ts";
    for (index, manifest, module) in [
        (
            "import \"a/../../../src/node-shims/fs.ts\";\n",
            r#"{"name":"a","main":"m.js"}"#.to_string(),
            "",
        ),
        (
            "import \"a\";\n",
            format!(r#"{{"name":"a","main":"{shim}"}}"#),
            "",
        ),
        (
            "import \"a\";\n",
            format!(r#"{{"name":"a","main":"m.js","browser":{{"./m.js":"{shim}"}}}}"#),
            "",
        ),
        (
            "import \"a\";\n",
            format!(r#"{{"name":"a","main":"m.js","browser":{{"./n.js":"{shim}"}}}}"#),
            "import \"./n.js\";\n",
        ),
    ] {
        let e = refusal(&[
            MANIFEST,
            ("index.ts", index),
            ("node_modules/a/package.json", &manifest),
            ("node_modules/a/m.js", module),
            ("node_modules/a/n.js", ""),
        ]);
        assert!(
            e.contains("outside the extension"),
            "{index}{manifest}: {e}"
        );
    }
}

#[test]
fn an_entry_outside_the_extension_is_refused() {
    for entry in ["../src/node-shims/fs.ts", "gone.ts", "node_modules/a/a.js"] {
        let tree = tree(&[MANIFEST, ("node_modules/a/a.js", "")]);
        assert!(
            build_extension(&tree, &request(&[entry], None)).is_err(),
            "{entry}"
        );
    }
}
