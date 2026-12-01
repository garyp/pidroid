//! Plan 2a Task 5: TypeScript to JavaScript with oxc, and the transpile cache.

use pidroid_core::ext::transpile::OXC_VERSION;
use pidroid_core::ext::{transpile, TranspileCache};
use rquickjs::{Context, Function, Module, Runtime};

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
    let cache = TranspileCache::new(dir.path().join("cache/ext-js"));
    let src = "export const f = (x: number): number => x + 1;";
    let first = cache.get("index.ts", src).unwrap();
    assert_eq!(cache.debug_transpiled(), 1);
    assert_eq!(cache.get("index.ts", src).unwrap(), first);
    assert_eq!(cache.debug_transpiled(), 1, "the second get hits the cache");
    // A fresh cache over the same directory still hits.
    let again = TranspileCache::new(dir.path().join("cache/ext-js"));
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
