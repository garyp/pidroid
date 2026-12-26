//! The source folder following app updates (`jsbuild::follow`) as an agent start runs it. What it decides and how it
//! moves is tested beside it (`src/jsbuild/follow/tests.rs`).

use crate::common;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use common::{test_config, within};
use pidroid_core::agent::{Agent, AgentError};
use pidroid_core::policy::NoticeKind;
use serde_json::{json, Value};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "Ann")
        .env("GIT_AUTHOR_EMAIL", "ann@example.com")
        .env("GIT_COMMITTER_NAME", "Ann")
        .env("GIT_COMMITTER_EMAIL", "ann@example.com")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

async fn start(dir: &Path) -> Agent {
    within("start", async {
        loop {
            let mut cfg = test_config(dir, "http://127.0.0.1:9");
            cfg.debug_skip_source_repo = false;
            match Agent::start(cfg).await {
                // The closed agent before this one still holds the directory.
                Err(AgentError::DataDirLocked) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                res => return res.unwrap(),
            }
        }
    })
    .await
}

fn update_notices(agent: &Agent) -> Vec<Value> {
    agent
        .notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NoticeKind::SourceUpdate)
        .map(|n| n.detail)
        .collect()
}

#[tokio::test]
async fn a_start_writes_which_source_the_app_was_built_from() {
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path()).await;
    let shipped = git(
        &dir.path().join("vfs/files/repos/pidroid"),
        &["rev-parse", "HEAD"],
    );
    let text =
        std::fs::read_to_string(dir.path().join("vfs/resources/pidroid-source.json")).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({ "base": shipped })
    );
    assert_eq!(update_notices(&agent), [] as [Value; 0]);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn a_start_files_one_item_for_a_folder_left_behind() {
    let dir = tempfile::tempdir().unwrap();
    within("close", start(dir.path()).await.close())
        .await
        .unwrap();
    let work = dir.path().join("vfs/files/repos/pidroid");
    let shipped = git(&work, &["rev-parse", "HEAD"]);
    // As after an update: the branch holds a commit of the user's on an older version, and the installed version has
    // not been looked at.
    let tree = git(&work, &["rev-parse", "HEAD^{tree}"]);
    let mine = git(&work, &["commit-tree", &tree, "-m", "mine"]);
    git(&work, &["update-ref", "refs/heads/main", &mine]);
    std::fs::remove_file(dir.path().join("js/working-copy.json")).unwrap();
    for _ in 0..2 {
        let agent = start(dir.path()).await;
        let notices = update_notices(&agent);
        assert_eq!(
            notices,
            [json!({
                "result": "behind",
                "base": &shipped[..12],
                "why": "commits",
                "files": [],
                "count": 0,
            })]
        );
        within("close", agent.close()).await.unwrap();
    }
    assert_eq!(git(&work, &["rev-parse", "main"]), mine);
    // The item stays while the folder is behind, and goes once it has caught up.
    let agent = start(dir.path()).await;
    agent.drop_caught_up_notices().await.unwrap();
    assert_eq!(update_notices(&agent).len(), 1);
    git(&work, &["update-ref", "refs/heads/main", &shipped]);
    agent.drop_caught_up_notices().await.unwrap();
    assert_eq!(update_notices(&agent), [] as [Value; 0]);
    within("close", agent.close()).await.unwrap();
}
