//! TypeScript to JavaScript for installed extensions (spec §7.2; plan 2a Task 5), with oxc, and
//! a content-addressed cache of the result.
//!
//! [`transpile`] follows oxc's own example (`oxc_transformer/examples/transformer.rs`, 0.158.0):
//! `Parser` → `SemanticBuilder::build` → `Transformer::build_with_scoping` → `Codegen`, with
//! `TransformOptions::from_target("esnext")`, which lowers no syntax: only the TypeScript is
//! stripped. QuickJS then runs the output as an ES module.

use std::path::PathBuf;

use oxc::allocator::Allocator;
use oxc::ast::ast::Decorator;
use oxc::ast_visit::Visit;
use oxc::codegen::Codegen;
use oxc::diagnostics::OxcDiagnostic;
use oxc::parser::Parser;
use oxc::semantic::SemanticBuilder;
use oxc::span::{SourceType, Span};
use oxc::transformer::{TransformOptions, Transformer};
use sha2::{Digest, Sha256};

/// The oxc release in `core/Cargo.toml` (`tests/ext_transpile.rs` checks it against
/// `Cargo.lock`). Part of the cache key, so an upgrade never serves an older oxc's output.
pub const OXC_VERSION: &str = "0.158.0";

/// `source`, the file at `path` (relative, as in a snapshot), as JavaScript: a `.ts` file with
/// its types stripped (`import type` and type-only specifiers removed; `enum` and `namespace`
/// compiled); a `.js` or `.mjs` file parsed and returned unchanged. Every file is an ES module.
/// The first parser, semantic or transformer error is the error, as `<path>:<line>:<column>:
/// <message>`; decorators are refused (QuickJS has none, and oxc leaves them at `esnext`).
pub fn transpile(path: &str, source: &str) -> Result<String, String> {
    let ts = if path.ends_with(".ts") {
        true
    } else if path.ends_with(".js") || path.ends_with(".mjs") {
        false
    } else {
        return Err(format!("{path}: not a .ts, .js or .mjs file"));
    };
    let source_type = if ts { SourceType::ts() } else { SourceType::mjs() }.with_module(true);
    let alloc = Allocator::default();
    let parsed = Parser::new(&alloc, source, source_type).parse();
    if let Some(d) = parsed.diagnostics.errors().next() {
        return Err(render(path, source, d));
    }
    let mut program = parsed.program;
    let mut decorators = FirstDecorator(None);
    decorators.visit_program(&program);
    if let Some(span) = decorators.0 {
        let (line, col) = line_col(source, span.start);
        return Err(format!("{path}:{line}:{col}: decorators are not supported"));
    }
    let semantic = SemanticBuilder::new()
        .with_check_syntax_error(true)
        .with_excess_capacity(2.0)
        .with_enum_eval(true)
        .build(&program);
    if let Some(d) = semantic.diagnostics.errors().next() {
        return Err(render(path, source, d));
    }
    if !ts {
        return Ok(source.to_owned());
    }
    let options = TransformOptions::from_target("esnext").map_err(|e| format!("oxc: {e}"))?;
    let scoping = semantic.semantic.into_scoping();
    let ret = Transformer::new(&alloc, std::path::Path::new(path), &options)
        .build_with_scoping(scoping, &mut program);
    if let Some(d) = ret.diagnostics.errors().next() {
        return Err(render(path, source, d));
    }
    Ok(Codegen::new().build(&program).code)
}

/// The first decorator's span.
struct FirstDecorator(Option<Span>);

impl<'a> Visit<'a> for FirstDecorator {
    fn visit_decorator(&mut self, it: &Decorator<'a>) {
        self.0.get_or_insert(it.span);
    }
}

/// `<path>:<line>:<column>: <message>`, at the diagnostic's first (primary, if any) label.
fn render(path: &str, source: &str, d: &OxcDiagnostic) -> String {
    let label = d
        .labels
        .iter()
        .find(|l| l.primary())
        .or_else(|| d.labels.first());
    match label {
        Some(l) => {
            let (line, col) = line_col(source, l.offset());
            format!("{path}:{line}:{col}: {}", d.message)
        }
        None => format!("{path}: {}", d.message),
    }
}

/// The 1-based line and column (in characters) of byte `offset` in `source`.
fn line_col(source: &str, offset: u32) -> (usize, usize) {
    let mut end = (offset as usize).min(source.len());
    while !source.is_char_boundary(end) {
        end -= 1;
    }
    let before = &source[..end];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, col)
}

/// [`transpile`]'s results on disk (`<data>/cache/ext-js`), each at
/// `<sha256(oxc version, path, source)>.js`. Content-addressed, so nothing is ever invalidated;
/// the directory is not exported and may be deleted at any time. Errors are not cached.
pub struct TranspileCache {
    dir: PathBuf,
    #[cfg(feature = "test-hooks")]
    transpiled: std::sync::atomic::AtomicUsize,
}

impl TranspileCache {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            #[cfg(feature = "test-hooks")]
            transpiled: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// [`transpile`]`(path, source)`, from the cache when it holds it. A cache that cannot be
    /// read or written only costs the work again.
    pub fn get(&self, path: &str, source: &str) -> Result<String, String> {
        let file = self.dir.join(format!("{}.js", key(path, source)));
        if let Ok(js) = std::fs::read_to_string(&file) {
            return Ok(js);
        }
        #[cfg(feature = "test-hooks")]
        self.transpiled
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let js = transpile(path, source)?;
        if let Err(e) = self.store(&file, &js) {
            log::warn!(target: "pidroid::ext", "transpile cache: {e}");
        }
        Ok(js)
    }

    /// Test-only: how many times [`get`](Self::get) called [`transpile`].
    #[cfg(feature = "test-hooks")]
    pub fn debug_transpiled(&self) -> usize {
        self.transpiled.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Writes `js` to `file` through a temporary file and a rename, so a reader never sees a
    /// partial entry.
    fn store(&self, file: &std::path::Path, js: &str) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir)?;
        std::io::Write::write_all(&mut tmp, js.as_bytes())?;
        tmp.persist(file).map_err(|e| e.error)?;
        Ok(())
    }
}

/// The cache key: SHA-256 over the oxc version, the path and the source, each length-prefixed.
fn key(path: &str, source: &str) -> String {
    let mut h = Sha256::new();
    for part in [OXC_VERSION, path, source] {
        h.update((part.len() as u64).to_be_bytes());
        h.update(part.as_bytes());
    }
    h.finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
