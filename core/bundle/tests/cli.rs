//! `pidroid-bundle node --agent --source`: a stdin-style entry built as the agent is, in one file, by the CLI
//! (runtime-js/build.mjs uses it for the conformance bundle and the tests use it to bundle pieces of the agent).

mod common;

use common::{fixture, SURFACE};
use pidroid_bundle::{build_agent_module, BuildError};
use serde_json::json;

fn tree() -> pidroid_bundle::Tree {
    fixture(
        &[
            (
                "src/builtins/a/index.ts",
                "import { ext } from \"pidroid:surface\";\nimport { sep } from \"node:path\";\nexport const a = ext;\nexport const s = sep;\n",
            ),
            ("src/pidroid/surface.ts", SURFACE),
            ("src/node-shims/path.ts", "export const sep = \"shimmed\";\n"),
        ],
        json!({ "shims": { "node:path": "src/node-shims/path.ts" } }),
    )
}

#[test]
fn agent_module_is_one_file_with_shims_and_pidroid_modules() {
    let js = build_agent_module(&tree(), "entry.ts", false, true);
    // No entry yet: a clean error naming it.
    match js.expect_err("no entry") {
        BuildError::Missing { path, .. } => assert_eq!(path, "entry.ts"),
        other => panic!("{other:?}"),
    }
    let mut tree = tree();
    tree.files.insert(
        "entry.ts".into(),
        b"export { a, s } from \"./src/builtins/a/index.ts\";\n".to_vec(),
    );
    let js = String::from_utf8(build_agent_module(&tree, "entry.ts", false, true).expect("builds"))
        .unwrap();
    assert!(
        js.contains("bind(\"a\")"),
        "the instance of extension a: {js}"
    );
    assert!(js.contains("shimmed"), "the node:path shim is used: {js}");
    assert!(
        !js.contains("from \"node:path\""),
        "no Node import left: {js}"
    );
}

#[test]
fn cli_source_places_the_entry_text_at_the_tree_path() {
    let dir = std::env::temp_dir().join(format!("pidroid-bundle-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let tree = tree();
    for (path, bytes) in &tree.files {
        let p = dir.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    std::fs::write(
        dir.join("entry.txt"),
        "export { a, s } from \"./src/builtins/a/index.ts\";\n",
    )
    .unwrap();
    let out = dir.join("out.mjs");
    let run = |extra: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_pidroid-bundle"))
            .arg("node")
            .arg(&dir)
            .arg("entry.ts")
            .arg(&out)
            .args(extra)
            .output()
            .unwrap()
    };
    let r = run(&[
        "--agent",
        "--source",
        dir.join("entry.txt").to_str().unwrap(),
    ]);
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let js = std::fs::read_to_string(&out).unwrap();
    assert!(js.contains("shimmed") && js.contains("bind(\"a\")"), "{js}");
    // Without `--source` there is no entry.ts in the tree: an error naming it, exit code 1.
    let r = run(&["--agent"]);
    assert!(!r.status.success());
    assert!(
        String::from_utf8_lossy(&r.stderr).contains("entry.ts"),
        "{}",
        String::from_utf8_lossy(&r.stderr)
    );
    // `--public` and `--agent` together are refused.
    let r = run(&["--agent", "--public"]);
    assert!(String::from_utf8_lossy(&r.stderr).contains("usage:"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn node_external_leaves_node_imports_in_the_output() {
    let mut tree = tree();
    tree.files.insert(
        "entry.ts".into(),
        b"import { createRequire } from \"node:module\";\nexport const r = createRequire;\n"
            .to_vec(),
    );
    // Without the option a Node built-in the shims do not cover is not in the app: an error naming it.
    let e = build_agent_module(&tree, "entry.ts", false, true).expect_err("must fail");
    assert!(e.to_string().contains("node:module"), "{e}");
    let js = String::from_utf8(build_agent_module(&tree, "entry.ts", true, true).expect("builds"))
        .unwrap();
    assert!(js.contains("from \"node:module\""), "{js}");
}

#[test]
fn checks_catch_the_prelude_unless_skipped() {
    let mut tree = fixture(
        &[(
            "src/p.ts",
            "console.log(\"(function (bridge, x\");\nexport const p = 1;\n",
        )],
        json!({}),
    );
    tree.files.insert(
        "entry.ts".into(),
        b"export { p } from \"./src/p.ts\";\n".to_vec(),
    );
    let e = build_agent_module(&tree, "entry.ts", false, true)
        .expect_err("the prelude is in the output");
    assert!(matches!(e, BuildError::Prelude(_)), "{e:?}");
    build_agent_module(&tree, "entry.ts", false, false).expect("unchecked builds");
}
