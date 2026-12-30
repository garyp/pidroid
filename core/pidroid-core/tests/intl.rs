//! `Intl` audit: every member `runtime-js/scripts/intl-audit.mjs` looks for must work (en-US) once
//! the agent bundle is loaded, natively or through `runtime-js/src/intl-polyfill.ts`.

use std::collections::HashMap;
use std::time::Duration;

use pidroid_core::runtime::{AgentChunks, NoModules, RuntimeHandle, RuntimeLimits};
use serde_json::Value;

const DIST: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../runtime-js/dist");

/// Minimal en-US smoke call per audited member; each must give a non-empty string or a number.
fn smoke(member: &str) -> Option<&'static str> {
    Some(match member {
        "Intl.Collator" => r#"new Intl.Collator("en-US").compare("a", "b")"#,
        "Intl.DateTimeFormat" => r#"new Intl.DateTimeFormat("en-US").format(new Date(0))"#,
        "Intl.DisplayNames" => r#"new Intl.DisplayNames("en-US", { type: "region" }).of("US")"#,
        "Intl.ListFormat" => r#"new Intl.ListFormat("en-US").format(["a", "b", "c"])"#,
        "Intl.Locale" => r#"new Intl.Locale("en-US").toString()"#,
        "Intl.NumberFormat" => r#"new Intl.NumberFormat("en-US").format(1234.5)"#,
        "Intl.PluralRules" => r#"new Intl.PluralRules("en-US").select(1)"#,
        "Intl.RelativeTimeFormat" => r#"new Intl.RelativeTimeFormat("en-US").format(-1, "day")"#,
        "Intl.Segmenter" => {
            r#"[...new Intl.Segmenter("en-US", { granularity: "word" }).segment("hello world")].length"#
        }
        "Intl.getCanonicalLocales" => r#"Intl.getCanonicalLocales("en-us")[0]"#,
        "Intl.supportedValuesOf" => r#"Intl.supportedValuesOf("calendar").length"#,
        "Intl[" => r#"new Intl["NumberFormat"]("en-US").format(1)"#,
        "new Intl." => r#"new Intl.NumberFormat("en-US").format(1234.5)"#,
        ".toLocaleString(" => r#"new Date(0).toLocaleString("en-US")"#,
        ".toLocaleDateString(" => r#"new Date(0).toLocaleDateString("en-US")"#,
        ".toLocaleTimeString(" => r#"new Date(0).toLocaleTimeString("en-US")"#,
        ".localeCompare(" => r#""a".localeCompare("b")"#,
        ".toLocaleUpperCase(" => r#""a".toLocaleUpperCase("en-US")"#,
        ".toLocaleLowerCase(" => r#""A".toLocaleLowerCase("en-US")"#,
        _ => return None,
    })
}

#[tokio::test]
async fn intl_members_work() {
    let usage_path = format!("{DIST}/intl-usage.json");
    let usage = std::fs::read_to_string(&usage_path).unwrap_or_else(|e| {
        panic!(
            "{usage_path} is missing ({e}). It is a build artefact; run \
             `cd runtime-js && npm run build && npm run intl-audit` first."
        )
    });
    let usage: Value = serde_json::from_str(&usage).unwrap();
    let members = usage["members"].as_object().expect("members object");
    assert!(!members.is_empty(), "audit listed no members");

    // One runtime and one load of the 3.4 MB bundle for every member (a runtime per member spent
    // about 0.8 s each on the load); each smoke call is its own module, so one that throws leaves
    // the others unaffected.
    // The entry's source; its chunks from source too (the audit covers every chunk).
    let (entry, chunks) = pidroid_core::jsbuild::test_support::base_sources()
        .expect("the base builds (the real tree is needed)");
    let rt = RuntimeHandle::spawn_with_modules(
        RuntimeLimits::default(),
        HashMap::new(),
        std::sync::Arc::new(AgentChunks::from_source(NoModules, chunks)),
    )
    .unwrap();
    rt.load_module("agent", entry).await.unwrap();
    let mut failures = Vec::new();
    for (i, member) in members.keys().enumerate() {
        let Some(expr) = smoke(member) else {
            failures.push(format!("{member}: no smoke call defined in tests/intl.rs"));
            continue;
        };
        let module = format!("smoke{i}");
        rt.load_module(
            &module,
            format!("export async function f(){{ return {expr}; }}"),
        )
        .await
        .unwrap();
        let out = tokio::time::timeout(Duration::from_secs(5), rt.call(&module, "f", "[]".into()))
            .await
            .expect("smoke call timed out");
        match out {
            Err(e) => failures.push(format!("{member}: `{expr}` threw {e:?}")),
            Ok(json) => match serde_json::from_str::<Value>(&json.json) {
                Ok(Value::String(s)) if !s.is_empty() => {}
                Ok(Value::Number(_)) => {}
                other => failures.push(format!("{member}: `{expr}` gave {other:?}")),
            },
        }
    }
    assert!(
        failures.is_empty(),
        "unsupported Intl members:\n{}",
        failures.join("\n")
    );
}

/// `Intl` in the runtime, over the engine's zone natives and the phone's zone (`TZ` here; nextest runs each test in a
/// process of its own). `toLocaleString`'s output is what dayjs hands back to `Date`, so QuickJS has to parse it.
#[tokio::test]
async fn intl_knows_the_phones_zone() {
    std::env::set_var("TZ", "Europe/Berlin");
    let (entry, chunks) = pidroid_core::jsbuild::test_support::base_sources()
        .expect("the base builds (the real tree is needed)");
    let rt = RuntimeHandle::spawn_with_modules(
        RuntimeLimits::default(),
        HashMap::new(),
        std::sync::Arc::new(AgentChunks::from_source(NoModules, chunks)),
    )
    .unwrap();
    rt.load_module("agent", entry).await.unwrap();
    let probe = r#"export async function f() {
        const d = new Date(Date.UTC(2027, 2, 28, 1, 30));
        const tokyo = d.toLocaleString("en-US", { timeZone: "Asia/Tokyo" });
        let unknown;
        try { new Intl.DateTimeFormat("en-US", { timeZone: "Mars/Olympus" }); } catch (e) { unknown = e.name; }
        return [
            Intl.DateTimeFormat().resolvedOptions().timeZone,
            d.getTimezoneOffset(),
            tokyo,
            new Date(tokyo).getHours(),
            unknown,
            Intl.supportedValuesOf("timeZone").includes("Asia/Tokyo"),
            new Intl.DateTimeFormat("en-US", { timeZone: "+0530" }).resolvedOptions().timeZone,
            new Date(8.64e15).toLocaleDateString("en-US"),
            ["systemZone", "zoneInfo", "zoneNames"].filter((k) => k in globalThis.__native),
        ];
    }"#;
    rt.load_module("probe", probe.to_string()).await.unwrap();
    let out = rt.call("probe", "f", "[]".into()).await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&out.json).unwrap(),
        serde_json::json!([
            "Europe/Berlin",
            -120,
            "3/28/2027, 10:30:00 AM",
            10,
            "RangeError",
            true,
            "+05:30",
            "9/13/275760",
            []
        ])
    );
}
