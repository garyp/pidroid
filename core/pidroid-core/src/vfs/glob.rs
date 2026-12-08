//! Globs of the fs-search built-in (`find`'s `pattern`, `grep`'s `glob`; plan 1d Task 7, F15).
//!
//! The agent chooses the glob, so it is matched here with `globset` (on the `regex` crate:
//! linear time), never compiled to a backtracking JS `RegExp`. Semantics follow
//! pi-coding-agent 1.6.1's descriptions ("Without '/', e.g. '*.ts', it matches file names at any
//! depth"): a glob with no `/` is matched against the base name, one with `/` against the whole
//! path relative to the search directory. A leading `./` is dropped (as upstream's `grep.js`
//! does for `rg --glob`). `*` and `?` do not cross `/`; `**` does; `{a,b}` and `[…]` work;
//! dotfiles match (upstream runs `rg`/`fd` with `--hidden`).
//!
//! `vfs_glob_match {glob, paths}` → `{matches: [bool]}` filters paths the caller already
//! holds (the `/shared` `listDir` walk); `vfs_list_files` takes `glob` itself.

use globset::{GlobBuilder, GlobMatcher};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{parse_args, FsError, Vfs};

/// The longest glob accepted, in bytes.
pub const MAX_GLOB_BYTES: usize = 1024;
/// Most paths one `vfs_glob_match` takes (a listing's default bound).
pub const MAX_GLOB_PATHS: usize = 50_000;

/// A compiled glob and whether it matches base names.
pub struct Glob {
    matcher: GlobMatcher,
    base: bool,
}

impl Glob {
    /// Compiles `glob`; `invalid` ("Invalid glob: …") when it is too long or malformed.
    pub fn new(glob: &str) -> Result<Self, FsError> {
        if glob.len() > MAX_GLOB_BYTES {
            return Err(FsError::invalid(format!(
                "Invalid glob: longer than {MAX_GLOB_BYTES} bytes"
            )));
        }
        let mut g = glob;
        while let Some(rest) = g.strip_prefix("./") {
            g = rest;
        }
        let matcher = GlobBuilder::new(g)
            .literal_separator(true)
            .backslash_escape(true)
            .build()
            .map_err(|e| FsError::invalid(format!("Invalid glob: {e}")))?
            .compile_matcher();
        Ok(Self {
            matcher,
            base: !g.contains('/'),
        })
    }

    /// Whether `rel` (a `/`-separated path relative to the search directory) matches.
    pub fn is_match(&self, rel: &str) -> bool {
        if self.base {
            self.matcher.is_match(rel.rsplit('/').next().unwrap_or(rel))
        } else {
            self.matcher.is_match(rel)
        }
    }
}

#[derive(Deserialize)]
struct GlobMatchArgs {
    glob: String,
    paths: Vec<String>,
}

/// `vfs_glob_match {glob, paths}` → `{matches: [bool]}`. Touches no file, so it needs no
/// capability.
pub(super) fn glob_match(_vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let a: GlobMatchArgs = parse_args(args)?;
    if a.paths.len() > MAX_GLOB_PATHS {
        return Err(FsError::invalid(format!(
            "LimitExceeded: at most {MAX_GLOB_PATHS} paths"
        )));
    }
    let g = Glob::new(&a.glob)?;
    let matches: Vec<bool> = a.paths.iter().map(|p| g.is_match(p)).collect();
    Ok(json!({ "matches": matches }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(glob: &str, path: &str) -> bool {
        Glob::new(glob).unwrap().is_match(path)
    }

    #[test]
    fn glob_cases() {
        assert!(m("**/*.md", "a/b.md"));
        assert!(m("**/*.md", "b.md"));
        assert!(!m("**/*.md", "b.mdx"));
        assert!(m("{a,b}.ts", "a.ts") && m("{a,b}.ts", "b.ts") && !m("{a,b}.ts", "c.ts"));
        // Without "/", file names at any depth (upstream's description).
        assert!(m("*.ts", "src/deep/x.ts"));
        assert!(m("*.ts", "x.ts"));
        assert!(!m("*.ts", "src/x.tsx"));
        // With "/", relative to the search directory; `*` does not cross "/".
        assert!(m("src/*.ts", "src/x.ts"));
        assert!(!m("src/*.ts", "lib/src/x.ts"));
        assert!(!m("src/*.ts", "src/a/x.ts"));
        assert!(m("src/**/*.ts", "src/a/b/x.ts"));
        // A leading "./" is dropped; dotfiles match.
        assert!(m("./src/*.ts", "src/x.ts"));
        assert!(m("*.ts", ".hidden/x.ts"));
        assert!(m("*.ts", ".x.ts"));
    }

    #[test]
    fn bad_globs_are_refused() {
        let e = Glob::new("a[").err().unwrap();
        assert!(e.message.starts_with("Invalid glob:"), "{}", e.message);
        let e = Glob::new(&"a".repeat(MAX_GLOB_BYTES + 1)).err().unwrap();
        assert!(e.message.starts_with("Invalid glob:"), "{}", e.message);
    }

    #[test]
    fn star_runs_are_linear() {
        // `*a` x12 then `b`: seconds under a backtracking matcher.
        let glob = format!("{}b", "*a".repeat(12));
        let t = std::time::Instant::now();
        assert!(!m(&glob, &"a".repeat(50)));
        assert!(
            t.elapsed() < std::time::Duration::from_secs(1),
            "{:?}",
            t.elapsed()
        );
    }
}
