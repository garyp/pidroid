//! Plan 2a Task 5: TypeScript to JavaScript with oxc, in the converter's child process, and
//! the transpile cache.

use std::sync::Arc;
use std::time::Duration;

use pidroid_core::convert::{ChildRunner, ConvertError, Converter, Op};
use pidroid_core::ext::transpile::OXC_VERSION;
use pidroid_core::ext::{TranspileCache, TranspileError};
use rquickjs::{Context, Function, Module, Runtime};

fn runner() -> ChildRunner {
    ChildRunner::new(env!("CARGO_BIN_EXE_pidroid-convert"))
}

/// [`pidroid_core::ext::transpile`] through the desktop child.
fn transpile(path: &str, source: &str) -> Result<String, String> {
    pidroid_core::ext::transpile(&runner(), path, source).map_err(|e| e.to_string())
}

/// Evaluates `js` as an ES module and calls its export `name` with `arg`.
fn call_export(js: &str, name: &str, arg: i32) -> i32 {
    let rt = Runtime::new().unwrap();
    let ctx = Context::full(&rt).unwrap();
    ctx.with(|ctx| {
        let (m, p) = Module::declare(ctx.clone(), "index.js", js)
            .unwrap()
            .eval()
            .unwrap_or_else(|e| panic!("{e}: {js}"));
        p.finish::<()>().unwrap();
        let f: Function = m.get(name).unwrap();
        f.call((arg,)).unwrap()
    })
}

#[test]
fn strips_types_only() {
    let js = transpile(
        "index.ts",
        "export const f = (x: number): number => x + 1; interface I {}",
    )
    .unwrap();
    assert!(!js.contains("number") && !js.contains("interface"), "{js}");
    assert_eq!(call_export(&js, "f", 1), 2);

    let src = "export const f = (x) => x + 1; // unchanged\n";
    assert_eq!(transpile("index.js", src).unwrap(), src);
    assert_eq!(transpile("lib/a.mjs", src).unwrap(), src);
}

#[test]
fn removes_type_imports_and_compiles_enums_and_namespaces() {
    let js = transpile(
        "index.ts",
        r#"import type { A } from "./a.ts";
import { type B, c } from "./c.ts";
enum Color { Red, Green = 5 }
namespace N { export const k = 2; }
export const f = (x: number): number => x + Color.Green + N.k + c;
"#,
    )
    .unwrap();
    assert!(!js.contains("./a.ts") && !js.contains("B"), "{js}");
    assert!(js.contains("\"./c.ts\""), "{js}");
    // Without the import, the enum and the namespace must still run.
    let js = transpile(
        "index.ts",
        "enum Color { Red, Green = 5 }\nnamespace N { export const k = 2; }\n\
         export const f = (x: number): number => x + Color.Green + N.k;",
    )
    .unwrap();
    assert_eq!(call_export(&js, "f", 1), 8);
}

#[test]
fn refuses_decorators() {
    let e = transpile("a/x.ts", "function d(t: any) {}\n@d class C {}\nexport {};").unwrap_err();
    assert!(e.starts_with("a/x.ts:2:"), "{e}");
    assert!(e.contains("decorators"), "{e}");
}

#[test]
fn reports_syntax_errors_with_line() {
    let e = transpile("index.ts", "let x: = 1;").unwrap_err();
    assert!(e.contains("index.ts:1"), "{e}");
    let e = transpile("lib.js", "export const a = 1;\nlet y = ;").unwrap_err();
    assert!(e.contains("lib.js:2"), "{e}");
    // Semantic errors too: a redeclared binding.
    let e = transpile("index.ts", "let a = 1;\nlet a = 2;").unwrap_err();
    assert!(
        e.starts_with("index.ts:") && e.contains("already been declared"),
        "{e}"
    );
    assert!(transpile("x.json", "{}").is_err());
}

#[test]
fn cache_hits_by_content() {
    let dir = tempfile::tempdir().unwrap();
    let cache = TranspileCache::new(dir.path().join("cache/ext-js"), Arc::new(runner()));
    let src = "export const f = (x: number): number => x + 1;";
    let first = cache.get("index.ts", src).unwrap();
    assert_eq!(cache.debug_transpiled(), 1);
    assert_eq!(cache.get("index.ts", src).unwrap(), first);
    assert_eq!(cache.debug_transpiled(), 1, "the second get hits the cache");
    // A fresh cache over the same directory still hits.
    let again = TranspileCache::new(
        dir.path().join("cache/ext-js"),
        Arc::new(ChildRunner::new("/nonexistent/pidroid-convert")),
    );
    assert_eq!(again.get("index.ts", src).unwrap(), first);
    assert_eq!(again.debug_transpiled(), 0);
    // A changed source, or the same source at another path, is transpiled.
    cache.get("index.ts", &format!("{src}\n")).unwrap();
    assert_eq!(cache.debug_transpiled(), 2);
    cache.get("other.ts", src).unwrap();
    assert_eq!(cache.debug_transpiled(), 3);
    // Errors are not cached.
    assert!(cache.get("index.ts", "let x: = 1;").is_err());
    assert!(cache.get("index.ts", "let x: = 1;").is_err());
    assert_eq!(cache.debug_transpiled(), 5);
}

/// The cache key's oxc version is the one built.
#[test]
fn oxc_version_matches_the_lock_file() {
    let lock = include_str!("../../Cargo.lock");
    let want = format!("name = \"oxc\"\nversion = \"{OXC_VERSION}\"\n");
    assert!(lock.contains(&want), "Cargo.lock has no oxc {OXC_VERSION}");
}

/// Review I1: oxc recurses without a depth limit, so deep input can overflow the transpile
/// thread's stack, which aborts the process it runs in: the converter's, never this one. Every
/// case returns (Ok, or Err for a refusal or a crashed converter), and this process goes on.
#[test]
fn deep_input_never_aborts() {
    let returns = |what: &str, src: String| {
        let r = transpile("deep.ts", &src);
        eprintln!(
            "{what}: {:?}",
            r.as_ref()
                .map(String::len)
                .map_err(|e| e.chars().take(100).collect::<String>())
        );
        r
    };
    // Plain bracket nesting is refused before the converter runs.
    let e = returns(
        "10k parens",
        format!(
            "export const a = {}1{};",
            "(".repeat(10_000),
            ")".repeat(10_000)
        ),
    )
    .unwrap_err();
    assert!(e.contains("nested 10000 deep"), "{e}");
    // A 200k-term chain, and the deepest a 512 KiB file can get: brackets hidden from the
    // nesting count by strings with closing brackets, unary and assignment chains. Ok, or an
    // error when the converter's stack overflows.
    let _ = returns(
        "200k terms",
        format!("export const a = 1{};", "+1".repeat(200_000)),
    );
    let crashed = returns("hidden nesting", "(\")\"".repeat(131_072)).unwrap_err();
    assert!(crashed.contains("the transpiler stopped"), "{crashed}");
    let _ = returns(
        "unary chain",
        format!("export const a = {}x;", "!".repeat(524_000)),
    );
    let _ = returns(
        "assignment chain",
        format!("let x; export const a = {}0;", "x=".repeat(262_000)),
    );
    // This process is still here, and the converter still works.
    assert_eq!(
        transpile("ok.ts", "export const a: number = 1;")
            .unwrap()
            .trim(),
        "export const a = 1;"
    );
}

#[test]
fn converter_failures_are_errors() {
    let missing = ChildRunner::new("/nonexistent/pidroid-convert");
    let e = pidroid_core::ext::transpile(&missing, "index.ts", "let x = 1;").unwrap_err();
    assert!(matches!(e, TranspileError::Refused(_)), "{e:?}");
    assert!(e.to_string().starts_with("index.ts: "), "{e}");
    let e = transpile("index.ts", &"x".repeat(512 * 1024 + 1)).unwrap_err();
    assert!(e.contains("at most 524288"), "{e}");
}

#[test]
fn error_messages_are_capped() {
    // An unterminated string whose text oxc may quote in its message.
    let e = transpile("index.ts", &format!("let x = 1 {}", "x".repeat(5_000))).unwrap_err();
    assert!(e.chars().count() < 400, "{} chars", e.chars().count());
}

/// Task 7 carry-over: a path over the cap is refused in core, and the desktop child refuses
/// transpile input over its cap instead of converting a cut source.
#[test]
fn oversize_paths_and_inputs_are_refused() {
    use pidroid_convert_wire::{transpile_input, Op, MAX_TRANSPILE_PATH, MAX_TRANSPILE_SOURCE};
    use pidroid_core::convert::Converter;
    let long = format!("{}.ts", "a".repeat(MAX_TRANSPILE_PATH));
    let e = transpile(&long, "let x = 1;").unwrap_err();
    assert!(
        e.contains(&format!("over {MAX_TRANSPILE_PATH} bytes")),
        "{e}"
    );

    // Straight to the child, past core's checks: a source one byte over the input cap.
    let input = transpile_input(
        "index.ts",
        &"x".repeat(MAX_TRANSPILE_PATH + MAX_TRANSPILE_SOURCE),
    );
    let out = runner().run(
        Op::Transpile { max_out: 1 << 20 },
        &input,
        1 << 21,
        std::time::Duration::from_secs(10),
    );
    let e = out.unwrap_err().to_string();
    assert!(e.contains("input over"), "{e}");
}

/// A converter that always fails with its error.
struct Failing(ConvertError);

impl Converter for Failing {
    fn run(&self, _: Op, _: &[u8], _: usize, _: Duration) -> Result<Vec<u8>, ConvertError> {
        Err(self.0.clone())
    }
}

/// A busy, timed-out or crashed converter is `Unavailable` (worth asking again: fix wave item
/// 1); one that reports a failure is `Refused`. The cache asks a busy converter twice.
#[test]
fn converter_errors_are_typed() {
    for (error, busy) in [
        (ConvertError::Busy, Some(true)),
        (ConvertError::Timeout, Some(false)),
        (ConvertError::Crashed("x".into()), Some(false)),
        (ConvertError::Failed("x".into()), None),
    ] {
        let e = pidroid_core::ext::transpile(&Failing(error.clone()), "a.ts", "1").unwrap_err();
        match (busy, &e) {
            (Some(b), TranspileError::Unavailable { busy, .. }) => assert_eq!(*busy, b, "{error}"),
            (None, TranspileError::Refused(_)) => {}
            _ => panic!("{error}: {e:?}"),
        }
        assert!(e.to_string().starts_with("a.ts: "), "{e}");
    }
    let dir = tempfile::tempdir().unwrap();
    let cache = TranspileCache::new(
        dir.path().to_path_buf(),
        Arc::new(Failing(ConvertError::Busy)),
    );
    assert!(cache.get("a.ts", "1").is_err());
    assert_eq!(cache.debug_transpiled(), 2, "one retry");
    let cache = TranspileCache::new(
        dir.path().to_path_buf(),
        Arc::new(Failing(ConvertError::Timeout)),
    );
    assert!(cache.get("a.ts", "1").is_err());
    assert_eq!(
        cache.debug_transpiled(),
        2,
        "a timeout is asked again at once"
    );
}

/// A converter whose calls fail with `error` the first `fails` times, then transpile.
struct FailsThenWorks {
    error: ConvertError,
    fails: usize,
    calls: std::sync::atomic::AtomicUsize,
}

impl Converter for FailsThenWorks {
    fn run(&self, op: Op, input: &[u8], l: usize, t: Duration) -> Result<Vec<u8>, ConvertError> {
        let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if n < self.fails {
            return Err(self.error.clone());
        }
        runner().run(op, input, l, t)
    }
}

/// Two timeouts in a row are `FailedTwice` (refused, except by a re-test: fix wave M4).
#[test]
fn timeout_twice_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let conv = Arc::new(Failing(ConvertError::Timeout));
    let cache = TranspileCache::new(dir.path().to_path_buf(), conv);
    match cache.get("a.ts", "1") {
        Err(TranspileError::FailedTwice(m)) => {
            assert!(
                m.ends_with("transpiling took too long (twice in a row)"),
                "{m}"
            )
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(cache.debug_transpiled(), 2);
}

#[test]
fn crash_once_is_retried() {
    let dir = tempfile::tempdir().unwrap();
    let conv = Arc::new(FailsThenWorks {
        error: ConvertError::Crashed("x".into()),
        fails: 1,
        calls: Default::default(),
    });
    let cache = TranspileCache::new(dir.path().to_path_buf(), conv);
    assert!(cache.get("a.ts", "1").is_ok());
    assert_eq!(cache.debug_transpiled(), 2);
}
