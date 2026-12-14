//! The host's build: `pidroid-bundle agent <runtime-js-dir> <out-dir>` writes `agent.mjs`, `chunks/`,
//! `manifest.json` (`{ entry, chunks }`), `inputs.json` and `modules.json` (per output: its imports, entry point and
//! the bytes of each module in it); `pidroid-bundle node <runtime-js-dir> <entry>
//! <out.mjs> [--public | --agent [--node-external] [--no-checks]] [--source <file>]` writes one ESM file from a tree file (or, with `--source`, from
//! the text of `<file>` placed at that tree path).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use pidroid_bundle::{build_agent, build_agent_module, build_node_module, Tree};

const USAGE: &str = "usage:\n  pidroid-bundle agent <runtime-js-dir> <out-dir>\n  pidroid-bundle node <runtime-js-dir> <entry> <out.mjs> [--public | --agent [--node-external] [--no-checks]] [--source <file>]\n    --public  police the entry's imports as for an installed extension\n    --agent   build as the agent is (neutral platform, shims, checks), in one file\n    --node-external  with --agent, leave node:* imports in the output (tests that import the result in Node)\n    --no-checks  with --agent, skip the prelude and banned checks (a test that bundles the codemode sandbox)\n    --source  the entry's text is <file>, placed at the tree path <entry> (a stdin-style entry)";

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
    match args.first().map(String::as_str) {
        Some("agent") if args.len() == 3 => agent(Path::new(&args[1]), Path::new(&args[2])),
        Some("node") if args.len() >= 4 => {
            let (mut public, mut agent_flavour, mut node_external, mut unchecked, mut source) =
                (false, false, false, false, None);
            let mut flags = args[4..].iter();
            while let Some(flag) = flags.next() {
                match flag.as_str() {
                    "--public" => public = true,
                    "--agent" => agent_flavour = true,
                    "--node-external" => node_external = true,
                    "--no-checks" => unchecked = true,
                    "--source" => {
                        source = Some(flags.next().ok_or_else(|| USAGE.to_string())?.as_str())
                    }
                    _ => return Err(USAGE.to_string()),
                }
            }
            if (public && agent_flavour) || ((node_external || unchecked) && !agent_flavour) {
                return Err(USAGE.to_string());
            }
            node(&NodeJob {
                dir: Path::new(&args[1]),
                entry: &args[2],
                out: Path::new(&args[3]),
                public,
                agent_flavour,
                node_external,
                checked: !unchecked,
                source: source.map(Path::new),
            })
        }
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
    // What each output holds (a metafile's role): imports, entry point and the bytes of each module in it.
    let report: serde_json::Map<String, serde_json::Value> = built
        .report
        .iter()
        .map(|c| {
            (
                c.name.clone(),
                serde_json::json!({
                    "imports": c.imports,
                    "dynamicImports": c.dynamic_imports,
                    "entryPoint": c.entry_point,
                    "modules": c.modules.iter().cloned().collect::<std::collections::BTreeMap<_, _>>(),
                }),
            )
        })
        .collect();
    write_if_changed(
        &out.join("modules.json"),
        (serde_json::to_string_pretty(&report).expect("json") + "\n").as_bytes(),
    )?;
    eprintln!(
        "pidroid-bundle: {} + {} chunks, {} inputs",
        built.entry,
        built.chunks.len(),
        built.inputs.len()
    );
    Ok(())
}

/// One `node` invocation.
struct NodeJob<'a> {
    dir: &'a Path,
    entry: &'a str,
    out: &'a Path,
    public: bool,
    agent_flavour: bool,
    node_external: bool,
    checked: bool,
    source: Option<&'a Path>,
}

fn node(job: &NodeJob) -> Result<(), String> {
    let mut tree = tree(job.dir)?;
    if let Some(source) = job.source {
        let text =
            std::fs::read(source).map_err(|e| format!("cannot read {}: {e}", source.display()))?;
        tree.files.insert(job.entry.to_string(), text);
    }
    let js = if job.agent_flavour {
        build_agent_module(&tree, job.entry, job.node_external, job.checked)
    } else {
        build_node_module(&tree, job.entry, job.public)
    }
    .map_err(|e| e.to_string())?;
    write_if_changed(&PathBuf::from(job.out), &js)
}
