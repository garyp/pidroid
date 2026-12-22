//! TypeScript to JavaScript for installed extensions (spec §7.2; plan 2a Task 5), with oxc. It
//! runs here, in the converter's process, not in pidroid-core (review of Task 5): oxc's parser,
//! visitors, semantic analysis, transformer and printer all recurse over the syntax tree with no
//! depth limit, so a deep enough file overflows any stack and aborts the process, and the
//! memory a deep file takes stays outside the app.
//!
//! [`transpile`] follows oxc's own example (`oxc_transformer/examples/transformer.rs`, 0.163.0):
//! `Parser` → `SemanticBuilder::build` → `Transformer::build_with_scoping` → `Codegen`, with
//! `TransformOptions::from_target("esnext")`, which lowers no syntax: only the TypeScript is
//! stripped. QuickJS then runs the output as an ES module.
//!
//! Stack: measured on oxc 0.158 (not re-measured on 0.163, which Rolldown 1.5.1 pulls in), on the deepest input a 512 KiB file can hold, release builds needed up to
//! 512 MiB (524,288 unclosed `(`, `[` or `{`) and at most 256 MiB for chains (`!!!…x`,
//! `1+1+…`, `x=x=…`, `a.b.b…`, `` `${`${… ``, `A<A<…>>`, `x?1:…`); real code needs a few
//! hundred KiB. [`STACK_BYTES`] serves real code with a wide margin; deeper files crash this
//! process, which is the bound.

use oxc::allocator::Allocator;
use oxc::ast::ast::Decorator;
use oxc::ast_visit::Visit;
use oxc::diagnostics::OxcDiagnostic;
use oxc::parser::Parser;
use oxc::semantic::SemanticBuilder;
use oxc::span::{SourceType, Span};
use oxc::transformer::{TransformOptions, Transformer};
use oxc_codegen::Codegen;
use pidroid_convert_wire::MAX_NESTING;

/// The transpile thread's stack (lazily committed). Android's converter thread has 8 MiB.
pub const STACK_BYTES: usize = 64 << 20;

/// The longest message of a transpile error, in characters.
pub const MAX_ERROR_CHARS: usize = 300;

/// `source`, the file at `path` (relative, as in a snapshot), as JavaScript: a `.ts` file with
/// its types stripped (`import type` and type-only specifiers removed; `enum` and `namespace`
/// compiled); a `.js` or `.mjs` file parsed and returned unchanged. Every file is an ES module.
/// The first parser, semantic or transformer error is the error, as `<path>:<line>:<column>:
/// <message>` (the message cut to [`MAX_ERROR_CHARS`]); decorators are refused (QuickJS has
/// none, and oxc leaves them at `esnext`), and so is nesting deeper than [`MAX_NESTING`].
///
/// Runs on a new thread with a [`STACK_BYTES`] stack and waits for it; a thread that cannot
/// start or that panics is an error. A stack overflow aborts this (the converter's) process,
/// which its caller sees as a crash.
pub fn transpile(path: &str, source: &str) -> Result<String, String> {
    let nesting = pidroid_convert_wire::max_nesting(source);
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

/// [`transpile`], on the calling thread's stack.
fn transpile_here(path: &str, source: &str) -> Result<String, String> {
    let ts = if path.ends_with(".ts") {
        true
    } else if path.ends_with(".js") || path.ends_with(".mjs") {
        false
    } else {
        return Err(format!("{path}: not a .ts, .js or .mjs file"));
    };
    let source_type = if ts {
        SourceType::ts()
    } else {
        SourceType::mjs()
    }
    .with_module(true);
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
