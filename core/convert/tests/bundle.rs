//! The converter's bundle op: a tree's tar in, Rolldown's build out, in the
//! converter's own process on every platform.

use pidroid_bundle::{build_agent, Tree};
use pidroid_convert::{run, Op};
use pidroid_convert_wire::{bundle_read_limit, decode_bundle};

/// A tiny tree that builds: an entry that imports one module and `import()`s another (so the
/// build has a chunk), and a config with nothing banned or required.
fn tiny_tree(entry: &str) -> Tree {
    let config = serde_json::json!({
        "shims": {}, "inject": [],
        "pidroidModules": {"surface": ["ext"], "device": ["ext"], "html": ["ext"]},
        "publicBuiltins": [], "virtualSpecs": [], "stampedPackages": [],
        "banned": [], "required": [], "noSideEffects": [], "browserBuilds": [], "preludeMarker": "(function (bridge,"
    });
    let mut tree = Tree::default();
    tree.files.insert(
        "build-config.json".into(),
        serde_json::to_vec(&config).unwrap(),
    );
    tree.files
        .insert("src/entry.ts".into(), entry.as_bytes().to_vec());
    tree.files
        .insert("src/a.ts".into(), b"export const a: number = 1;\n".to_vec());
    tree.files.insert(
        "src/lazy.ts".into(),
        b"export const lazy: string = 'lazy';\n".to_vec(),
    );
    tree
}

const ENTRY: &str = "import { a } from './a.ts';\nexport const x = a + 1;\nexport const l = () => import('./lazy.ts');\n";
const MAX_OUT: usize = 32 << 20;

#[test]
fn bundle_op_round_trips() {
    let tree = tiny_tree(ENTRY);
    let direct = build_agent(&tree).expect("builds directly");
    let wire = run(
        Op::Bundle {
            max_out: MAX_OUT,
            memory: 0,
        },
        &tree.to_tar(),
    )
    .expect("the op runs");
    let got = decode_bundle(wire, MAX_OUT)
        .expect("a well formed output")
        .expect("a build, not a refusal");
    assert_eq!(got.entry, direct.entry);
    assert_eq!(got.entry_source, direct.entry_source);
    assert_eq!(got.chunks, direct.chunks);
    assert_eq!(got, direct, "the whole output, report and inputs too");
    assert!(!got.chunks.is_empty(), "the lazy import is a chunk");
}

#[test]
fn bundle_error_text_survives() {
    let tree = tiny_tree("import './nope.ts';\nexport const x = 1;\n");
    let direct = build_agent(&tree).expect_err("fails directly").to_string();
    let wire = run(
        Op::Bundle {
            max_out: MAX_OUT,
            memory: 0,
        },
        &tree.to_tar(),
    )
    .expect("the op runs");
    let refused = decode_bundle(wire, MAX_OUT)
        .expect("a well formed output")
        .expect_err("a refusal");
    assert_eq!(refused, direct);
    assert!(refused.contains("src/nope.ts"), "{refused}");
}

#[test]
fn bundle_output_over_max_out_is_refused_with_a_message() {
    let tree = tiny_tree(ENTRY);
    let wire = run(
        Op::Bundle {
            max_out: 100,
            memory: 0,
        },
        &tree.to_tar(),
    )
    .expect("the op runs");
    assert!(wire.len() <= bundle_read_limit(100), "{} bytes", wire.len());
    let refused = decode_bundle(wire, 100)
        .expect("well formed")
        .expect_err("a refusal");
    assert!(refused.contains("over 100 bytes"), "{refused}");
}

#[test]
fn bundle_op_refuses_a_bad_tar() {
    let wire = run(
        Op::Bundle {
            max_out: MAX_OUT,
            memory: 0,
        },
        b"not a tar at all",
    )
    .expect("the op runs");
    let refused = decode_bundle(wire, MAX_OUT)
        .expect("well formed")
        .expect_err("a refusal");
    assert!(refused.contains("tree"), "{refused}");
}
