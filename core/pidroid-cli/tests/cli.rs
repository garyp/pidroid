//! The CLI end to end against a mocked Anthropic SSE server.

mod common;

use std::process::Output;

use common::{builtin_key_envs, pidroid_cli, store_default};
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const FIXTURE: &str = include_str!("../../pidroid-core/tests/fixtures/anthropic_hello.sse");

async fn hello_server() -> ScriptedServer {
    let mut steps: Vec<Step> = FIXTURE
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    ScriptedServer::start(vec![("/v1/messages", vec![steps])]).await
}

/// Runs the CLI off the async runtime, so the mock server keeps serving.
async fn cli(key: &str, args: Vec<String>) -> Output {
    let key = key.to_string();
    tokio::task::spawn_blocking(move || {
        pidroid_cli()
            .env("ANTHROPIC_API_KEY", key)
            .args(args)
            .output()
            .unwrap()
    })
    .await
    .unwrap()
}

fn lines(out: &Output) -> Vec<Value> {
    String::from_utf8(out.stdout.clone())
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn turn_then_resume_print_transcript() {
    let server = hello_server().await;
    let dir = tempfile::tempdir().unwrap();
    store_default(dir.path());
    let base = vec![
        "--data".to_string(),
        dir.path().display().to_string(),
        "--origin-rewrite".into(),
        server.origin(),
    ];
    let expected = vec![
        json!({"role": "user", "text": "hello"}),
        json!({"role": "assistant", "text": "Hello there."}),
    ];

    let mut args = base.clone();
    args.extend(["turn".into(), "hello".into()]);
    let out = cli("test-key", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(lines(&out), expected);

    let mut args = base;
    args.push("resume".into());
    let out = cli("test-key", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(lines(&out), expected, "resume reopens the same transcript");
    assert_eq!(server.requests().len(), 1);
}

/// A turn that parks on an approval prints its transcript, then `{"status":"parked"}`, and
/// exits 3.
#[tokio::test(flavor = "multi_thread")]
async fn parked_turn_says_so() {
    const TOOL_WRITE: &str =
        include_str!("../../pidroid-core/tests/fixtures/anthropic_tool_write.sse");
    let mut steps: Vec<Step> = TOOL_WRITE
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    let server = ScriptedServer::start(vec![("/v1/messages", vec![steps])]).await;
    let dir = tempfile::tempdir().unwrap();
    store_default(dir.path());
    let args = vec![
        "--data".to_string(),
        dir.path().display().to_string(),
        "--origin-rewrite".into(),
        server.origin(),
        "turn".into(),
        "write it".into(),
    ];
    let out = cli("test-key", args).await;
    assert_eq!(
        out.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = lines(&out);
    assert_eq!(
        out.first(),
        Some(&json!({"role": "user", "text": "write it"}))
    );
    assert_eq!(out.last(), Some(&json!({"status": "parked"})));
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_key_fails() {
    let dir = tempfile::tempdir().unwrap();
    let args = vec![
        "--data".to_string(),
        dir.path().display().to_string(),
        "turn".into(),
        "hello".into(),
    ];
    let out = cli("", args).await;
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("no model provider has a key stored"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A built-in key in the developer's shell never reaches the CLI under test: the helper strips
/// every built-in env name, so the turn still fails for want of a key and nothing is sent.
/// The origin rewrite sends any request to the mock, never to a real provider, even if this fails.
#[tokio::test(flavor = "multi_thread")]
async fn outer_env_keys_are_stripped() {
    for env in builtin_key_envs() {
        // nextest runs each test in its own process; every other test also strips these names.
        std::env::set_var(env, "sk-real-looking-0123456789abcdef");
    }
    let server = hello_server().await;
    let dir = tempfile::tempdir().unwrap();
    let args = vec![
        "--data".to_string(),
        dir.path().display().to_string(),
        "--origin-rewrite".into(),
        server.origin(),
        "turn".into(),
        "hello".into(),
    ];
    let out = cli("", args).await;
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("no model provider has a key stored"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(server.requests().is_empty(), "no model request is sent");
}

/// `budget` and `usage` are read-only and print the local day the budget counts in.
#[tokio::test(flavor = "multi_thread")]
async fn budget_and_usage() {
    let server = hello_server().await;
    let dir = tempfile::tempdir().unwrap();
    store_default(dir.path());
    let data = vec!["--data".to_string(), dir.path().display().to_string()];
    let mut base = data.clone();
    base.extend(["--origin-rewrite".into(), server.origin()]);

    let mut args = base.clone();
    args.extend(["turn".into(), "hello".into()]);
    let out = cli("test-key", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let mut args = data;
    args.push("budget".into());
    let out = cli("", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let b = &lines(&out)[0];
    assert_eq!(b["requests"], 1, "{b}");
    assert!(b["bytes"].as_u64().unwrap() > 0, "{b}");
    assert_eq!(b["day"].as_str().unwrap().len(), 10, "{b}");
    assert_eq!(
        b["limits"],
        json!({"daily_requests": 300, "daily_bytes": 100u64 << 20})
    );

    let mut args = base;
    args.push("usage".into());
    let out = cli("test-key", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let u = &lines(&out)[0];
    assert_eq!(u["day"], b["day"]);
    let models = u["usage"]["models"].as_object().unwrap();
    assert_eq!(models.len(), 1, "{u}");
    assert!(models.keys().all(|m| m.starts_with("anthropic/")), "{u}");
    assert_eq!(server.requests().len(), 1, "usage sends no request");
}

/// Runs the CLI with `env` set and `stdin` piped in.
async fn cli_with(env: Vec<(&'static str, String)>, stdin: &str, args: Vec<String>) -> Output {
    let stdin = stdin.to_string();
    tokio::task::spawn_blocking(move || {
        use std::io::Write;
        let mut child = pidroid_cli()
            .env_remove("PIDROID_PASSPHRASE")
            .envs(env)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    })
    .await
    .unwrap()
}

/// `export`, then `restore` previewed (no `--yes`: nothing changes) and confirmed.
#[tokio::test(flavor = "multi_thread")]
async fn export_then_restore() {
    let server = hello_server().await;
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    let dest = dir.path().join("dest");
    std::fs::create_dir_all(&src).unwrap();
    store_default(&src);
    let archive = dir.path().join("out.age").display().to_string();
    let data = |d: &std::path::Path| vec!["--data".to_string(), d.display().to_string()];

    let mut args = data(&src);
    args.extend(["--origin-rewrite".into(), server.origin()]);
    args.extend(["turn".into(), "hello".into()]);
    assert!(cli("test-key", args).await.status.success());

    let mut args = data(&src);
    args.extend(["export".into(), archive.clone()]);
    let pass = vec![("PIDROID_PASSPHRASE", "test-pass".to_string())];
    let out = cli_with(pass, "", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(lines(&out)[0]["bytes"].as_u64().unwrap() > 0);

    let mut args = data(&dest);
    args.extend(["restore".into(), archive.clone()]);
    let out = cli_with(vec![], "test-pass\n", args.clone()).await;
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--yes"));
    // The only grant a fresh data dir holds is the seeded write grant on PiDroid's source repository.
    assert_eq!(
        lines(&out)[0]["grants"],
        json!([{"verb": "write", "path": "/fs/files/repos/pidroid", "match": "prefix", "mode": "allow", "scope": "always"}])
    );
    assert!(!dest.exists(), "a preview changes nothing");

    let out = cli_with(vec![], "wrong\n", {
        let mut a = args.clone();
        a.push("--yes".into());
        a
    })
    .await;
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("wrong passphrase"));

    args.push("--yes".into());
    let out = cli_with(vec![], "test-pass\n", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(dest.join("db/harness.db").is_file());

    let mut args = data(&dest);
    args.extend(["--origin-rewrite".into(), server.origin(), "resume".into()]);
    let out = cli("test-key", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        lines(&out),
        vec![
            json!({"role": "user", "text": "hello"}),
            json!({"role": "assistant", "text": "Hello there."}),
        ]
    );
}

/// The first row of the built-in table Task 1 shipped (plan Decision 12).
fn first_builtin_id() -> String {
    let table: Value = serde_json::from_str(include_str!(
        "../../../runtime-js/test/fixtures/providers/builtin-table.json"
    ))
    .unwrap();
    table[0]["id"].as_str().unwrap().to_string()
}

/// A provider key is written only by `providers set-key`: `secrets set` refuses `provider-*`.
#[tokio::test(flavor = "multi_thread")]
async fn secrets_set_refuses_provider_names() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        format!("provider-{}", first_builtin_id()),
        "provider-custom-x".into(),
    ] {
        let args = vec![
            "--data".to_string(),
            dir.path().display().to_string(),
            "secrets".into(),
            "set".into(),
            name,
            "--preset".into(),
            "openai-completions".into(),
            "--origin".into(),
            "https://api.example.com".into(),
        ];
        // Refused while parsing, before stdin is read.
        let out = cli_with(vec![], "", args).await;
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr)
                .contains("use 'providers set-key <id>' for a provider key"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(!dir.path().join("keys/secrets.sealed").exists());
}

/// `providers set-key <id>` stores a built-in's key (from stdin) as `provider-<id>`, bound to
/// the row's origin and slots; an unknown id is refused.
#[tokio::test(flavor = "multi_thread")]
async fn providers_set_key_stores_builtin() {
    let dir = tempfile::tempdir().unwrap();
    let id = first_builtin_id();
    let data = vec!["--data".to_string(), dir.path().display().to_string()];
    let mut args = data.clone();
    args.extend(["providers".into(), "set-key".into(), id.clone()]);
    let out = cli_with(vec![], "test-key\n", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut args = data.clone();
    args.extend(["secrets".into(), "list".into()]);
    let out = cli_with(vec![], "", args).await;
    let listed = lines(&out);
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["name"], format!("provider-{id}"));
    assert_eq!(listed[0]["method"], "api_key");
    assert_eq!(listed[0]["kind"], "api_key");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("test-key"));

    let mut args = data;
    args.extend([
        "providers".into(),
        "set-key".into(),
        "no-such-provider".into(),
    ]);
    let out = cli_with(vec![], "", args).await;
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("unknown provider no-such-provider"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// An env name shared by more than one built-in row (Moonshot's two rows both read
/// `MOONSHOT_API_KEY`) says nothing about which provider the key is for, so the CLI imports it
/// for none of them: with only that name set the agent has no usable provider.
#[tokio::test(flavor = "multi_thread")]
async fn shared_env_name_imports_nothing() {
    let envs = builtin_key_envs();
    let shared = *envs
        .iter()
        .find(|e| envs.iter().filter(|o| o == e).count() > 1)
        .expect("the built-in table has a shared env name");
    let dir = tempfile::tempdir().unwrap();
    let data = vec!["--data".to_string(), dir.path().display().to_string()];
    let mut args = data.clone();
    args.push("usage".into());
    let out = cli_with(vec![(shared, "test-key".into())], "", args).await;
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("start:"), "{stderr}");
    let mut args = data;
    args.extend(["secrets".into(), "list".into()]);
    let out = cli_with(vec![], "", args).await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(lines(&out), Vec::<Value>::new());
}
