//! "Add from git" end to end (`Agent::fetch_skill`): the runtime fetches from a loopback git
//! smart-HTTP server (`https://git.test`, rewritten to it) under its job's lease, and Rust
//! stages the review, records the source and leaves the installed skill alone until Turn on.

use crate::common;

use common::git_server::GitServer;
use common::{config_without_key, test_config, within};
use pidroid_core::agent::Agent;
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::skills::source::{parse_input, RefKind};
use pidroid_core::skills::SkillKey;
use pidroid_core::ui::api::types::UiDiffOf;
use pidroid_core::waker::RecordingPlatform;
use test_support::ScriptedServer;

const URL: &str = "https://git.test/demo.git";

fn installed(dir: &std::path::Path) -> Option<String> {
    std::fs::read_to_string(dir.join("vfs/files/skills/trip-notes/SKILL.md")).ok()
}

#[tokio::test(flavor = "multi_thread")]
async fn add_check_and_update_a_skill_from_git() {
    let mut server = GitServer::start();
    let model = ScriptedServer::start(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.origin_rewrites
        .push(("https://git.test".into(), server.url.clone()));
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    let key: SkillKey = "user/trip-notes".parse().unwrap();
    let fetch = |folder: &str, updating: Option<SkillKey>| {
        let input = parse_input(URL, "", folder).unwrap();
        within("fetch", agent.fetch_skill(input, updating))
    };

    // The top has no skill: its folders are listed and nothing is written.
    let found = fetch("", None).await.unwrap();
    assert_eq!(found.folders, ["skills/trip-notes"]);
    assert!(found.review.is_none() && installed(dir.path()).is_none());

    let review = fetch("skills/trip-notes", None)
        .await
        .unwrap()
        .review
        .unwrap();
    assert_eq!(review.name, "trip-notes");
    assert_eq!(review.origin.as_ref().unwrap().url, URL);
    assert!(
        installed(dir.path()).is_none(),
        "nothing is written before Turn on"
    );
    agent.skills().approve_review(&review.id).unwrap();
    assert!(installed(dir.path()).unwrap().contains("Body."));
    let source = agent.skills().source(&key).unwrap();
    assert_eq!((source.url.as_str(), source.kind), (URL, RefKind::Branch));
    let first = source.commit;

    let again = fetch("skills/trip-notes", Some(key.clone())).await.unwrap();
    assert!(again.up_to_date && again.review.is_none());

    server.commit_skill("New body.");
    let update = fetch("skills/trip-notes", Some(key.clone())).await.unwrap();
    let review = update.review.unwrap();
    assert!(review.preview.iter().any(|r| r.text == "+New body."));
    assert_eq!(review.diff_rows, review.preview.len() as i64);
    assert_eq!(review.diff_unreadable, 0);
    assert!(installed(dir.path()).unwrap().contains("Body."));
    agent.skills().approve_review(&review.id).unwrap();
    assert!(installed(dir.path()).unwrap().contains("New body."));
    assert_ne!(agent.skills().source(&key).unwrap().commit, first);

    // Changed while reviewing: the installed files are left as the user edited them.
    server.commit_skill("Third body.");
    let review = fetch("skills/trip-notes", Some(key.clone()))
        .await
        .unwrap()
        .review
        .unwrap();
    let file = dir.path().join("vfs/files/skills/trip-notes/SKILL.md");
    std::fs::write(&file, "---\nname: trip-notes\ndescription: Mine.\n---\n").unwrap();
    let refused = agent.skills().approve_review(&review.id).unwrap_err();
    assert_eq!(refused.to_string(), "Changed while reviewing; review again");
    assert!(installed(dir.path()).unwrap().contains("Mine."));

    // A failure says why and leaves the skill alone; no fetch folder is left.
    let input = parse_input("https://git.test/absent.git", "", "").unwrap();
    let refused = within("fetch", agent.fetch_skill(input, None))
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("not found, or it is private"),
        "{refused}"
    );
    assert!(installed(dir.path()).unwrap().contains("Mine."));
    let left = std::fs::read_dir(dir.path().join("vfs/workspace/.skill-fetch"))
        .unwrap()
        .count();
    assert_eq!(left, 0);
}

/// The fetch calls no model, so it needs no provider.
#[tokio::test(flavor = "multi_thread")]
async fn a_skill_is_added_with_no_model_provider() {
    let mut server = GitServer::start();
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config_without_key(dir.path(), "http://127.0.0.1:9");
    cfg.origin_rewrites
        .push(("https://git.test".into(), server.url.clone()));
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let review = within(
        "fetch",
        app.add_skill_from_git(URL, "", "skills/trip-notes"),
    )
    .await
    .unwrap()
    .review
    .unwrap();
    assert_eq!(review.name, "trip-notes");
    assert_eq!(review.diff_digest, "", "nothing to compare with");

    // An update's whole diff is paged by the review's id, until the review is used.
    within("turn on", app.approve_skill(&review.id))
        .await
        .unwrap();
    server.commit_skill("New body.");
    let review = within("update", app.update_skill_from_git("user/trip-notes", None))
        .await
        .unwrap()
        .review
        .unwrap();
    let of = UiDiffOf {
        kind: "skill_import".into(),
        id: review.id.clone(),
        commit: None,
        path: None,
    };
    let summary = within("summary", app.diff_summary(of.clone()))
        .await
        .unwrap();
    assert_eq!(summary.digest, review.diff_digest);
    let rows = within(
        "chunk",
        app.diff_chunk(of.clone(), summary.digest.clone(), 0),
    )
    .await
    .unwrap();
    assert!(rows.iter().any(|r| r.text == "+New body."), "{rows:?}");
    // Made again after the cache is lost.
    std::fs::remove_dir_all(dir.path().join("cache/diffs")).unwrap();
    within("again", app.diff_summary(of.clone())).await.unwrap();

    within("turn on", app.approve_skill(&review.id))
        .await
        .unwrap();
    assert!(!dir
        .path()
        .join("cache/diffs")
        .join(&summary.digest)
        .exists());
    assert!(within("used", app.diff_summary(of)).await.is_err());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A repository whose objects expand far past the runtime's heap is refused, and the runtime
/// goes on: the next fetch works.
#[tokio::test(flavor = "multi_thread")]
async fn an_oversized_object_fails_the_fetch_and_the_runtime_keeps_running() {
    let bomb = GitServer::start_with("bomb");
    let honest = GitServer::start();
    let model = ScriptedServer::start(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.origin_rewrites
        .push(("https://bomb.test".into(), bomb.url.clone()));
    cfg.origin_rewrites
        .push(("https://git.test".into(), honest.url.clone()));
    let agent = within("start", Agent::start(cfg)).await.unwrap();

    let input = parse_input("https://bomb.test/demo.git", "", "skills/trip-notes").unwrap();
    let refused = within("fetch", agent.fetch_skill(input, None))
        .await
        .unwrap_err();
    // The fetch's own refusal: a runtime that hit a limit would report that instead.
    assert!(refused.to_string().contains("over 16 MB"), "{refused}");

    let input = parse_input(URL, "", "skills/trip-notes").unwrap();
    let found = within("fetch", agent.fetch_skill(input, None))
        .await
        .unwrap();
    assert_eq!(found.review.unwrap().name, "trip-notes");
}

/// So is an object that a small delta expands past the cap, here past the runtime's heap too.
#[tokio::test(flavor = "multi_thread")]
async fn an_oversized_delta_fails_the_fetch_and_the_runtime_keeps_running() {
    let bomb = GitServer::start_with("delta-bomb");
    let honest = GitServer::start();
    let model = ScriptedServer::start(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.origin_rewrites
        .push(("https://bomb.test".into(), bomb.url.clone()));
    cfg.origin_rewrites
        .push(("https://git.test".into(), honest.url.clone()));
    let agent = within("start", Agent::start(cfg)).await.unwrap();

    let input = parse_input("https://bomb.test/demo.git", "", "skills/trip-notes").unwrap();
    let refused = within("fetch", agent.fetch_skill(input, None))
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("over 16 MB"), "{refused}");

    let input = parse_input(URL, "", "skills/trip-notes").unwrap();
    let found = within("fetch", agent.fetch_skill(input, None))
        .await
        .unwrap();
    assert_eq!(found.review.unwrap().name, "trip-notes");
}

/// A shutdown (a restore, say) does not wait for a server that never answers.
#[tokio::test(flavor = "multi_thread")]
async fn shutdown_stops_a_fetch() {
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), "http://127.0.0.1:9");
    cfg.origin_rewrites.push((
        "https://git.test".into(),
        format!("http://{}", silent.local_addr().unwrap()),
    ));
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let fetch = {
        let app = app.clone();
        tokio::spawn(async move { app.add_skill_from_git(URL, "", "").await })
    };
    // The request has arrived once the server can accept it.
    silent.set_nonblocking(true).unwrap();
    within("the request", async {
        while silent.accept().is_err() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    within("shutdown", app.shutdown()).await.unwrap();
    let refused = within("fetch", fetch).await.unwrap().unwrap_err();
    assert!(refused.to_string().contains("stopped"), "{refused}");
    let left = std::fs::read_dir(dir.path().join("vfs/workspace/.skill-fetch"))
        .unwrap()
        .count();
    assert_eq!(left, 0);
}
