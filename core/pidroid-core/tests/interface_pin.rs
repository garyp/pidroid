//! The interface between the core and PiDroid's JavaScript: an integer
//! ([`INTERFACE_VERSION`], also `runtime-js/src/interface-version.ts`) and a pin that fails when
//! the interface changes without it being bumped.
//!
//! The pin (`interface.pin`) is the lowercase hex SHA-256 of this text:
//!
//! ```text
//! host:<the sorted host-function names the core passes in Start.host, joined by ",">\n
//! RuntimeCore:<normalized source>\n
//! RuntimeChild:<normalized source>\n
//! WireModule:<normalized source>\n
//! WireRuntimeError:<normalized source>\n
//! ```
//!
//! A type's source is its `pub enum Name { ... }` item in `core/runtime/src/wire.rs`, with the
//! `#[...]` attribute lines directly above it. Normalizing ([`normalize`]) removes every `//`
//! comment (to the end of its line, doc comments included) and then every whitespace character,
//! so reformatting or rewording a comment keeps the pin, and any other edit (a variant, a field,
//! a type, a derive, a serde attribute) changes it. The types hold no `//` inside a string.

use crate::common;

use common::{test_config, within};
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::jsbuild::RETIRED_HOST_FUNCTIONS;
use pidroid_core::waker::RecordingPlatform;
use pidroid_runtime::bundle::INTERFACE_VERSION;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::Path;
use test_support::ScriptedServer;

const WIRE_TYPES: [&str; 4] = [
    "RuntimeCore",
    "RuntimeChild",
    "WireModule",
    "WireRuntimeError",
];

/// `src` without its `//` comments and whitespace.
fn normalize(src: &str) -> String {
    src.lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<String>()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// The source of `pub enum name`, from the `#[...]` lines above it to its closing brace.
fn type_source(wire: &str, name: &str) -> String {
    let lines: Vec<&str> = wire.lines().collect();
    let head = format!("pub enum {name} {{");
    let at = lines
        .iter()
        .position(|l| l.trim() == head)
        .unwrap_or_else(|| panic!("no `{head}` in wire.rs"));
    let mut start = at;
    // Walk up over the attributes and doc comments directly above the item.
    while start > 0 {
        let above = lines[start - 1].trim();
        if above.starts_with("#[") || above.starts_with("///") {
            start -= 1;
        } else {
            break;
        }
    }
    let mut depth = 0i32;
    let mut end = at;
    for (i, line) in lines.iter().enumerate().skip(at) {
        let code = line.split("//").next().unwrap_or("");
        depth += code.matches('{').count() as i32 - code.matches('}').count() as i32;
        if depth == 0 {
            end = i;
            break;
        }
    }
    lines[start..=end].join("\n")
}

fn pinned_text(host: &[String], wire: &str) -> String {
    let mut text = format!("host:{}\n", host.join(","));
    for name in WIRE_TYPES {
        text += &format!("{name}:{}\n", normalize(&type_source(wire, name)));
    }
    text
}

fn hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

async fn host_names(dir: &Path, server: &ScriptedServer) -> Vec<String> {
    let app = App::new(AppConfig::new(
        test_config(dir, &server.origin()),
        RecordingPlatform::new(),
    ));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let names = app
        .with_agent(async |a| a.debug_host_names().await)
        .await
        .unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
    names
}

#[tokio::test]
async fn host_list_and_wire_types_are_pinned() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![])]).await;
    let dir = tempfile::tempdir().unwrap();
    let names = host_names(dir.path(), &server).await;
    assert!(!names.is_empty(), "no host functions");
    let wire = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../runtime/src/wire.rs"),
    )
    .unwrap();
    let got = hex(&pinned_text(&names, &wire));
    let pin =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/interface.pin"))
            .unwrap();
    assert_eq!(
        pin.trim(),
        got,
        "the host-function list or a wire type changed: bump INTERFACE_VERSION in \
         core/runtime/src/bundle.rs and runtime-js/src/interface-version.ts, then update \
         interface.pin to {got}"
    );
}

/// The smoke suite probes one function per host-function group (`jsbuild::candidate::HOST_GROUPS`):
/// a group the host table gains must be added there and in `runtime-js/src/smoke.ts` (`PROBES`), or the candidate
/// pipeline would not exercise it.
#[tokio::test]
async fn smoke_host_groups_cover_the_host_table() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![])]).await;
    let dir = tempfile::tempdir().unwrap();
    let names = host_names(dir.path(), &server).await;
    // The group of a name is what precedes its first `_`; `skill_propose` belongs with the other skills functions.
    fn group(n: &str) -> &str {
        match n.split('_').next().unwrap() {
            "skill" => "skills",
            g => g,
        }
    }
    let mut groups: Vec<&str> = names.iter().map(|n| group(n)).collect();
    groups.sort();
    groups.dedup();
    let mut known: Vec<&str> = pidroid_core::jsbuild::candidate::HOST_GROUPS.to_vec();
    known.sort();
    assert_eq!(
        groups, known,
        "the host table's groups and the smoke suite's differ (names: {names:?})"
    );
}

/// PiDroid's shipped code names no retired host function: an edited copy of such a file would be set aside.
#[test]
fn shipped_code_names_no_retired_host_function() {
    let mut dirs = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/src")];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            for name in RETIRED_HOST_FUNCTIONS {
                assert!(!text.contains(name), "{}: {name}", path.display());
            }
        }
    }
}

/// Every host function any release has had is listed in `host_functions.txt`. One the table has lost is listed in
/// [`RETIRED_HOST_FUNCTIONS`], so that an update sets aside the user's edits that call it.
#[tokio::test]
async fn removed_host_functions_are_listed_as_retired() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![])]).await;
    let dir = tempfile::tempdir().unwrap();
    let names = host_names(dir.path(), &server).await;
    let ever: BTreeSet<&str> = include_str!("host_functions.txt").lines().collect();
    let have: BTreeSet<&str> = names.iter().map(String::as_str).collect();
    let retired: BTreeSet<&str> = RETIRED_HOST_FUNCTIONS.iter().copied().collect();
    assert_eq!(
        have.intersection(&retired).collect::<Vec<_>>(),
        Vec::<&&str>::new(),
        "a retired host function is back"
    );
    assert_eq!(
        have.union(&retired).copied().collect::<BTreeSet<_>>(),
        ever,
        "add a new host function to tests/host_functions.txt; add a removed or renamed one to \
         RETIRED_HOST_FUNCTIONS (src/jsbuild/host_compat.rs) and keep it in the file"
    );
}

#[test]
fn versions_agree() {
    let ts = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/src/interface-version.ts"),
    )
    .unwrap();
    let n: u32 = ts
        .split("INTERFACE_VERSION")
        .nth(1)
        .and_then(|r| r.split('=').nth(1))
        .and_then(|r| r.split(';').next())
        .and_then(|r| r.trim().parse().ok())
        .expect("`export const INTERFACE_VERSION = <n>;` in interface-version.ts");
    assert_eq!(n, INTERFACE_VERSION);
}

#[test]
fn normalize_ignores_comments_and_whitespace() {
    assert_eq!(
        normalize("pub enum A {\n    /// doc\n    B { x: u8 }, // note\n}"),
        "pubenumA{B{x:u8},}"
    );
}
