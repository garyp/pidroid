//! The candidate pipeline: what runs on a staged source proposal ([`super::ProposedCommit`]) before the user
//! is asked to approve it. Only a candidate that passes reaches the approval card ([`super::card`]).
//!
//! In order, stopping at the first failure:
//!
//! 1. the candidate tree: the proposed commit's overlay applied to the base tree;
//! 2. the build and the compile ([`build_and_compile`]: Rolldown in the converter, QuickJS in a runtime child). A
//!    candidate never writes the bytecode cache: only an install does ([`super::install`]);
//! 3. the tree's static facts ([`pidroid_bundle::derive_static`]: every built-in directory is named as its
//!    `package.json`);
//! 4. the smoke suite, in a sandbox runtime child ([`SandboxRuntime`]): the candidate bundle is loaded as `agent` and
//!    its own `runSmoke` (`runtime-js/src/smoke.ts`) runs with no network, no data directory, no secrets and no host
//!    functions (the suite's recording host is JavaScript inside the sandbox), under [`CandidateEnv::boot_timeout`].
//!    The child is killed at the timeout;
//! 5. the derived facts of the booted build ([`Derived`], from its own `describeDerived()`), and the catalog guard
//!    ([`check_catalogs`]).
//!
//! The candidate is untrusted code, and so is its smoke suite (it is part of the same tree): a step the suite does not
//! report fails, and nothing here trusts a step beyond what the sandbox allows it to do. The approval card, not this
//! suite, is the user's protection; the suite is what spares them a build that does not run.

use std::sync::Arc;
use std::time::Duration;

use pidroid_bundle::Tree;
use serde::Deserialize;
use serde_json::{json, Value};

use super::derived::{check_catalogs, Derived, DerivedError, JsDerived};
use super::generations::GenerationStore;
use super::pipeline::{build_and_compile, BundleCompiler, Phase};
use super::proposal::StagedSource;
use crate::convert::Converter;
use crate::runtime::{
    BundleCode, HostTable, Message, ModuleCode, ModuleSource, SandboxError, SandboxJob,
    SandboxLimits, SandboxRuntime,
};

/// The host-function groups the smoke suite probes: the prefixes of the names the core passes in `Start.host`
/// (`core/pidroid-core/tests/interface.pin` pins that list). Each is one step, `host_<group>`, answered by the suite's
/// recording host; a group with no probe in `runtime-js/src/smoke.ts` fails its step, and `host_groups_cover_the_host_table`
/// fails when the host table gains a group this list lacks.
pub const HOST_GROUPS: [&str; 20] = [
    "broker", "codemode", "device", "diag", "ext", "fetch", "html", "image", "mcp", "redact",
    "run", "skills", "source", "sql", "surface", "time", "ui", "user", "vfs", "wake",
];

/// The steps' names, in the order the report lists them: the fixed ones, then one per host group.
const STEP_NAMES: [&str; 26] = [
    "boot",
    "turn",
    "tool_call",
    "a2ui_render",
    "tool_views",
    "builtin_names",
    "host_broker",
    "host_codemode",
    "host_device",
    "host_diag",
    "host_ext",
    "host_fetch",
    "host_html",
    "host_image",
    "host_mcp",
    "host_redact",
    "host_run",
    "host_skills",
    "host_source",
    "host_sql",
    "host_surface",
    "host_time",
    "host_ui",
    "host_user",
    "host_vfs",
    "host_wake",
];

/// Longest `detail`, in characters.
const DETAIL_CHARS: usize = 400;

/// One smoke step: its fixed name, whether it passed, and a line for the agent (the file or the reason).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SmokeStep {
    pub name: std::borrow::Cow<'static, str>,
    pub ok: bool,
    pub detail: String,
}

impl SmokeStep {
    fn fail(name: &'static str, detail: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ok: false,
            detail: cut(&detail.into()),
        }
    }
}

/// What evaluating a candidate found.
#[derive(Clone, Debug)]
pub struct CandidateReport {
    /// `Err` is the build's own text (a located syntax error, a missing import, a compile error), for the agent that
    /// edited the tree. Nothing was run then: `smoke` is empty.
    pub build: Result<(), String>,
    /// The steps, in order (stops short when the build failed). Empty after a failed build; the one failed `boot` step
    /// when the bundle did not load, did not finish in time or used too much.
    pub smoke: Vec<SmokeStep>,
    /// Set when the candidate's A2UI catalog is not the one this app draws ([`super::CATALOG_REFUSAL`]).
    pub catalog_refusal: Option<String>,
    /// The booted candidate's registry, import map, tool views and skills (kept for the install, so the new registry
    /// follows the new build).
    pub derived: Option<Derived>,
    /// Build, every smoke step and the catalog guard all passed.
    pub passed: bool,
    /// The digest of the [`super::ProposedCommit`] this candidate was made from, the generation it was built on top of and the
    /// base commit: what ties an install to the card it came from (the install checks all three).
    pub digest: [u8; 32],
    pub based_on: Option<u64>,
    pub base_commit: String,
    /// The candidate failed for a reason that is not its code (the converter was killed or timed out, the disk is full, the
    /// sandbox could not start): asking again can succeed. Never set on a report that passed.
    pub retryable: bool,
    /// The build was refused before it started, for want of memory: nothing was tried.
    pub memory_refused: bool,
    /// The candidate's bytecode. Private: see [`CandidateReport::bundle`].
    bundle: Option<Arc<BundleCode>>,
}

impl CandidateReport {
    fn failed_build(staged: &StagedSource, text: String) -> Self {
        Self {
            build: Err(text),
            smoke: Vec::new(),
            catalog_refusal: None,
            derived: None,
            passed: false,
            digest: staged.proposed.digest,
            based_on: staged.based_on,
            base_commit: staged.base_commit.clone(),
            retryable: false,
            memory_refused: false,
            bundle: None,
        }
    }

    /// A report of `staged` as the card's tests need it: `passed` or not, with these smoke steps and no bundle.
    #[cfg(test)]
    pub(crate) fn for_test(staged: &StagedSource, passed: bool, smoke: Vec<SmokeStep>) -> Self {
        Self {
            build: if passed { Ok(()) } else { Err("broken".into()) },
            smoke,
            catalog_refusal: None,
            derived: None,
            passed,
            digest: staged.proposed.digest,
            based_on: staged.based_on,
            base_commit: staged.base_commit.clone(),
            retryable: false,
            memory_refused: false,
            bundle: None,
        }
    }

    /// [`Self::for_test`] that passed, with a bundle and derived facts to install.
    #[cfg(test)]
    pub(crate) fn for_test_built(staged: &StagedSource) -> Self {
        let step = SmokeStep {
            name: "boot".into(),
            ok: true,
            detail: String::new(),
        };
        let mut report = Self::for_test(staged, true, vec![step]);
        report.bundle = Some(Arc::new(BundleCode::new(
            vec![1, 2, 3],
            vec![("chunks/a.mjs".into(), vec![4, 5])],
        )));
        report.derived = Some(Derived::default());
        report
    }

    /// The candidate's bytecode (what the install caches, and what [`run_tool_turn`] boots): only a candidate
    /// that passed has one, so an install that forgets to check `passed` cannot install a failing build.
    pub fn bundle(&self) -> Option<&Arc<BundleCode>> {
        if self.passed {
            self.bundle.as_ref()
        } else {
            None
        }
    }

    /// One text for the agent: the build's error, else each failed step, else the catalog refusal.
    pub fn failure_text(&self) -> Option<String> {
        if self.passed {
            return None;
        }
        if let Err(e) = &self.build {
            return Some(e.clone());
        }
        let mut lines: Vec<String> = self
            .smoke
            .iter()
            .filter(|s| !s.ok)
            .map(|s| format!("smoke step {}: {}", s.name, s.detail))
            .collect();
        if let Some(c) = &self.catalog_refusal {
            lines.push(c.clone());
        }
        Some(lines.join("\n"))
    }
}

/// What a candidate evaluation runs on.
pub struct CandidateEnv {
    /// Rolldown, in the converter.
    pub converter: Arc<dyn Converter>,
    /// QuickJS bytecode, in a runtime child.
    pub compiler: Arc<dyn BundleCompiler>,
    /// Where the smoke suite runs: a runtime child process on a phone (Android's isolated service), killed at the wall.
    pub sandbox: Arc<dyn SandboxRuntime>,
    /// The wall of the sandbox job, the bundle's load included. [`crate::agent::BOOT_TIMEOUT`] unless a test says
    /// otherwise.
    pub boot_timeout: Duration,
}

impl CandidateEnv {
    pub fn new(
        converter: Arc<dyn Converter>,
        compiler: Arc<dyn BundleCompiler>,
        sandbox: Arc<dyn SandboxRuntime>,
    ) -> Self {
        Self {
            converter,
            compiler,
            sandbox,
            boot_timeout: crate::agent::BOOT_TIMEOUT,
        }
    }
}

/// `s` cut to [`DETAIL_CHARS`] characters.
fn cut(s: &str) -> String {
    let s = s.trim();
    match s.char_indices().nth(DETAIL_CHARS) {
        Some((at, _)) => format!("{} […]", &s[..at]),
        None => s.to_string(),
    }
}

/// The sandbox's modules: the generated `smoke:*` modules, which import the candidate bundle as `agent` and nothing
/// else. Every other import is refused.
struct SmokeModules;

const RUN_MODULE: &str = "smoke:run";
const TOOL_MODULE: &str = "smoke:tool";

impl ModuleSource for SmokeModules {
    fn resolve(&self, base: &str, name: &str) -> Result<String, String> {
        if base.starts_with("smoke:") && name == "agent" {
            Ok(name.to_string())
        } else {
            Err("imports are not available".into())
        }
    }

    fn load(&self, name: &str) -> Result<ModuleCode, String> {
        let source = match name {
            // `describeDerived` is read here, beside the steps: one boot of the candidate answers both.
            RUN_MODULE => {
                "import { runSmoke, describeDerived } from \"agent\";\n\
                 export async function run(input) {\n\
                 \x20 const steps = await runSmoke(undefined, input);\n\
                 \x20 let derived = null;\n\
                 \x20 try { derived = describeDerived(); } catch (e) { derived = null; }\n\
                 \x20 return { steps, derived };\n\
                 }\n"
            }
            TOOL_MODULE => {
                "import { runBuiltinTool } from \"agent\";\n\
                 export function run(request) { return runBuiltinTool(request); }\n"
            }
            _ => return Err("imports are not available".into()),
        };
        Ok(ModuleCode::Source(source.to_string()))
    }
}

/// One job of the smoke suite's sandbox: the candidate bundle as `agent`, then `module`'s `run(arg)`.
async fn sandbox_run(
    env: &CandidateEnv,
    bundle: &Arc<BundleCode>,
    module: &str,
    arg: &Value,
) -> Result<Message, SandboxError> {
    let job = SandboxJob {
        host: HostTable::new(),
        modules: Arc::new(SmokeModules),
        bundle: Some(bundle.clone()),
        module: module.to_string(),
        export: "run".into(),
        args: Message::json(json!([arg]).to_string()),
        limits: SandboxLimits {
            wall: env.boot_timeout,
            ..SandboxLimits::default()
        },
    };
    env.sandbox.run(job).await
}

/// What a failed sandbox job means for the candidate, as one line for the agent.
fn sandbox_failure(e: &SandboxError) -> String {
    match e {
        SandboxError::TimedOut(s) => format!(
            "the build did not finish starting within {s} s: a module waits forever at load (an `await` that never \
             settles, or an import cycle with top-level await) or loops"
        ),
        SandboxError::Limit => "the build used too much time or memory while starting".to_string(),
        SandboxError::Js(m) => format!("the build threw while starting: {m}"),
        SandboxError::Start(m) => format!("the sandbox for the smoke suite could not start: {m}"),
    }
}

/// `describeDerived`'s and the steps' answer, as the sandbox returns it.
#[derive(Deserialize)]
struct RunOutput {
    steps: Vec<RawStep>,
    #[serde(default)]
    derived: Option<Value>,
}

#[derive(Deserialize)]
struct RawStep {
    name: String,
    ok: bool,
    #[serde(default)]
    detail: String,
}

/// The suite's report against the steps Rust expects: every expected step, in order, from what the suite said; one it
/// did not report fails (a candidate that edited the suite out does not pass it).
fn expected_steps(raw: Vec<RawStep>) -> Vec<SmokeStep> {
    STEP_NAMES
        .iter()
        .map(|&name| match raw.iter().find(|r| r.name == name) {
            Some(r) => SmokeStep {
                name: name.into(),
                ok: r.ok,
                detail: cut(&r.detail),
            },
            None => SmokeStep::fail(
                name,
                "the smoke suite did not report this step (src/smoke.ts)",
            ),
        })
        .collect()
}

/// Evaluates the candidate `staged` makes on `base` (the installed base's full tree: the overlay is whole, it carries the
/// active generation's edits, so it applies to the base and not to the current source). `store` and `base_commit` are
/// what is installed now: a proposal made against another active generation or another base build is refused before
/// anything is built ([`StagedSource::is_current`]). See the module's text for the steps. Never writes the bytecode cache
/// and never runs the candidate outside [`CandidateEnv::sandbox`].
pub async fn evaluate_candidate(
    env: &CandidateEnv,
    staged: &StagedSource,
    store: &GenerationStore,
    base_commit: &str,
    base: &Tree,
) -> CandidateReport {
    let proposed = &staged.proposed;
    // 0. The proposal still matches what is installed.
    if !staged.is_current(store, base_commit) {
        return CandidateReport::failed_build(
            staged,
            "the installed source changed since you proposed this change (another change was installed or rolled back, or PiDroid was updated), so it was not built; propose again"
                .to_string(),
        );
    }
    // 1. The candidate tree.
    let tree = match proposed.overlay.apply(base) {
        Ok(t) => t,
        Err(e) => {
            return CandidateReport::failed_build(
                staged,
                format!(
                "the edits do not apply to this version of PiDroid's source ({e}); propose again"
                ),
            )
        }
    };
    // 2. Build and compile.
    let (entry, chunks) =
        match build_and_compile(&env.converter, &env.compiler, &tree, |_: Phase| {}).await {
            Ok(built) => built,
            Err(e) => {
                let mut report = CandidateReport::failed_build(staged, e.to_string());
                report.retryable = e.retryable();
                report.memory_refused = e.refused_for_memory();
                return report;
            }
        };
    let bundle = Arc::new(BundleCode::new(entry, chunks));
    let mut report = CandidateReport {
        build: Ok(()),
        smoke: Vec::new(),
        catalog_refusal: None,
        derived: None,
        passed: false,
        digest: proposed.digest,
        based_on: staged.based_on,
        base_commit: staged.base_commit.clone(),
        retryable: false,
        memory_refused: false,
        bundle: Some(bundle.clone()),
    };
    // 3. What the tree says: each built-in directory is named as its package.json.
    let stat = match pidroid_bundle::derive_static(&tree) {
        Ok(s) => s,
        Err(e) => {
            report.smoke = vec![SmokeStep::fail("builtin_names", e.to_string())];
            return report;
        }
    };
    // 4. The smoke suite, in the sandbox.
    let input = json!({ "toolViews": stat.tool_views, "hostGroups": HOST_GROUPS });
    let answer = sandbox_run(env, &bundle, RUN_MODULE, &input).await;
    let out: RunOutput = match answer {
        Err(e) => {
            report.smoke = vec![SmokeStep::fail("boot", sandbox_failure(&e))];
            report.retryable = matches!(e, SandboxError::Start(_));
            return report;
        }
        Ok(msg) => match serde_json::from_str(&msg.json) {
            Ok(o) => o,
            Err(e) => {
                report.smoke = vec![SmokeStep::fail(
                    "boot",
                    format!("the smoke suite (src/smoke.ts runSmoke) returned something unreadable: {e}"),
                )];
                return report;
            }
        },
    };
    report.smoke = expected_steps(out.steps);
    // 5. The booted build's own description, and the catalog guard.
    let js: Option<JsDerived> = out.derived.and_then(|v| serde_json::from_value(v).ok());
    match js {
        None => {
            // `describeDerived` threw or answered something else: the `builtin_names` step says why when it threw.
            if report.smoke.iter().all(|s| s.ok) {
                report.smoke.push(SmokeStep::fail(
                    "builtin_names",
                    "describeDerived() (src/derived.ts) did not answer what PiDroid expects",
                ));
            }
        }
        Some(js) => {
            if let Err(text) = check_catalogs(&js) {
                report.catalog_refusal = Some(text);
            }
            match Derived::compute(js, stat) {
                Ok(d) => report.derived = Some(d),
                // The catalog is reported through `catalog_refusal`; the rest is the registry disagreeing with the tree.
                Err(DerivedError::Catalog(_)) => {}
                Err(DerivedError::Invalid(m)) => {
                    if let Some(step) = report.smoke.iter_mut().find(|s| s.name == "builtin_names")
                    {
                        *step = SmokeStep::fail("builtin_names", m);
                    }
                }
            }
        }
    }
    report.passed = report.smoke.iter().all(|s| s.ok)
        && report.catalog_refusal.is_none()
        && report.derived.is_some();
    report
}

/// What a faux-provider turn that called one built-in's tool got back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolTurn {
    /// The tool's result was not an error.
    pub ok: bool,
    /// The tool's result text.
    pub text: String,
}

/// Runs one turn in the candidate's sandbox in which the faux model calls `extension`'s `tool` with `args` and then
/// answers: the proof that a tool an edit added is registered and callable. The tool runs over the suite's in-memory
/// environment and recording host (no real files, no network).
pub async fn run_tool_turn(
    env: &CandidateEnv,
    bundle: &Arc<BundleCode>,
    extension: &str,
    tool: &str,
    args: Value,
) -> Result<ToolTurn, String> {
    let request = json!({ "extension": extension, "tool": tool, "args": args });
    let msg = sandbox_run(env, bundle, TOOL_MODULE, &request)
        .await
        .map_err(|e| sandbox_failure(&e))?;
    #[derive(Deserialize)]
    struct Out {
        ok: bool,
        text: String,
    }
    let out: Out = serde_json::from_str(&msg.json)
        .map_err(|e| format!("the tool turn returned something unreadable: {e}"))?;
    Ok(ToolTurn {
        ok: out.ok,
        text: out.text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_names_are_the_fixed_steps_then_one_per_host_group() {
        let fixed = [
            "boot",
            "turn",
            "tool_call",
            "a2ui_render",
            "tool_views",
            "builtin_names",
        ];
        assert_eq!(&STEP_NAMES[..fixed.len()], fixed);
        let hosts: Vec<String> = HOST_GROUPS.iter().map(|g| format!("host_{g}")).collect();
        assert_eq!(STEP_NAMES[fixed.len()..].to_vec(), hosts);
    }

    #[test]
    fn a_step_the_suite_does_not_report_fails() {
        let raw = vec![RawStep {
            name: "boot".into(),
            ok: true,
            detail: String::new(),
        }];
        let steps = expected_steps(raw);
        assert_eq!(steps.len(), STEP_NAMES.len());
        assert!(steps[0].ok);
        assert!(steps[1..]
            .iter()
            .all(|s| !s.ok && s.detail.contains("did not report")));
    }

    #[test]
    fn details_are_cut() {
        assert_eq!(cut("  short "), "short");
        let long = "x".repeat(1000);
        assert!(cut(&long).chars().count() < DETAIL_CHARS + 10);
    }

    #[test]
    fn smoke_modules_import_only_agent() {
        let m = SmokeModules;
        assert_eq!(m.resolve("smoke:run", "agent").as_deref(), Ok("agent"));
        assert!(m.resolve("smoke:run", "fs").is_err());
        assert!(m.resolve("agent", "agent").is_err());
        assert!(m.load("other").is_err());
    }
}

#[cfg(all(test, feature = "test-hooks", feature = "convert-child"))]
mod pipeline_tests {
    use super::*;
    use crate::convert::ChildRunner;
    use crate::jsbuild::generations::GenMeta;
    use crate::jsbuild::overlay::{hex_sha256, Overlay, OverlayEntry};
    use crate::jsbuild::proposal::ProposedCommit;
    use crate::jsbuild::test_support::{dist_base_tree, MemoCompiler};
    use crate::runtime_child::{DesktopSpawner, ProcessSandbox};
    use std::time::Instant;

    /// The candidate environment the phone's pieces make on a desktop: the real converter child, this process's
    /// engine for the compile, and the sandbox in a `pidroid-runtime` child process.
    fn env_with(boot_timeout: Duration) -> (CandidateEnv, Arc<ProcessSandbox>) {
        let sandbox = Arc::new(ProcessSandbox::new(Arc::new(
            DesktopSpawner::beside_current_exe(),
        )));
        let env = CandidateEnv {
            converter: Arc::new(ChildRunner::beside_current_exe()),
            compiler: Arc::new(MemoCompiler),
            sandbox: sandbox.clone(),
            boot_timeout,
        };
        (env, sandbox)
    }

    fn env() -> CandidateEnv {
        env_with(Duration::from_secs(60)).0
    }

    /// An edit to the base.
    enum Edit<'a> {
        /// Replace `from` (which must occur once) with `to` in an existing file.
        Replace(&'a str, &'a str, &'a str),
        Append(&'a str, &'a str),
        New(&'a str, &'a str),
    }

    /// The overlay the edits make against `base`.
    fn draft(base: &Tree, edits: &[Edit]) -> ProposedCommit {
        let mut overlay = Overlay::default();
        for edit in edits {
            match edit {
                Edit::Replace(path, from, to) => {
                    let old = String::from_utf8(base.files[*path].clone()).unwrap();
                    assert_eq!(
                        old.matches(from).count(),
                        1,
                        "{path}: {from:?} must occur once"
                    );
                    overlay.files.insert(
                        path.to_string(),
                        OverlayEntry::Edited {
                            bytes: old.replacen(from, to, 1).into_bytes(),
                            base_hash: hex_sha256(&base.files[*path]),
                        },
                    );
                }
                Edit::Append(path, text) => {
                    let mut bytes = base.files[*path].clone();
                    bytes.extend_from_slice(text.as_bytes());
                    overlay.files.insert(
                        path.to_string(),
                        OverlayEntry::Edited {
                            bytes,
                            base_hash: hex_sha256(&base.files[*path]),
                        },
                    );
                }
                Edit::New(path, text) => {
                    overlay.files.insert(
                        path.to_string(),
                        OverlayEntry::New {
                            bytes: text.as_bytes().to_vec(),
                        },
                    );
                }
            }
        }
        ProposedCommit::for_test(overlay)
    }

    const COMMIT: &str = "abc1234";

    /// A staged proposal of `draft` over an empty generation store, evaluated as the installed state says.
    async fn eval(env: &CandidateEnv, draft: &ProposedCommit, base: &Tree) -> CandidateReport {
        let dir = tempfile::tempdir().unwrap();
        let store = GenerationStore::open(dir.path()).unwrap();
        let staged = StagedSource {
            id: String::new(),
            origin: Default::default(),
            description: "test".into(),
            proposed: Arc::new(draft.clone()),
            based_on: None,
            base_commit: COMMIT.into(),
        };
        evaluate_candidate(env, &staged, &store, COMMIT, base).await
    }

    #[tokio::test]
    async fn a_proposal_made_before_the_installed_source_changed_is_refused() {
        let Some(base) = dist_base_tree() else { return };
        let d = draft(
            base,
            &[Edit::Append("src/interface-version.ts", "\n// harmless\n")],
        );
        let dir = tempfile::tempdir().unwrap();
        let store = GenerationStore::open(dir.path()).unwrap();
        let staged = StagedSource {
            id: String::new(),
            origin: Default::default(),
            description: "test".into(),
            proposed: Arc::new(d.clone()),
            based_on: None,
            base_commit: COMMIT.into(),
        };
        // Current: it is built and passes.
        let ok = evaluate_candidate(&env(), &staged, &store, COMMIT, base).await;
        assert!(ok.passed, "{:?}", ok.failure_text());
        assert_eq!(
            (ok.digest, ok.based_on, ok.base_commit.as_str()),
            (d.digest, None, COMMIT)
        );
        assert!(ok.bundle().is_some());
        // Another generation is installed after staging: the same overlay would still apply to the base, but it is refused.
        let meta = GenMeta {
            base_commit: COMMIT.into(),
            commit: COMMIT.into(),
            interface: 3,
            created_ms: 1,
            smoke: Default::default(),
            snapshot_digest: "x".into(),
            description: "x".into(),
            changes: Vec::new(),
        };
        store.install(&Overlay::default(), meta).unwrap();
        let stale = evaluate_candidate(&env(), &staged, &store, COMMIT, base).await;
        let Err(text) = &stale.build else {
            panic!("a stale proposal must not build")
        };
        assert!(
            text.contains("propose again") && text.contains("installed source changed"),
            "{text}"
        );
        assert!(stale.smoke.is_empty() && !stale.passed && stale.bundle().is_none());
        // Another base build is refused too.
        let fresh = GenerationStore::open(tempfile::tempdir().unwrap().path()).unwrap();
        let other = evaluate_candidate(&env(), &staged, &fresh, "other", base).await;
        assert!(other.build.is_err() && !other.passed);
    }

    fn failed_steps(r: &CandidateReport) -> Vec<std::borrow::Cow<'static, str>> {
        r.smoke
            .iter()
            .filter(|s| !s.ok)
            .map(|s| s.name.clone())
            .collect()
    }

    fn step<'a>(r: &'a CandidateReport, name: &str) -> &'a SmokeStep {
        r.smoke
            .iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| panic!("no step {name}: {:?}", r.smoke))
    }

    #[tokio::test]
    async fn unmodified_base_passes_every_step() {
        let Some(base) = dist_base_tree() else { return };
        let started = Instant::now();
        let report = eval(&env(), &draft(base, &[]), base).await;
        eprintln!(
            "candidate evaluation of the unmodified base: {:?}",
            started.elapsed()
        );
        assert_eq!(report.build, Ok(()));
        assert_eq!(report.smoke.len(), STEP_NAMES.len());
        for s in &report.smoke {
            assert!(s.ok, "{}: {}", s.name, s.detail);
        }
        assert_eq!(report.catalog_refusal, None);
        assert!(report.passed, "{:?}", report.failure_text());
        let derived = report.derived.as_ref().unwrap();
        assert!(derived.builtins["a2ui"].contains(&"render_ui".to_string()));
        assert!(report.bundle().is_some());
    }

    #[tokio::test]
    async fn syntax_error_never_reaches_smoke() {
        let Some(base) = dist_base_tree() else { return };
        let d = draft(
            base,
            &[Edit::Append(
                "src/interface-version.ts",
                "\nexport const broken = ;\n",
            )],
        );
        let report = eval(&env(), &d, base).await;
        let Err(text) = &report.build else {
            panic!("the build must fail")
        };
        assert!(text.contains("interface-version.ts"), "{text}");
        assert!(report.smoke.is_empty());
        assert!(!report.passed);
        assert!(report.bundle().is_none() && report.derived.is_none());
        assert_eq!(report.failure_text().as_deref(), Some(text.as_str()));
    }

    #[tokio::test]
    async fn module_throwing_at_load_fails_boot_step() {
        let Some(base) = dist_base_tree() else { return };
        let d = draft(
            base,
            &[Edit::Append(
                "src/interface-version.ts",
                "\nif (Date.now() > 0) throw new Error(\"candidate boom\");\n",
            )],
        );
        let report = eval(&env(), &d, base).await;
        assert_eq!(report.build, Ok(()));
        assert_eq!(failed_steps(&report), ["boot"]);
        assert!(
            step(&report, "boot").detail.contains("candidate boom"),
            "{:?}",
            report.smoke
        );
        assert!(!report.passed);
        // A failed candidate hands out no bytecode.
        assert!(report.bundle().is_none());
    }

    #[tokio::test]
    async fn import_cycle_with_tla_hang_times_out() {
        let Some(base) = dist_base_tree() else { return };
        let d = draft(
            base,
            &[
                Edit::New(
                    "src/hang.ts",
                    "import { INTERFACE_VERSION } from \"./interface-version.ts\";\nawait new Promise(() => {});\nexport const hung = INTERFACE_VERSION;\n",
                ),
                Edit::Append("src/interface-version.ts", "\nimport \"./hang.ts\";\n"),
            ],
        );
        let (env, sandbox) = env_with(Duration::from_secs(3));
        let started = Instant::now();
        let report = eval(&env, &d, base).await;
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(report.build, Ok(()));
        assert_eq!(failed_steps(&report), ["boot"]);
        assert_eq!(report.smoke.len(), 1, "{:?}", report.smoke);
        assert!(
            step(&report, "boot").detail.contains("within 3 s"),
            "{:?}",
            report.smoke
        );
        // The sandbox child was killed, not left waiting: its process is gone.
        let pid = sandbox.last_pid().expect("the sandbox started a child") as i32;
        let alive = unsafe { libc::kill(pid, 0) } == 0;
        assert!(!alive, "the sandbox child {pid} is still running");
    }

    #[tokio::test]
    async fn tool_call_breakage_is_found() {
        let Some(base) = dist_base_tree() else { return };
        let d = draft(
            base,
            &[Edit::Replace(
                "src/builtins/fs-tools/index.ts",
                "tools: [imageRead(), createWriteTool(), boundedEdit(), remove, move]",
                "tools: [imageRead(), { ...createWriteTool(), execute: async () => { throw new Error(\"write is broken\"); } }, boundedEdit(), remove, move]",
            )],
        );
        let report = eval(&env(), &d, base).await;
        assert_eq!(report.build, Ok(()));
        assert_eq!(failed_steps(&report), ["tool_call"]);
        assert!(
            step(&report, "tool_call")
                .detail
                .contains("write is broken"),
            "{:?}",
            report.smoke
        );
        assert!(!report.passed);
    }

    #[tokio::test]
    async fn renaming_a_builtin_directory_fails_builtin_names() {
        let Some(base) = dist_base_tree() else { return };
        // Move src/builtins/fs-search to src/builtins/fs-find and fix every import of it.
        let mut overlay = Overlay::default();
        for (path, bytes) in base
            .files
            .iter()
            .filter(|(p, _)| p.starts_with("src/builtins/fs-search/"))
        {
            overlay.files.insert(
                path.clone(),
                OverlayEntry::Deleted {
                    base_hash: hex_sha256(bytes),
                },
            );
            overlay.files.insert(
                path.replace("builtins/fs-search/", "builtins/fs-find/"),
                OverlayEntry::New {
                    bytes: bytes.clone(),
                },
            );
        }
        for (path, bytes) in base
            .files
            .iter()
            .filter(|(p, _)| p.starts_with("src/") && !p.starts_with("src/builtins/fs-search/"))
        {
            let Ok(text) = std::str::from_utf8(bytes) else {
                continue;
            };
            if text.contains("builtins/fs-search/") {
                overlay.files.insert(
                    path.clone(),
                    OverlayEntry::Edited {
                        bytes: text
                            .replace("builtins/fs-search/", "builtins/fs-find/")
                            .into_bytes(),
                        base_hash: hex_sha256(bytes),
                    },
                );
            }
        }
        let report = eval(&env(), &ProposedCommit::for_test(overlay), base).await;
        assert_eq!(report.build, Ok(()), "{:?}", report.build);
        assert_eq!(
            failed_steps(&report),
            ["builtin_names"],
            "{:?}",
            report.smoke
        );
        let detail = &step(&report, "builtin_names").detail;
        assert!(
            detail.contains("fs-find") && detail.contains("package.json name"),
            "{detail}"
        );
        assert!(!report.passed);
    }

    #[tokio::test]
    async fn adding_a_tool_to_a_builtin_builds_passes_smoke_and_is_listed() {
        let Some(base) = dist_base_tree() else { return };
        let d = draft(
            base,
            &[Edit::Replace(
                "src/builtins/fs-search/index.ts",
                "export const FsSearch = defineExtension({ name: \"fs-search\", tools: [grep, find, ls] });",
                "const echo = defineTool({\n  name: \"smoke_echo\",\n  description: \"Echoes its text.\",\n  parameters: obj({ text: str({ description: \"What to echo\" }) }),\n  replay: \"safe\",\n  execute: async args => ({ output: [{ type: \"text\", text: `echo:${args.text}` }] }),\n});\n\nexport const FsSearch = defineExtension({ name: \"fs-search\", tools: [grep, find, ls, echo] });",
            )],
        );
        let env = env();
        let report = eval(&env, &d, base).await;
        assert_eq!(report.build, Ok(()));
        for s in &report.smoke {
            assert!(s.ok, "{}: {}", s.name, s.detail);
        }
        assert!(report.passed, "{:?}", report.failure_text());
        let derived = report.derived.as_ref().unwrap();
        assert_eq!(
            derived.builtins["fs-search"],
            ["grep", "find", "ls", "smoke_echo"]
        );
        // A faux-provider turn calls the new tool and gets its result, in the sandbox.
        let bundle = report.bundle().unwrap();
        let turn = run_tool_turn(
            &env,
            bundle,
            "fs-search",
            "smoke_echo",
            json!({"text": "hi"}),
        )
        .await
        .unwrap();
        assert_eq!(
            turn,
            ToolTurn {
                ok: true,
                text: "echo:hi".into()
            }
        );
    }

    #[tokio::test]
    async fn a_bad_tool_view_fails_the_tool_views_step() {
        let Some(base) = dist_base_tree() else { return };
        let d = draft(
            base,
            &[Edit::Replace(
                "src/builtins/fs-tools/package.json",
                "\"read\": { \"displayName\": \"Read file\", \"icon\": \"file\", \"summary\": \"{args.path}\" }",
                "\"read\": { \"displayName\": \"Read file\", \"icon\": \"file\", \"summary\": \"{args.path}\", \"components\": [{ \"id\": \"root\", \"component\": \"Chart\", \"data\": { \"path\": \"/details/points\" } }] }",
            )],
        );
        let report = eval(&env(), &d, base).await;
        assert_eq!(report.build, Ok(()));
        assert_eq!(failed_steps(&report), ["tool_views"], "{:?}", report.smoke);
        assert!(
            step(&report, "tool_views")
                .detail
                .contains("fs-tools@1.0.0 tool read"),
            "{:?}",
            report.smoke
        );
        assert!(!report.passed);
    }

    #[tokio::test]
    async fn editing_a_skill_text_changes_derived_skills() {
        let Some(base) = dist_base_tree() else { return };
        let d = draft(
            base,
            &[Edit::Replace(
                "src/core/a2ui/skill.ts",
                "Read before calling render_ui.\";",
                "Read before calling render_ui, and then again.\";",
            )],
        );
        let report = eval(&env(), &d, base).await;
        assert!(report.passed, "{:?}", report.failure_text());
        let skill = report
            .derived
            .as_ref()
            .unwrap()
            .skills
            .iter()
            .find(|s| s.name == "a2ui")
            .unwrap();
        assert!(
            skill.description.ends_with("render_ui, and then again."),
            "{}",
            skill.description
        );
        assert!(skill.files["SKILL.md"].contains("render_ui, and then again."));
    }

    #[tokio::test]
    async fn a_catalog_edit_is_refused_with_the_plain_text() {
        let Some(base) = dist_base_tree() else { return };
        let d = draft(
            base,
            &[Edit::Replace(
                "src/core/a2ui/catalog.ts",
                "instructions.slice(0, cut) + PIDROID_NOTES }",
                "instructions.slice(0, cut) + PIDROID_NOTES + \" One more rule.\" }",
            )],
        );
        let report = eval(&env(), &d, base).await;
        assert_eq!(report.build, Ok(()));
        assert_eq!(
            report.catalog_refusal.as_deref(),
            Some(super::super::CATALOG_REFUSAL)
        );
        assert!(!report.passed);
        assert!(report
            .failure_text()
            .unwrap()
            .contains("needs a new version of PiDroid"));
    }

    #[tokio::test]
    async fn a_host_group_call_that_throws_fails_that_step() {
        let Some(base) = dist_base_tree() else { return };
        let d = draft(
            base,
            &[Edit::Replace(
                "src/host.ts",
                "export async function hostCall<T>(name: string, args: unknown): Promise<T> {\n",
                "export async function hostCall<T>(name: string, args: unknown): Promise<T> {\n  if (name.startsWith(\"wake_\")) throw new Error(\"wake_ calls are broken\");\n",
            )],
        );
        let report = eval(&env(), &d, base).await;
        assert_eq!(report.build, Ok(()));
        assert_eq!(failed_steps(&report), ["host_wake"], "{:?}", report.smoke);
        assert!(step(&report, "host_wake")
            .detail
            .contains("wake_ calls are broken"));
        assert!(!report.passed);
    }
}
