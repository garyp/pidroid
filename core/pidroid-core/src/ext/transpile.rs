//! TypeScript to JavaScript for installed extensions (spec §7.2; plan 2a Task 5), with oxc, and
//! a content-addressed cache of the result.
//!
//! [`transpile`] follows oxc's own example (`oxc_transformer/examples/transformer.rs`, 0.158.0):
//! `Parser` → `SemanticBuilder::build` → `Transformer::build_with_scoping` → `Codegen`, with
//! `TransformOptions::from_target("esnext")`, which lowers no syntax: only the TypeScript is
//! stripped. QuickJS then runs the output as an ES module.
//!
//! oxc's parser, visitors, semantic analysis, transformer and printer all recurse over the
//! syntax tree, with no depth limit; a stack overflow aborts the process. So every transpile
//! runs on its own thread with a large, lazily committed stack ([`STACK_BYTES`]), sized from
//! measurements of the deepest input a snapshot file can hold (512 KiB, [`MAX_FILE_BYTES`]):
//! release builds needed at most 512 MiB (524,288 unclosed `(`, `[` or `{`); chains such as
//! `!!!…x`, `1+1+…`, `x=x=…`, `a.b.b…`, `` `${`${… ``, `A<A<…>>` and `x?1:x?1:…` at most
//! 256 MiB; unoptimized builds (tests) up to four times as much. [`MAX_NESTING`] refuses
//! plainly deep bracket nesting before oxc sees it.
//!
//! [`MAX_FILE_BYTES`]: super::snapshot::MAX_FILE_BYTES

use std::path::PathBuf;

use oxc::allocator::Allocator;
use oxc::ast::ast::Decorator;
use oxc::ast_visit::Visit;
use oxc_codegen::Codegen;
use oxc::diagnostics::OxcDiagnostic;
use oxc::parser::Parser;
use oxc::semantic::SemanticBuilder;
use oxc::span::{SourceType, Span};
use oxc::transformer::{TransformOptions, Transformer};
use sha2::{Digest, Sha256};

/// The transpile thread's stack: twice the deepest measured need (module doc).
#[cfg(not(debug_assertions))]
pub const STACK_BYTES: usize = 1 << 30;
/// The transpile thread's stack: unoptimized frames are larger (module doc).
#[cfg(debug_assertions)]
pub const STACK_BYTES: usize = 4 << 30;

/// The deepest bracket nesting (`(`, `[`, `{`, counted over the raw text) a file may have.
/// Real code stays far below it; a file above it is refused before oxc runs. Brackets inside
/// strings and comments count too, so this is a fast refusal, not the bound: the stack is.
pub const MAX_NESTING: usize = 1000;

/// The longest message of a transpile error, in characters.
pub const MAX_ERROR_CHARS: usize = 300;

/// What the cache key's output depends on besides oxc: this file's options and checks. Change
/// it whenever [`transpile`]'s output or checks change.
const TRANSPILE_SCHEME: &str = "pidroid-ext-js/1 esnext no-decorators";

/// The oxc release in `core/Cargo.toml` (`tests/ext_transpile.rs` checks it against
/// `Cargo.lock`). Part of the cache key, so an upgrade never serves an older oxc's output.
pub const OXC_VERSION: &str = "0.158.0";

/// `source`, the file at `path` (relative, as in a snapshot), as JavaScript: a `.ts` file with
/// its types stripped (`import type` and type-only specifiers removed; `enum` and `namespace`
/// compiled); a `.js` or `.mjs` file parsed and returned unchanged. Every file is an ES module.
/// The first parser, semantic or transformer error is the error, as `<path>:<line>:<column>:
/// <message>` (the message cut to [`MAX_ERROR_CHARS`]); decorators are refused (QuickJS has
/// none, and oxc leaves them at `esnext`), and so is nesting deeper than [`MAX_NESTING`].
///
/// Runs on a new thread with a [`STACK_BYTES`] stack and waits for it; a thread that cannot
/// start or that panics is an error.
pub fn transpile(path: &str, source: &str) -> Result<String, String> {
    let nesting = max_nesting(source);
    if nesting > MAX_NESTING {
        return Err(format!(
            "{path}: brackets nested {nesting} deep; at most {MAX_NESTING}"
        ));
    }
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .name("pidroid-transpile".into())
            .stack_size(STACK_BYTES)
            .spawn_scoped(scope, || transpile_here(path, source))
            .map_err(|e| format!("{path}: the transpiler could not start: {e}"))?;
        worker
            .join()
            .unwrap_or_else(|_| Err(format!("{path}: the transpiler failed")))
    })
}

/// The deepest nesting of `(`, `[` and `{` in `source`, read as raw bytes.
fn max_nesting(source: &str) -> usize {
    let (mut depth, mut max) = (0usize, 0usize);
    for b in source.bytes() {
        match b {
            b'(' | b'[' | b'{' => {
                depth += 1;
                max = max.max(depth);
            }
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    max
}

/// [`transpile`], on the calling thread's stack.
fn transpile_here(path: &str, source: &str) -> Result<String, String> {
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

/// `<path>:<line>:<column>: <message>`, at the diagnostic's first (primary, if any) label,
/// the message cut to [`MAX_ERROR_CHARS`].
fn render(path: &str, source: &str, d: &OxcDiagnostic) -> String {
    let mut message: String = d.message.chars().take(MAX_ERROR_CHARS).collect();
    if message.len() < d.message.len() {
        message.push('…');
    }
    let label = d
        .labels
        .iter()
        .find(|l| l.primary())
        .or_else(|| d.labels.first());
    match label {
        Some(l) => {
            let (line, col) = line_col(source, l.offset());
            format!("{path}:{line}:{col}: {message}")
        }
        None => format!("{path}: {message}"),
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

/// The cache key: SHA-256 over the scheme, the oxc version, the path and the source, each
/// length-prefixed.
fn key(path: &str, source: &str) -> String {
    let mut h = Sha256::new();
    for part in [TRANSPILE_SCHEME, OXC_VERSION, path, source] {
        h.update((part.len() as u64).to_be_bytes());
        h.update(part.as_bytes());
    }
    h.finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
