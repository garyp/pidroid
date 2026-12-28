//! The build over the real tree (`runtime-js`), the manifest shape and the error cases.

mod common;

use common::{all_output, fixture, real_tree, runtime_js, SURFACE};
use pidroid_bundle::{build_agent, build_node_module, derive_static, tree_hash, BuildError, Tree};
use regex::Regex;
use serde_json::json;

fn edit(tree: &mut Tree, path: &str, f: impl FnOnce(String) -> String) {
    let old = String::from_utf8(tree.files[path].clone()).unwrap();
    tree.files.insert(path.into(), f(old).into_bytes());
}

#[test]
fn base_builds_and_has_the_manifest_shape() {
    let Some(tree) = real_tree() else { return };
    let out = build_agent(&tree).expect("the real tree builds");
    assert_eq!(out.entry, "agent.mjs");
    let shape = Regex::new(r"^chunks/[\w-]+-[A-Za-z0-9]{8}\.mjs$").unwrap();
    for (name, _) in &out.chunks {
        assert!(shape.is_match(name), "chunk name {name}");
    }
    assert!(out.chunks.len() > 1, "{} chunks", out.chunks.len());
    assert!(
        !all_output(&out).contains("(function (bridge,"),
        "no output holds the codemode prelude"
    );
    assert!(all_output(&out).contains("export"), "an ES module");
    // Every input is a tree file, and they include package.json files, which a bundler's module list does not show.
    assert!(
        out.inputs.iter().all(|p| tree.files.contains_key(p)),
        "inputs are tree files"
    );
    assert!(out.inputs.iter().any(|p| p == "src/entry.ts"));
    assert!(out
        .inputs
        .iter()
        .any(|p| p.starts_with("node_modules/") && p.ends_with("/package.json")));
    assert!(out.inputs.windows(2).all(|w| w[0] < w[1]), "sorted");
}

#[test]
fn build_is_deterministic() {
    let Some(mut tree) = real_tree() else { return };
    let a = build_agent(&tree).expect("builds");
    let b = build_agent(&tree).expect("builds");
    assert_eq!(a, b, "two builds of one tree are byte-equal");
    let hash = tree_hash(&tree);
    edit(&mut tree, "src/entry.ts", |s| {
        s + "\nexport const __extra = 1;\n"
    });
    let c = build_agent(&tree).expect("builds");
    assert_ne!(c.entry_source, a.entry_source, "the entry changes");
    assert_ne!(tree_hash(&tree), hash, "the tree hash changes");
}

#[test]
fn missing_import_is_a_clean_error() {
    let Some(mut tree) = real_tree() else { return };
    edit(&mut tree, "src/entry.ts", |s| {
        format!("import \"./nope.ts\";\n{s}")
    });
    match build_agent(&tree).expect_err("must fail") {
        BuildError::Missing { path, importer } => {
            assert_eq!(path, "src/nope.ts");
            assert_eq!(importer, "src/entry.ts");
        }
        other => panic!("expected Missing, got {other:?}"),
    }
}

#[test]
fn a_patch_whose_text_is_gone_fails_the_build() {
    let Some(mut tree) = real_tree() else { return };
    edit(&mut tree, "node_modules/isomorphic-git/index.js", |s| {
        s.replace(
            "const targetSize = readVarIntLE(reader);",
            "const targetSize = 0;",
        )
    });
    let error = build_agent(&tree).expect_err("must fail").to_string();
    assert!(error.contains("a patch in build-config.json"), "{error}");
}

#[test]
fn syntax_error_is_located() {
    let Some(mut tree) = real_tree() else { return };
    edit(&mut tree, "src/entry.ts", |s| s + "\nconst = ;\n");
    match build_agent(&tree).expect_err("must fail") {
        BuildError::Parse {
            file,
            line,
            col,
            msg,
        } => {
            assert_eq!(file, "src/entry.ts");
            assert!(line > 1 && col >= 1, "{line}:{col}");
            assert!(!msg.is_empty());
        }
        other => panic!("expected Parse, got {other:?}"),
    }
}

#[test]
fn builtin_dir_and_package_name_must_agree() {
    let tree = fixture(
        &[
            (
                "src/builtins/web-fetch/package.json",
                "{\"name\":\"fetcher\",\"version\":\"1.0.0\"}\n",
            ),
            (
                "src/builtins/good/package.json",
                "{\"name\":\"good\",\"version\":\"1.0.0\"}\n",
            ),
            (
                "src/builtins/noversion/package.json",
                "{\"name\":\"noversion\"}\n",
            ),
        ],
        json!({}),
    );
    let e = derive_static(&tree).expect_err("must fail").to_string();
    assert!(
        e.contains("built-in web-fetch: package.json name is \"fetcher\""),
        "{e}"
    );
    assert!(
        e.contains("built-in noversion: package.json has no version"),
        "{e}"
    );
    assert!(!e.contains("built-in good"), "{e}");
}

#[test]
fn builtin_name_is_in_one_root_only() {
    let pkg = "{\"name\":\"twin\",\"version\":\"1.0.0\"}\n";
    let tree = fixture(
        &[
            ("src/builtins/twin/package.json", pkg),
            ("src/core/twin/package.json", pkg),
        ],
        json!({}),
    );
    let e = derive_static(&tree).expect_err("must fail").to_string();
    assert!(
        e.contains("built-in twin: it has a directory in both src/builtins and src/core"),
        "{e}"
    );
}

#[test]
fn public_builtin_importing_outside_the_map_fails() {
    // The plugin-level cases are in plugins.rs; this is the entry through the Node path.
    let tree = fixture(
        &[
            (
                "src/builtins/web-fetch/index.ts",
                "import fs from \"node:fs\";\nexport const w = fs;\n",
            ),
            ("src/pidroid/surface.ts", SURFACE),
        ],
        json!({ "publicBuiltins": ["web-fetch"] }),
    );
    let e =
        build_node_module(&tree, "src/builtins/web-fetch/index.ts", true).expect_err("must fail");
    assert!(matches!(e, BuildError::Banned(_)), "{e:?}");
    assert!(
        e.to_string().contains("web-fetch/index.ts imports node:fs"),
        "{e}"
    );
    // Without the policy it is an ordinary Node bundle.
    let js = build_node_module(&tree, "src/builtins/web-fetch/index.ts", false).expect("builds");
    assert!(String::from_utf8(js).unwrap().contains("node:fs"));
}

#[test]
fn tool_views_collected_from_package_json() {
    let tree = fixture(
        &[
            (
                "src/builtins/alpha/package.json",
                "{\"name\":\"alpha\",\"version\":\"2.1.0\",\"pidroid\":{\"toolViews\":{\"look\":{\"icon\":\"eye\"}}}}\n",
            ),
            ("src/builtins/beta/package.json", "{\"name\":\"beta\",\"version\":\"1.0.0\"}\n"),
            ("src/core/gamma/package.json", "{\"name\":\"gamma\",\"version\":\"1.0.0\",\"pidroid\":{\"toolViews\":{\"g\":{}}}}\n"),
            ("src/core/install.ts", "export {};\n"),
            ("node_modules/pkg/package.json", "{\"name\":\"pkg\",\"version\":\"9.9.9\"}\n"),
        ],
        json!({ "stampedPackages": ["pkg"] }),
    );
    let d = derive_static(&tree).expect("derives");
    assert_eq!(
        d.tool_views,
        json!({ "alpha@2.1.0": { "look": { "icon": "eye" } }, "gamma@1.0.0": { "g": {} } })
    );
    assert_eq!(d.versions, ["pkg@9.9.9"]);

    assert_eq!(d.builtin_dirs, ["alpha", "beta", "gamma"]);

    // The real tree: every built-in directory, the other extensions from build-config.json, the tool views of the
    // built-ins that declare them, and the stamped packages' versions.
    let Some(tree) = real_tree() else { return };
    let d = derive_static(&tree).expect("derives from the real tree");
    assert!(
        d.builtin_dirs.iter().any(|n| n == "fs-tools"),
        "{:?}",
        d.builtin_dirs
    );
    assert!(
        d.other_extensions.contains_key("tool-search"),
        "{:?}",
        d.other_extensions
    );
    assert_eq!(d.tool_views["fs-tools@1.0.0"]["write"]["icon"], "file");
    assert!(
        d.versions
            .iter()
            .any(|v| v.starts_with("@earendil-works/pi-durable@")),
        "{:?}",
        d.versions
    );
}

#[test]
fn npm_file_outside_closure() {
    let Some(full) = real_tree() else { return };
    let base = build_agent(&full).expect("builds");
    // The inputs are a sufficient closure: the same build over only them.
    let closure = Tree::from_dir(&runtime_js(), Some(&base.inputs)).expect("reads the closure");
    let again = build_agent(&closure).expect("the closure suffices");
    assert_eq!(again, base, "the same output from the closure alone");
    // A package file the bundle does not use, which an edit then imports.
    let unused = full
        .files
        .keys()
        .find(|p| {
            p.starts_with("node_modules/buffer/") && p.ends_with(".js") && !base.inputs.contains(p)
        })
        .or_else(|| {
            full.files.keys().find(|p| {
                p.starts_with("node_modules/") && p.ends_with(".js") && !base.inputs.contains(p)
            })
        })
        .expect("an unused package file")
        .clone();
    drop(full);
    let mut closure = closure;
    edit(&mut closure, "src/entry.ts", |s| {
        format!("import \"../{unused}\";\n{s}")
    });
    match build_agent(&closure).expect_err("must fail") {
        BuildError::NotInApk(p) => assert_eq!(p, unused),
        other => panic!("expected NotInApk, got {other:?}"),
    }
}
