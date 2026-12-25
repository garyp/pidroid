//! A lease names the extension its call belongs to by the tool the gate recorded: Rust keeps
//! each loaded extension's reported tools (`ExtTools`), so `ext_propose`, `ext_edit` and
//! `surface_apply` do not trust the `ext` a host call claims.

use crate::common;

use common::{inline, install, test_config, within};

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use pidroid_core::agent::Agent;
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::runtime::Message;
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::{McpTestConfig, McpTestServer, ScriptedServer};

/// Extension `name` at `version` whose entry defines the tools `tools`.
fn ext_with(name: &str, version: &str, tools: &[&str]) -> pidroid_core::ext::Snapshot {
    let defs: Vec<String> = tools
        .iter()
        .map(|t| {
            format!(
                r#"defineTool({{ name: "{t}", description: "x", parameters: obj({{}}), execute: async () => ({{ output: [] }}) }})"#
            )
        })
        .collect();
    let mut snap = inline(
        name,
        &format!(
            r#"import {{ defineExtension, defineTool }} from "@earendil-works/pi-durable";
import {{ obj }} from "@earendil-works/pi-schema";
export const E = defineExtension({{ name: "{name}", tools: [{}] }});
"#,
            defs.join(", ")
        ),
    );
    let pkg = snap.files.get_mut("package.json").unwrap();
    let text = String::from_utf8(pkg.clone()).unwrap();
    *pkg = text.replace("1.0.0", version).into_bytes();
    snap
}

async fn start(dir: &Path) -> (Agent, ScriptedServer) {
    let server = ScriptedServer::start(vec![]).await;
    let agent = within("start", Agent::start(test_config(dir, &server.origin())))
        .await
        .unwrap();
    (agent, server)
}

/// A host call as JS makes it; `Err` is what JS sees.
async fn host(agent: &Agent, name: &str, args: Value) -> Result<Value, String> {
    let out = agent
        .debug_host_call(name, Message::json(args.to_string()))
        .await?;
    Ok(serde_json::from_str(&out.json).unwrap())
}

/// The lease token of a live call of `tool` that declared nothing (its gate ran).
async fn lease(agent: &Agent, task: &str, tool: &str) -> String {
    let v = host(
        agent,
        "broker_check",
        json!({"taskId": task, "tool": tool, "requests": []}),
    )
    .await
    .unwrap();
    assert_eq!(v["verdict"], "allow", "{v}");
    v["lease"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn install_reports_tools_to_rust() {
    let dir = tempfile::tempdir().unwrap();
    install(
        dir.path(),
        &[ext_with("greeter", "1.0.0", &["greet", "wave"])],
    );
    let (agent, _server) = start(dir.path()).await;
    let tools = agent.debug_ext_tools();
    assert_eq!(tools.owner("greet").as_deref(), Some("greeter"));
    assert_eq!(tools.owner("wave").as_deref(), Some("greeter"));
    // A built-in's tool comes from the build.
    assert_eq!(
        tools.owner("propose_extension").as_deref(),
        Some("extension-install")
    );
    assert_eq!(tools.owner("nope"), None);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn reinstall_replaces_tool_row() {
    let dir = tempfile::tempdir().unwrap();
    // The later install is the active one, 1.0.1.
    install(
        dir.path(),
        &[
            ext_with("greeter", "1.0.0", &["greet"]),
            ext_with("greeter", "1.0.1", &["hail"]),
        ],
    );
    let (agent, _server) = start(dir.path()).await;
    let tools = agent.debug_ext_tools();
    assert_eq!(tools.owner("hail").as_deref(), Some("greeter"));
    assert_eq!(tools.owner("greet"), None);
    within("activate", agent.activate("greeter", "1.0.0"))
        .await
        .unwrap();
    assert_eq!(tools.owner("greet").as_deref(), Some("greeter"));
    assert_eq!(tools.owner("hail"), None);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn deactivate_releases_tools() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[ext_with("greeter", "1.0.0", &["greet"])]);
    let (agent, _server) = start(dir.path()).await;
    let tools = agent.debug_ext_tools();
    assert_eq!(tools.owner("greet").as_deref(), Some("greeter"));
    within("deactivate", agent.deactivate("greeter"))
        .await
        .unwrap();
    assert_eq!(tools.owner("greet"), None);
    assert!(!tools.load_order().contains(&"greeter".to_string()));
    within("close", agent.close()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn claiming_another_extensions_tool_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[ext_with("greeter", "1.0.0", &["greet"])]);
    let (agent, _server) = start(dir.path()).await;
    let tools = agent.debug_ext_tools();
    assert_eq!(
        tools.set("other", "1.0.0", vec!["greet".into()]),
        Err("invalid: tool greet belongs to greeter".into())
    );
    assert_eq!(
        tools.set("other", "1.0.0", vec!["propose_extension".into()]),
        Err("invalid: tool propose_extension belongs to extension-install".into())
    );
    assert_eq!(tools.owner("greet").as_deref(), Some("greeter"));
    // The host function applies the same rule.
    let res = host(
        &agent,
        "ext_runtime_tools",
        json!({"ext": "other", "tools": ["greet"]}),
    )
    .await;
    assert_eq!(res, Err("invalid: tool greet belongs to greeter".into()));
    within("close", agent.close()).await.unwrap();
}

/// Rust refusing an extension's tools after its install ran takes it out of the runtime again.
#[tokio::test(flavor = "multi_thread")]
async fn refused_tools_uninstall_the_extension() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[ext_with("greeter", "1.0.0", &["greet"])]);
    let (agent, _server) = start(dir.path()).await;
    within("deactivate", agent.deactivate("greeter"))
        .await
        .unwrap();
    agent
        .debug_ext_tools()
        .set("other", "1.0.0", vec!["greet".into()])
        .unwrap();
    let res = within("activate", agent.activate("greeter", "1.0.0")).await;
    assert!(res.is_err(), "{res:?}");
    assert!(!agent
        .debug_extensions()
        .await
        .unwrap()
        .contains_key("greeter"));
    assert_eq!(
        agent.debug_ext_tools().owner("greet").as_deref(),
        Some("other")
    );
    within("close", agent.close()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn load_order_is_builtins_then_loading_order() {
    let dir = tempfile::tempdir().unwrap();
    install(
        dir.path(),
        &[
            ext_with("zeta", "1.0.0", &["z_tool"]),
            ext_with("alpha", "1.0.0", &["a_tool"]),
        ],
    );
    let (agent, _server) = start(dir.path()).await;
    let order = agent.debug_ext_tools().load_order();
    let at = |n: &str| {
        order
            .iter()
            .position(|e| e == n)
            .unwrap_or_else(|| panic!("{n} in {order:?}"))
    };
    assert!(at("extension-install") < at("zeta"), "{order:?}");
    assert!(at("a2ui") < at("zeta"), "{order:?}");
    assert!(at("zeta") < at("alpha"), "{order:?}");
    assert_eq!(&order[order.len() - 2..], ["zeta", "alpha"]);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn ext_propose_takes_ext_from_lease() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[ext_with("greeter", "1.0.0", &["greet"])]);
    let (agent, _server) = start(dir.path()).await;
    let propose = lease(&agent, "t1", "propose_extension").await;
    // A claim of another extension on the install flow's lease.
    let res = host(
        &agent,
        "ext_propose",
        json!({"ext": "greeter", "call": propose, "name": "nope"}),
    )
    .await;
    assert_eq!(
        res,
        Err("CapabilityDenied: call belongs to extension-install".into())
    );
    // Another extension's tool call claiming to be the install flow.
    let greet = lease(&agent, "t2", "greet").await;
    for method in ["ext_propose", "ext_edit"] {
        let res = host(
            &agent,
            method,
            json!({"ext": "extension-install", "call": greet, "name": "nope"}),
        )
        .await;
        assert_eq!(
            res,
            Err("CapabilityDenied: call belongs to greeter".into()),
            "{method}"
        );
    }
    // The install flow's own lease passes the attribution (the missing draft is the next refusal),
    // with the claim or without it.
    for claim in [json!("extension-install"), Value::Null] {
        let res = host(
            &agent,
            "ext_propose",
            json!({"ext": claim, "call": propose, "name": "nope"}),
        )
        .await;
        let err = res.unwrap_err();
        assert!(err.contains("no such directory"), "{err}");
    }
    within("close", agent.close()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn surface_apply_from_a2ui_lease_is_allowed() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[ext_with("greeter", "1.0.0", &["greet"])]);
    let (agent, _server) = start(dir.path()).await;
    // Over the size cap, so the call stops at the first check after attribution.
    let huge = "x".repeat(300 * 1024);
    let args = |call: &str, ext: Value| json!({"ext": ext, "call": call, "conversationId": "1", "messages": [huge]});
    let render = lease(&agent, "t1", "render_ui").await;
    for claim in [Value::Null, json!("a2ui")] {
        let err = host(&agent, "surface_apply", args(&render, claim))
            .await
            .unwrap_err();
        assert!(err.starts_with("LimitExceeded"), "{err}");
    }
    // A script's renders are applied under its `codemode` call's lease, by the a2ui built-in only.
    let script = lease(&agent, "t3", "codemode").await;
    let err = host(&agent, "surface_apply", args(&script, json!("a2ui")))
        .await
        .unwrap_err();
    assert!(err.starts_with("LimitExceeded"), "{err}");
    for claim in [Value::Null, json!("codemode")] {
        assert_eq!(
            host(&agent, "surface_apply", args(&script, claim)).await,
            Err("CapabilityDenied: surface_apply is only for the a2ui built-in".into())
        );
    }
    assert_eq!(
        host(&agent, "surface_apply", args(&script, json!("greeter"))).await,
        Err("CapabilityDenied: call belongs to codemode".into())
    );
    // Another extension's lease, with or without a claim of a2ui.
    let greet = lease(&agent, "t2", "greet").await;
    assert_eq!(
        host(&agent, "surface_apply", args(&greet, json!("a2ui"))).await,
        Err("CapabilityDenied: call belongs to greeter".into())
    );
    assert_eq!(
        host(&agent, "surface_apply", args(&greet, Value::Null)).await,
        Err("CapabilityDenied: surface_apply is only for the a2ui built-in".into())
    );
    within("close", agent.close()).await.unwrap();
}

/// An extension the runtime makes itself (an MCP server's) reports its tools through
/// `ext_runtime_tools`, and drops them when the server goes.
#[tokio::test(flavor = "multi_thread")]
async fn runtime_created_extension_reports_tools() {
    let dir = tempfile::tempdir().unwrap();
    let tool = json!({
        "name": "echo",
        "description": "Echo text back",
        "inputSchema": {"type": "object", "properties": {}},
        "annotations": {"readOnlyHint": true},
    });
    let docs = McpTestServer::start(McpTestConfig {
        tools: vec![tool],
        session: true,
        ..Default::default()
    })
    .await;
    let model = ScriptedServer::start(vec![]).await;
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.origin_rewrites
        .push(("https://docs.test".into(), docs.origin()));
    let app: Arc<App> = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let input = pidroid_core::ui::api::types::UiMcpServerInput {
        original_name: None,
        name: "docs".into(),
        url: "https://docs.test/mcp".into(),
        description: String::new(),
        on: true,
        local_network: false,
        auth_kind: "none".into(),
        auth_header: None,
        client_id: None,
        token: None,
        clear_token: false,
    };
    within("save", app.save_mcp_server(input)).await.unwrap();
    let owner = |app: Arc<App>| async move {
        app.with_agent(async |a| a.debug_ext_tools().owner("mcp__docs__echo"))
            .await
            .unwrap()
    };
    let found = within("reported", async {
        loop {
            if let Some(o) = owner(app.clone()).await {
                return o;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(found.contains("docs"), "{found}");
    within("remove", app.remove_mcp_server("docs"))
        .await
        .unwrap();
    within("released", async {
        while owner(app.clone()).await.is_some() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}
