//! The provider-neutrality source check (spec C21, plan 2g Decision 17): no provider is special,
//! so no Rust source names Anthropic outside its built-in table row. It scans
//! `core/pidroid-core/src` and `core/pidroid-cli/src` for `anthropic` in any case;
//! `ui/test/provider_neutral_test.dart` scans `ui/lib` under the same rule, in the job a Dart change runs. Allowed: the table row files `providers/builtin.rs` and
//! the generated `providers/builtin_table.rs`, and the API name (`anthropic-messages`, the preset
//! `AnthropicMessages`, "Anthropic Messages API"), which names a wire format, not a provider.

use std::path::{Path, PathBuf};

/// The table row files, relative to `core/pidroid-core/src`.
const ROW_FILES: [&str; 2] = ["providers/builtin.rs", "providers/builtin_table.rs"];

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Whether `line` names the provider: an `anthropic` (any case) that does not start the API
/// name (`anthropic` then `-`, `_`, a space or nothing, then `messages`).
fn names_provider(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(at) = rest.find("anthropic") {
        let after = &rest[at + "anthropic".len()..];
        let api = after
            .strip_prefix(['-', '_', ' '])
            .unwrap_or(after)
            .starts_with("messages");
        if !api {
            return true;
        }
        rest = after;
    }
    false
}

#[test]
fn names_provider_rule() {
    assert!(names_provider("let p = \"anthropic\";"));
    assert!(names_provider("// Anthropic's key"));
    assert!(names_provider("ANTHROPIC_API_KEY"));
    assert!(names_provider("anthropic-messages and anthropic"));
    assert!(!names_provider("api: \"anthropic-messages\""));
    assert!(!names_provider("ApiPreset::AnthropicMessages"));
    assert!(!names_provider("the Anthropic Messages API's tools"));
    assert!(!names_provider("no provider here"));
}

#[test]
fn no_provider_named_outside_its_row() {
    let core = Path::new(env!("CARGO_MANIFEST_DIR"))
        .canonicalize()
        .unwrap();
    let root = core.parent().unwrap().parent().unwrap().to_path_buf();
    let core_src = core.join("src");
    let mut files = Vec::new();
    for dir in [core_src.clone(), root.join("core/pidroid-cli/src")] {
        sources(&dir, &mut files);
    }
    let rows: Vec<PathBuf> = ROW_FILES.iter().map(|f| core_src.join(f)).collect();
    let mut found = Vec::new();
    for file in files.iter().filter(|f| !rows.contains(f)) {
        let text = std::fs::read_to_string(file).unwrap();
        for (n, line) in text.lines().enumerate() {
            if names_provider(line) {
                let shown = file.strip_prefix(&root).unwrap_or(file);
                found.push(format!("{}:{}: {}", shown.display(), n + 1, line.trim()));
            }
        }
    }
    assert!(
        found.is_empty(),
        "a provider is named outside its table row (C21):\n{}",
        found.join("\n")
    );
}
