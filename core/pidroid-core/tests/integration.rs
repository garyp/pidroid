//! pidroid-core's integration tests, linked into one executable: a module per file in this
//! directory. A module that needs a feature is compiled only with it. nextest runs each test in its
//! own process, and names it `<module>::<test>` (core/.config/nextest.toml selects tests that way).

mod common;
mod html_cases;

#[cfg(feature = "test-hooks")]
mod actions;
#[cfg(feature = "test-hooks")]
mod adversarial_approvals;
#[cfg(feature = "test-hooks")]
mod adversarial_boundary;
#[cfg(feature = "test-hooks")]
mod adversarial_egress;
#[cfg(feature = "test-hooks")]
mod adversarial_exfil;
#[cfg(feature = "test-hooks")]
mod adversarial_mcp;
#[cfg(feature = "test-hooks")]
mod adversarial_oauth;
#[cfg(feature = "test-hooks")]
mod adversarial_persist;
#[cfg(feature = "test-hooks")]
mod adversarial_secrets;
#[cfg(feature = "test-hooks")]
mod adversarial_spend;
#[cfg(feature = "test-hooks")]
mod adversarial_sql;
#[cfg(feature = "test-hooks")]
mod agent_lifecycle;
#[cfg(feature = "test-hooks")]
mod anytype;
#[cfg(feature = "test-hooks")]
mod app;
#[cfg(feature = "test-hooks")]
mod approvals;
#[cfg(feature = "test-hooks")]
mod approved_input;
#[cfg(feature = "test-hooks")]
mod attachments;
#[cfg(feature = "test-hooks")]
mod backup;
#[cfg(feature = "test-hooks")]
mod broker;
mod bundle_op;
#[cfg(feature = "test-hooks")]
mod bundle_probe;
#[cfg(feature = "test-hooks")]
mod bytes;
#[cfg(feature = "test-hooks")]
mod calendar_source;
mod capabilities;
#[cfg(feature = "test-hooks")]
mod codemode;
#[cfg(feature = "test-hooks")]
mod codemode_conformance;
mod codemode_process;
#[cfg(feature = "test-hooks")]
mod conversation_grants;
#[cfg(feature = "test-hooks")]
mod conversation_search;
#[cfg(feature = "test-hooks")]
mod conversations;
mod crate_rules;
#[cfg(feature = "test-hooks")]
mod device;
#[cfg(feature = "test-hooks")]
mod device_decl;
#[cfg(feature = "test-hooks")]
mod device_lists;
#[cfg(feature = "test-hooks")]
mod device_sources;
#[cfg(feature = "test-hooks")]
mod diag;
mod dialog_asker;
#[cfg(feature = "test-hooks")]
mod drafts;
#[cfg(feature = "test-hooks")]
mod egress;
#[cfg(feature = "test-hooks")]
mod egress_push;
#[cfg(feature = "test-hooks")]
mod egress_routes;
#[cfg(feature = "test-hooks")]
mod egress_upload;
#[cfg(feature = "test-hooks")]
mod env_conformance;
#[cfg(feature = "test-hooks")]
mod exchanges;
#[cfg(feature = "test-hooks")]
mod export;
#[cfg(feature = "test-hooks")]
mod export_bug_report;
#[cfg(feature = "test-hooks")]
mod export_markdown;
mod ext_attribution;
#[cfg(feature = "test-hooks")]
mod ext_blocked;
#[cfg(feature = "test-hooks")]
mod ext_edit;
#[cfg(feature = "test-hooks")]
mod ext_loader;
mod ext_manifest;
#[cfg(feature = "test-hooks")]
mod ext_oldstyle;
#[cfg(feature = "test-hooks")]
mod ext_packages;
#[cfg(feature = "test-hooks")]
mod ext_propose;
#[cfg(feature = "test-hooks")]
mod ext_provider_routes;
#[cfg(feature = "test-hooks")]
mod ext_retest;
#[cfg(feature = "test-hooks")]
#[cfg(feature = "test-hooks")]
mod ext_secrets;
#[cfg(feature = "test-hooks")]
mod ext_skills;
mod ext_store;
#[cfg(feature = "test-hooks")]
mod ext_tests;
mod ext_tool_origin;
#[cfg(feature = "test-hooks")]
mod ext_transpile;
#[cfg(feature = "test-hooks")]
mod ext_web_fetch_copy;
#[cfg(feature = "test-hooks")]
mod fs_search;
#[cfg(feature = "test-hooks")]
mod gateway;
mod git_tool;
mod html_text;
mod images;
#[cfg(feature = "test-hooks")]
mod interface_pin;
#[cfg(feature = "test-hooks")]
mod intl;
mod js_boot;
#[cfg(feature = "test-hooks")]
mod key_notes;
#[cfg(feature = "test-hooks")]
mod lazy_chunks;
#[cfg(feature = "test-hooks")]
mod limit_log;
#[cfg(feature = "test-hooks")]
mod mcp_config;
#[cfg(feature = "test-hooks")]
mod mcp_conformance;
#[cfg(feature = "test-hooks")]
mod mcp_egress;
#[cfg(feature = "test-hooks")]
mod mcp_http;
mod mcp_oauth_rules;
#[cfg(feature = "test-hooks")]
mod media;
#[cfg(feature = "test-hooks")]
mod model_lists;
mod models;
mod no_rolldown_in_core;
#[cfg(feature = "test-hooks")]
mod open_url;
#[cfg(feature = "test-hooks")]
mod package_import;
#[cfg(feature = "test-hooks")]
mod packages;
mod paths;
mod pi_package;
#[cfg(feature = "test-hooks")]
mod picker;
#[cfg(feature = "test-hooks")]
mod pidroid_surface;
#[cfg(feature = "test-hooks")]
mod policy;
mod prefill;
mod provider_neutral;
#[cfg(feature = "test-hooks")]
mod provider_spike;
#[cfg(feature = "test-hooks")]
mod providers_config;
#[cfg(feature = "test-hooks")]
mod providers_ext;
#[cfg(feature = "test-hooks")]
mod providers_fetch;
#[cfg(feature = "test-hooks")]
mod providers_runtime;
#[cfg(feature = "test-hooks")]
mod providers_table;
#[cfg(feature = "test-hooks")]
mod render_ui;
#[cfg(feature = "test-hooks")]
mod resources;
#[cfg(feature = "test-hooks")]
mod restore_before_boot;
#[cfg(feature = "test-hooks")]
mod retry;
// The in-process QuickJS runtime itself (`runtime::RuntimeHandle`), which only a build with the
// engine has.
#[cfg(feature = "in-process-runtime")]
mod runtime_basic;
#[cfg(feature = "in-process-runtime")]
mod runtime_limits;
#[cfg(feature = "test-hooks")]
mod runtime_remote;
#[cfg(feature = "test-hooks")]
mod runtime_teardown;
#[cfg(feature = "test-hooks")]
mod sandbox;
#[cfg(feature = "test-hooks")]
mod sandbox_process;
#[cfg(feature = "test-hooks")]
mod secrets;
// Loads the agent bundle from its embedded source (`agent::BUNDLE`, test hooks only).
#[cfg(feature = "test-hooks")]
mod shims;
#[cfg(feature = "test-hooks")]
mod signin_app;
#[cfg(feature = "test-hooks")]
mod signin_exchange;
#[cfg(feature = "test-hooks")]
mod signin_listener;
mod signin_mcp_app;
mod signin_mcp_client;
mod signin_mcp_discovery;
#[cfg(feature = "test-hooks")]
mod signin_mcp_http;
mod signin_mcp_refresh;
#[cfg(feature = "test-hooks")]
mod signin_refresh;
#[cfg(feature = "test-hooks")]
mod skills;
mod skills_git;
#[cfg(feature = "test-hooks")]
mod skills_import;
#[cfg(feature = "test-hooks")]
mod skills_propose;
mod source_card;
#[cfg(feature = "test-hooks")]
mod source_edit;
mod source_follow;
mod source_install;
mod source_repo;
#[cfg(feature = "test-hooks")]
mod storage_conformance;
#[cfg(feature = "test-hooks")]
mod storage_facade;
#[cfg(feature = "test-hooks")]
mod surfaces;
#[cfg(feature = "test-hooks")]
mod templates;
mod tickets_tool;
#[cfg(feature = "test-hooks")]
mod time_fns;
mod tinfoil_web_tools;
#[cfg(feature = "test-hooks")]
mod tool_views;
#[cfg(feature = "test-hooks")]
mod turn;
#[cfg(feature = "test-hooks")]
mod ui_conversation;
#[cfg(feature = "test-hooks")]
mod ui_inbox;
mod ui_runs;
mod ui_slots;
#[cfg(feature = "test-hooks")]
mod user_instructions;
#[cfg(feature = "test-hooks")]
mod vfs;
#[cfg(feature = "test-hooks")]
mod web_fetch;

/// Cargo builds only this file's modules (`autotests = false`), so a test file in this directory
/// that is not declared above would never be compiled or run.
#[test]
fn every_test_file_is_a_module() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let root = std::fs::read_to_string(dir.join("integration.rs")).unwrap();
    let declared: std::collections::BTreeSet<&str> = root
        .lines()
        .filter_map(|l| l.strip_prefix("mod ")?.strip_suffix(';'))
        .collect();
    let mut missing = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if let Some(stem) = name.strip_suffix(".rs") {
            if stem != "integration" && !declared.contains(stem) {
                missing.push(name);
            }
        }
    }
    assert!(
        missing.is_empty(),
        "declare these in tests/integration.rs: {missing:?}"
    );
}
