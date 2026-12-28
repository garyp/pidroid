//! Composer drafts kept in `policy.db` (`ui/drafts.rs`): each conversation's text, staged files, skill and prompt
//! template outlive the process, and never travel in a backup.

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::test_config;
use pidroid_core::agent::AgentError;
use pidroid_core::app::{App, AppConfig, AppError};
use pidroid_core::export::{self, RestoreConfirm};
use pidroid_core::ui::api::types::{UiDraft, UiDraftAttachment};
use pidroid_core::waker::RecordingPlatform;

/// `<dir>/data` and `<dir>/cache/attachments-staging`.
struct Dirs {
    tmp: tempfile::TempDir,
    data: PathBuf,
    staging: PathBuf,
}

fn dirs() -> Dirs {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let staging = tmp.path().join("cache/attachments-staging");
    std::fs::create_dir_all(&staging).unwrap();
    Dirs { tmp, data, staging }
}

/// An app over `d` that never starts its agent: drafts need none.
fn app(d: &Dirs) -> Arc<App> {
    let mut cfg = AppConfig::new(
        test_config(&d.data, "http://127.0.0.1:1"),
        RecordingPlatform::new(),
    );
    cfg.attachments_staging = Some(d.staging.clone());
    App::new(cfg)
}

async fn attach(app: &App, d: &Dirs, conversation: &str, name: &str) -> String {
    let src = d.staging.join("att1");
    std::fs::write(&src, "x").unwrap();
    app.import_attachment("attachments", conversation, name, &src)
        .await
        .unwrap()
}

fn draft(text: &str) -> UiDraft {
    UiDraft {
        text: text.into(),
        ..UiDraft::default()
    }
}

fn attachment(path: &str) -> UiDraftAttachment {
    UiDraftAttachment {
        name: path.rsplit('/').next().unwrap().into(),
        vfs_path: path.into(),
        mime: "text/plain".into(),
    }
}

#[tokio::test]
async fn each_conversations_draft_survives_a_new_process() {
    let d = dirs();
    let first = app(&d);
    let file = attach(&first, &d, "2", "a.txt").await;
    let full = UiDraft {
        text: "half a message".into(),
        attachments: vec![attachment(&file)],
        skill: Some("review".into()),
        template: Some("fix".into()),
        template_hint: Some("<file>".into()),
    };
    first.set_composer_draft("2", full.clone()).await.unwrap();
    first.set_composer_draft("3", draft("other")).await.unwrap();
    drop(first);
    let second = app(&d);
    assert_eq!(second.composer_draft("2").await.unwrap(), Some(full));
    assert_eq!(
        second.composer_draft("3").await.unwrap(),
        Some(draft("other"))
    );
    assert_eq!(second.composer_draft("4").await.unwrap(), None);
}

#[tokio::test]
async fn a_missing_attachment_file_is_dropped() {
    let d = dirs();
    let app = app(&d);
    let kept = attach(&app, &d, "2", "kept.txt").await;
    let gone = attach(&app, &d, "2", "gone.txt").await;
    let other = attach(&app, &d, "3", "other.txt").await;
    let mut all = draft("see these");
    all.attachments = [&kept, &gone, &other].map(|p| attachment(p)).to_vec();
    app.set_composer_draft("2", all).await.unwrap();
    std::fs::remove_file(d.data.join("vfs").join(&gone[1..])).unwrap();
    let loaded = app.composer_draft("2").await.unwrap().unwrap();
    assert_eq!(loaded.text, "see these");
    assert_eq!(loaded.attachments, [attachment(&kept)]);
}

#[tokio::test]
async fn an_empty_draft_removes_the_stored_one() {
    let d = dirs();
    let app = app(&d);
    app.set_composer_draft("2", draft("x")).await.unwrap();
    app.set_composer_draft("2", UiDraft::default())
        .await
        .unwrap();
    assert_eq!(app.composer_draft("2").await.unwrap(), None);
}

#[tokio::test]
async fn only_a_listed_conversation_id_is_taken() {
    let d = dirs();
    let app = app(&d);
    for id in ["", "1", "x"] {
        let res = app.set_composer_draft(id, draft("x")).await;
        assert!(matches!(res, Err(AppError::Invalid(_))), "{id:?}: {res:?}");
    }
}

#[tokio::test]
async fn a_backup_holds_no_drafts() {
    let d = dirs();
    let app = app(&d);
    app.set_composer_draft("2", draft("zq-secret-draft-text"))
        .await
        .unwrap();
    drop(app);
    let archive = d.tmp.path().join("b.pidroid");
    export::export_dir(&d.data, &archive, "passphrase-for-tests").unwrap();
    let target: &Path = &d.tmp.path().join("restored");
    let digest = export::inspect_archive(&archive, "passphrase-for-tests")
        .unwrap()
        .digest;
    export::restore(
        target,
        &archive,
        "passphrase-for-tests",
        RestoreConfirm::Digest(digest),
    )
    .unwrap();
    let c = rusqlite::Connection::open(target.join("policy/policy.db")).unwrap();
    let rows: i64 = c
        .query_row("SELECT count(*) FROM composer_drafts", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 0);
    // The deleted row leaves no bytes behind in the archived database either.
    let bytes = std::fs::read(target.join("policy/policy.db")).unwrap();
    let needle = b"zq-secret-draft-text";
    assert!(!bytes.windows(needle.len()).any(|w| w == needle));
}

fn refusal(e: AppError) -> String {
    match e {
        AppError::Agent(AgentError::CannotWait(text)) => text.to_owned(),
        e => panic!("not a send refusal: {e:?}"),
    }
}

const TOO_LONG: &str = "This message is too long to send. Shorten it or attach it as a file.";
const TOO_MANY: &str = "Too many messages are waiting. Wait for the reply or press Stop.";

/// The message limit is checked before anything is stored, so the composer keeps the text.
#[tokio::test]
async fn a_message_over_a_mebibyte_is_refused_before_anything_is_stored() {
    let d = dirs();
    let app = app(&d);
    let text = "x".repeat((1 << 20) + 1);
    let e = app
        .submit_composer("2", &text, vec![], None, None)
        .await
        .unwrap_err();
    assert_eq!(refusal(e), TOO_LONG);
    assert_eq!(app.composer_draft("2").await.unwrap(), None);
    app.debug_begin_send("2", "r1", draft(&text[1..]))
        .await
        .unwrap();
}

#[tokio::test]
async fn pending_sends_are_bounded_in_count_per_conversation() {
    let d = dirs();
    let app = app(&d);
    for n in 0..21 {
        app.debug_begin_send("2", &format!("r{n}"), draft("m"))
            .await
            .unwrap();
    }
    let e = app.debug_begin_send("2", "more", draft("m")).await;
    assert_eq!(refusal(e.unwrap_err()), TOO_MANY);
    app.debug_begin_send("3", "elsewhere", draft("m"))
        .await
        .unwrap();
}

#[tokio::test]
async fn pending_sends_are_bounded_in_bytes() {
    let d = dirs();
    let app = app(&d);
    for n in 0..4 {
        app.debug_begin_send("2", &format!("r{n}"), draft(&"x".repeat(1 << 20)))
            .await
            .unwrap();
    }
    let e = app.debug_begin_send("2", "more", draft("y")).await;
    assert_eq!(refusal(e.unwrap_err()), TOO_MANY);
}

/// A process that ends between the send being kept and its admission.
#[tokio::test]
async fn a_send_the_app_died_on_is_back_in_the_draft() {
    let d = dirs();
    let first = app(&d);
    first
        .debug_begin_send("2", "r1", draft("half sent"))
        .await
        .unwrap();
    assert_eq!(first.composer_draft("2").await.unwrap(), None);
    drop(first);
    let second = app(&d);
    assert_eq!(
        second.composer_draft("2").await.unwrap(),
        Some(draft("half sent"))
    );
}
