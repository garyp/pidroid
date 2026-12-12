#![allow(dead_code)]
//! Fixture trees for the plugin tests and the real tree for the build tests.

use std::path::{Path, PathBuf};

use pidroid_bundle::Tree;
use serde_json::{json, Value};

/// A tiny tree: the given files plus a `build-config.json` that is `base_config()` with `overrides` merged in.
pub fn fixture(files: &[(&str, &str)], overrides: Value) -> Tree {
    let mut config = base_config();
    for (k, v) in overrides.as_object().expect("overrides is an object") {
        config[k] = v.clone();
    }
    let mut tree = Tree::default();
    tree.files.insert(
        "build-config.json".into(),
        serde_json::to_vec(&config).unwrap(),
    );
    for (path, text) in files {
        tree.files.insert((*path).into(), text.as_bytes().to_vec());
    }
    tree
}

pub fn base_config() -> Value {
    json!({
        "shims": {},
        "inject": [],
        "pidroidModules": {
            "surface": ["ext", "update", "apply"],
            "device": ["ext", "share"],
            "html": ["ext", "toText"]
        },
        "publicBuiltins": [],
        "virtualSpecs": ["@virtual/spec"],
        "stampedPackages": [],
        "banned": [],
        "required": [],
        "noSideEffects": [],
        "preludeMarker": "(function (bridge,"
    })
}

/// `src/pidroid/surface.ts`, which `pidroid:surface` binds.
pub const SURFACE: &str = "export function bind(name: string) { return { ext: \"instance-of-\" + name, update: 1, apply: 2 }; }\n";

/// `PIDROID_REQUIRE_REAL_TREE=1` (scripts/test.sh): a test that would skip panics with the reason instead.
pub fn skip(reason: &str) {
    if std::env::var("PIDROID_REQUIRE_REAL_TREE").as_deref() == Ok("1") {
        panic!("PIDROID_REQUIRE_REAL_TREE=1 and the test would be skipped: {reason}");
    }
    eprintln!("SKIPPED: {reason}");
}

pub fn runtime_js() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js")
}

/// The real tree, or `None` (with a message) when `runtime-js/node_modules` is absent: run `npm ci` there.
pub fn real_tree() -> Option<Tree> {
    let root = runtime_js();
    if !root.join("node_modules").is_dir() {
        skip("runtime-js/node_modules is absent (run `npm ci` in runtime-js); this test builds the real tree");
        return None;
    }
    match Tree::from_dir(&root, None) {
        Ok(t) => Some(t),
        // The generated files the sources import (the config's `extraFiles`) are written by `npm run build`.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            skip(&e.to_string());
            None
        }
        Err(e) => panic!("reads runtime-js: {e}"),
    }
}

/// All output text of a build, entry and chunks.
pub fn all_output(out: &pidroid_bundle::BuildOutput) -> String {
    let mut s = String::from_utf8(out.entry_source.clone()).unwrap();
    for (_, c) in &out.chunks {
        s.push_str(std::str::from_utf8(c).unwrap());
    }
    s
}
