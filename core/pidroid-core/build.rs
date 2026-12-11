use std::path::Path;

#[path = "src/resources_pack.rs"]
mod resources_pack;

fn main() {
    generate_wire_types();
    embed_resources();
    siwc_cfg();
    git_commit();
}

/// Sign in with ChatGPT is compiled in only with `test-hooks` or a client id (Decision 17, F17):
/// `PIDROID_OPENAI_SIWC_CLIENT_ID` set and not empty sets `cfg(pidroid_siwc)`; empty counts as
/// unset. Without either, the release library has no ChatGPT method and no
/// `dynamic_agent_client` (scripts/release-check.sh greps the `.so`).
fn siwc_cfg() {
    println!("cargo::rustc-check-cfg=cfg(pidroid_siwc)");
    println!("cargo:rerun-if-env-changed=PIDROID_OPENAI_SIWC_CLIENT_ID");
    if std::env::var("PIDROID_OPENAI_SIWC_CLIENT_ID").is_ok_and(|v| !v.is_empty()) {
        println!("cargo:rustc-cfg=pidroid_siwc");
    }
}

/// Packs `runtime-js/dist/resources` (the `/resources` mount, assembled by
/// `runtime-js/scripts/resources.mjs`) into the deterministic gzip tar `OUT_DIR/resources.tar.gz`
/// that `resources::RESOURCES_TGZ` embeds, and sets `PIDROID_RESOURCES_SHA256` to its SHA-256
/// (`resources::RESOURCES_SHA256`). Cargo reruns this when anything under the directory changes.
fn embed_resources() {
    use sha2::{Digest, Sha256};

    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/dist/resources");
    println!("cargo:rerun-if-changed={}", dir.display());
    if !dir.join("README.md").is_file() {
        panic!(
            "{} is missing or incomplete: run `npm run build` in runtime-js first",
            dir.display()
        );
    }
    let archive =
        resources_pack::pack_dir(&dir).unwrap_or_else(|e| panic!("packing {}: {e}", dir.display()));
    let digest: String = Sha256::digest(&archive)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("resources.tar.gz");
    std::fs::write(&out, &archive).expect("write resources.tar.gz");
    println!("cargo:rustc-env=PIDROID_RESOURCES_SHA256={digest}");
}

/// Writes `OUT_DIR/wire.rs` from the capability schema (spec §6.3), which `broker::wire`
/// includes, and `OUT_DIR/device_sources.rs` from the device-source declaration schema (Phase 6
/// design "The declaration", P6), which `device::decl` includes. Running typify here, not
/// through `import_types!`, keeps it a build-only dependency.
fn generate_wire_types() {
    typify_schema("capabilities.schema.json", "wire.rs");
    typify_schema("device-sources.schema.json", "device_sources.rs");
}

/// typify's Rust types for `core/schema/<schema>`, written to `OUT_DIR/<out>`.
fn typify_schema(schema: &str, out: &str) {
    let schema_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../schema")
        .join(schema);
    println!("cargo:rerun-if-changed={}", schema_path.display());
    let text = std::fs::read_to_string(&schema_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", schema_path.display()));
    let root: schemars::schema::RootSchema = serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("{schema} is not a JSON Schema: {e}"));
    let mut space = typify::TypeSpace::new(&typify::TypeSpaceSettings::default());
    space
        .add_root_schema(root)
        .unwrap_or_else(|e| panic!("typify refuses {schema}: {e}"));
    let code = space
        .to_stream()
        .unwrap_or_else(|e| panic!("typify cannot generate {schema}'s types: {e}"));
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join(out);
    std::fs::write(&out, code.to_string())
        .unwrap_or_else(|e| panic!("write {}: {e}", out.display()));
}

/// Sets `PIDROID_GIT_COMMIT` to the build's commit (`git rev-parse HEAD`, 40 hex digits, then
/// `-dirty` when tracked files differ from it), or `unknown` when git, the repository or the
/// commit is not there: the build never fails over it. The one source of the commit the bug
/// report's `manifest.json` and Settings → Diagnostics show (`ui::debug_info`). A build script
/// may set `PIDROID_GIT_COMMIT` itself (a source tarball without `.git`). Cargo reruns this when
/// HEAD or the branch it names moves; a change to the working tree alone does not rerun it, so
/// `-dirty` is as of the last run.
fn git_commit() {
    use std::process::Command;

    println!("cargo:rerun-if-env-changed=PIDROID_GIT_COMMIT");
    let git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git")
            .args(args)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    let commit = match std::env::var("PIDROID_GIT_COMMIT") {
        Ok(v) if !v.is_empty() => v,
        _ => {
            watch_git(&git);
            match git(&["rev-parse", "HEAD"]).filter(|h| !h.is_empty()) {
                Some(head) => {
                    let dirty = git(&["status", "--porcelain", "--untracked-files=no"])
                        .is_some_and(|s| !s.is_empty());
                    if dirty {
                        format!("{head}-dirty")
                    } else {
                        head
                    }
                }
                None => "unknown".to_owned(),
            }
        }
    };
    println!("cargo:rustc-env=PIDROID_GIT_COMMIT={commit}");
}

/// Tells cargo which git files the commit and `-dirty` come from, so the build script reruns
/// when they change and not on every build: only paths that exist are named (a missing one
/// would rerun it every time). In a linked worktree HEAD and the index are in the worktree's own
/// git directory and the refs are in the common one.
fn watch_git(git: &dyn Fn(&[&str]) -> Option<String>) {
    use std::path::Path;
    let watch = |p: &Path| {
        if p.exists() {
            println!("cargo:rerun-if-changed={}", p.display());
        }
    };
    let (Some(dir), Some(common)) = (
        git(&["rev-parse", "--absolute-git-dir"]),
        git(&["rev-parse", "--git-common-dir"]),
    ) else {
        return;
    };
    let dir = Path::new(&dir).to_path_buf();
    // `--git-common-dir` is relative to the package directory when it is not absolute.
    let common = Path::new(env!("CARGO_MANIFEST_DIR")).join(common);
    watch(&dir.join("HEAD"));
    watch(&dir.join("index"));
    watch(&common.join("packed-refs"));
    if let Some(r) = git(&["symbolic-ref", "-q", "HEAD"]) {
        watch(&common.join(r));
    }
}
