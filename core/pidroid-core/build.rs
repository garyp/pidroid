use std::path::{Path, PathBuf};

#[path = "src/resources_pack.rs"]
mod resources_pack;

fn main() {
    generate_wire_types();
    embed_resources();
    let commit = git_commit();
    embed_base(&commit);
    siwc_cfg();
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
    let mut settings = typify::TypeSpaceSettings::default();
    // An optional property's `deserialize_with` names `<json_serde>::deserialize_some`, from a
    // crate PiDroid does not depend on: `crate::generated_serde` (lib.rs) provides it.
    settings.map_typespace_settings(|s| {
        s.with_crate_path(
            typify::typespace::settings::GeneratedCrate::JsonSerde,
            "crate::generated_serde",
        )
    });
    let mut space = typify::TypeSpace::new(&settings);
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
fn git_commit() -> String {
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
    commit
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

/// The pinned rquickjs version (`rquickjs = { version = "=0.15.0"` in `core/Cargo.toml`), which the
/// base manifest records. `jsbuild::source::tests::quickjs_version_is_the_pinned_one` checks it.
const RQUICKJS_VERSION: &str = "0.15.0";

/// Packs the base (`runtime-js/dist/base`, written by `scripts/pack-source.mjs`: PiDroid's JS as
/// source) with `manifest.json` (the SHA-256 of every file, the build commit, the interface
/// version, the Rolldown and QuickJS versions) into `OUT_DIR/base.tar.gz`, which
/// `jsbuild::source::BASE_TGZ` embeds, and sets `PIDROID_BASE_SHA256` to its digest.
fn embed_base(build_commit: &str) {
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;

    fn hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
    fn walk(dir: &Path, rel: &str, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let entry = entry.expect("read_dir entry");
            let name = entry.file_name().into_string().expect("UTF-8 name");
            let path = entry.path();
            let child = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            if path.is_dir() {
                walk(&path, &child, out);
            } else {
                out.insert(child, std::fs::read(&path).expect("read base file"));
            }
        }
    }

    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let base = manifest_dir.join("../../runtime-js/dist/base");
    println!("cargo:rerun-if-changed={}", base.display());
    if !base.join("build-config.json").is_file() {
        panic!(
            "{} is missing or incomplete: run `npm run build` in runtime-js first",
            base.display()
        );
    }
    // The interface version is read from its definition: this script cannot link pidroid-runtime.
    // The line must stay a one-line `pub const INTERFACE_VERSION: u32 = N;`; the test
    // `jsbuild::source::tests::manifest_hashes_match_files` compares the result with the real constant.
    let bundle_rs = manifest_dir.join("../runtime/src/bundle.rs");
    println!("cargo:rerun-if-changed={}", bundle_rs.display());
    let text = std::fs::read_to_string(&bundle_rs).expect("read core/runtime/src/bundle.rs");
    let interface_version: u32 = text
        .split("pub const INTERFACE_VERSION: u32 = ")
        .nth(1)
        .and_then(|rest| rest.split(';').next())
        .and_then(|n| n.trim().parse().ok())
        .expect("INTERFACE_VERSION in core/runtime/src/bundle.rs");

    let mut files = BTreeMap::new();
    walk(&base, "", &mut files);
    files.remove("manifest.json");
    // The prefilled cache (`pidroid-prefill`, run by scripts/build-android-libs.sh and test.sh before cargo):
    // `runtime-js/dist/base-cache`, packed beside the base as `base-cache/`, which `install_base` seeds into the
    // bytecode cache. It is not part of the manifest (the manifest describes the tree the build reads). An
    // entry built from another tree or other versions would never be a hit, so it is left out with a warning;
    // the release check fails an APK whose archive has no entry for its own tree.
    println!("cargo:rustc-env=PIDROID_QUICKJS_VERSION={RQUICKJS_VERSION}");
    let cache_dir = manifest_dir.join("../../runtime-js/dist/base-cache");
    // A missing directory is watched through its parent, so creating it reruns this script.
    let watched = if cache_dir.is_dir() {
        cache_dir.clone()
    } else {
        base.join("..")
    };
    println!("cargo:rerun-if-changed={}", watched.display());
    let mut cache_files = BTreeMap::new();
    if cache_dir.is_dir() {
        walk(&cache_dir, "", &mut cache_files);
    }
    // The shipped git repository (`runtime-js/dist/repo`, written by `scripts/pack-repo.mjs`): a pack of one commit and
    // its tree, packed as `repo/` beside the base and outside the manifest's `files`. `commit` names the commit.
    let repo_dir = manifest_dir.join("../../runtime-js/dist/repo");
    println!("cargo:rerun-if-changed={}", repo_dir.display());
    let repo_commit = std::fs::read_to_string(repo_dir.join("commit"))
        .unwrap_or_else(|e| {
            panic!(
                "{}/commit: {e}; run `npm run build` in runtime-js first",
                repo_dir.display()
            )
        })
        .trim()
        .to_string();
    if repo_commit.len() != 40 || !repo_commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        panic!("{}/commit is not a 40-hex commit id", repo_dir.display());
    }
    let mut repo_files = BTreeMap::new();
    walk(&repo_dir, "", &mut repo_files);
    let repo_files: BTreeMap<String, Vec<u8>> = repo_files
        .into_iter()
        .map(|(p, d)| (format!("repo/{p}"), d))
        .collect();
    let tree = pidroid_bundle::Tree {
        files: files.clone(),
    };
    let tree_hash: String = pidroid_bundle::tree_hash(&tree)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut cache_files: BTreeMap<String, Vec<u8>> = cache_files
        .into_iter()
        .map(|(p, d)| (format!("base-cache/{p}"), d))
        .collect();
    let fresh = cache_files
        .iter()
        .filter(|(p, _)| p.ends_with("/index.json"))
        .all(|(_, d)| {
            let key = &serde_json::from_slice::<serde_json::Value>(d).unwrap_or_default()["key"];
            key["tree_hash"] == tree_hash
                && key["rolldown"] == pidroid_bundle::ROLLDOWN_VERSION
                && key["quickjs"] == RQUICKJS_VERSION
                && key["interface"] == interface_version
        });
    if !cache_files.is_empty() && !fresh {
        println!("cargo:warning=runtime-js/dist/base-cache is stale (another tree or version): left out of the base archive; run pidroid-prefill");
        cache_files.clear();
    }
    if cache_files.is_empty() {
        println!("cargo:warning=the base archive has no prefilled bytecode cache (run pidroid-prefill, as scripts/build-android-libs.sh does)");
    }
    let hashes: BTreeMap<&String, String> = files.iter().map(|(p, d)| (p, hex(d))).collect();
    let manifest = serde_json::json!({
        "files": hashes,
        "build_commit": build_commit,
        "repo_commit": repo_commit,
        "interface_version": interface_version,
        "rolldown": pidroid_bundle::ROLLDOWN_VERSION,
        "quickjs": RQUICKJS_VERSION,
    });
    // Staged beside the files so the packed archive holds the manifest at its root.
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let stage = out.join("base-stage");
    let _ = std::fs::remove_dir_all(&stage);
    for (rel, data) in files.iter().chain(&cache_files).chain(&repo_files) {
        let to = stage.join(rel);
        std::fs::create_dir_all(to.parent().expect("parent")).expect("create stage dir");
        std::fs::write(&to, data).expect("stage base file");
    }
    std::fs::write(
        stage.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).expect("manifest"),
    )
    .expect("write manifest.json");
    let archive = resources_pack::pack_dir(&stage)
        .unwrap_or_else(|e| panic!("packing {}: {e}", stage.display()));
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::write(out.join("base.tar.gz"), &archive).expect("write base.tar.gz");
    println!("cargo:rustc-env=PIDROID_BASE_SHA256={}", hex(&archive));
}
