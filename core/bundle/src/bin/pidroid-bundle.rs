//! The host's build: `pidroid-bundle agent <runtime-js-dir> <out-dir>` writes `agent.mjs`, `chunks/`,
//! `manifest.json` (`{ entry, chunks }`) and `inputs.json`; `pidroid-bundle node <runtime-js-dir> <entry>
//! <out.mjs> [--public]` writes one Node ESM file from a tree file.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use pidroid_bundle::{build_agent, build_node_module, Tree};

const USAGE: &str = "usage:\n  pidroid-bundle agent <runtime-js-dir> <out-dir>\n  pidroid-bundle node <runtime-js-dir> <entry> <out.mjs> [--public]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("pidroid-bundle: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["agent", dir, out] => agent(Path::new(dir), Path::new(out)),
        ["node", dir, entry, out] => node(Path::new(dir), entry, Path::new(out), false),
        ["node", dir, entry, out, "--public"] => node(Path::new(dir), entry, Path::new(out), true),
        _ => Err(USAGE.to_string()),
    }
}

fn tree(dir: &Path) -> Result<Tree, String> {
    Tree::from_dir(dir, None).map_err(|e| format!("cannot read {}: {e}", dir.display()))
}

/// Writes `bytes` to `path` unless it already holds them (so a rebuild with no change leaves mtimes alone).
fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if std::fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    std::fs::write(path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn agent(dir: &Path, out: &Path) -> Result<(), String> {
    let built = build_agent(&tree(dir)?).map_err(|e| e.to_string())?;
    write_if_changed(&out.join(&built.entry), &built.entry_source)?;
    for (name, bytes) in &built.chunks {
        write_if_changed(&out.join(name), bytes)?;
    }
    // A chunk left by an earlier build (another hash) is deleted, so the directory holds only what the manifest lists.
    if let Ok(entries) = std::fs::read_dir(out.join("chunks")) {
        for entry in entries.flatten() {
            let name = format!("chunks/{}", entry.file_name().to_string_lossy());
            if !built.chunks.iter().any(|(n, _)| *n == name) {
                std::fs::remove_file(entry.path())
                    .map_err(|e| format!("cannot remove {name}: {e}"))?;
            }
        }
    }
    let manifest = serde_json::json!({ "entry": built.entry, "chunks": built.chunks.iter().map(|(n, _)| n).collect::<Vec<_>>() });
    write_if_changed(
        &out.join("manifest.json"),
        (serde_json::to_string_pretty(&manifest).expect("json") + "\n").as_bytes(),
    )?;
    write_if_changed(
        &out.join("inputs.json"),
        (serde_json::to_string_pretty(&built.inputs).expect("json") + "\n").as_bytes(),
    )?;
    eprintln!(
        "pidroid-bundle: {} + {} chunks, {} inputs",
        built.entry,
        built.chunks.len(),
        built.inputs.len()
    );
    Ok(())
}

fn node(dir: &Path, entry: &str, out: &Path, public: bool) -> Result<(), String> {
    let js = build_node_module(&tree(dir)?, entry, public).map_err(|e| e.to_string())?;
    write_if_changed(&PathBuf::from(out), &js)
}
