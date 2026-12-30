use std::path::Path;
use std::sync::Arc;

use super::super::{lock, review_view, SkillKey, Skills, Staged, USER_VERSION};
use super::Snapshot;
use crate::skills::source::{RefKind, SkillSource};
use crate::ui::api::types::UiSkillProposal;

fn skills(dir: &Path) -> Arc<Skills> {
    std::fs::create_dir_all(dir.join("config")).unwrap();
    Skills::open(&dir.join("config"), &dir.join("vfs")).unwrap()
}

fn snapshot(md: &str) -> Snapshot {
    Snapshot {
        files: [("SKILL.md".to_string(), md.as_bytes().to_vec())].into(),
    }
}

fn md(name: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: D.\n---\n{body}\n")
}

/// Puts a proposal of skill `name` that is waiting for its diff, as a start leaves a stored one.
fn waiting(skills: &Skills, name: &str) {
    let snapshot = snapshot(&md(name, "New."));
    let hash = snapshot.digest();
    let review = review_view(name, &snapshot, hash, false);
    let view = UiSkillProposal {
        id: name.into(),
        name: name.into(),
        description: review.description,
        skill_md: review.skill_md,
        skill_md_more_bytes: 0,
        files: review.files,
        preview: Vec::new(),
        diff_rows: 0,
        diff_digest: String::new(),
        diff_unreadable: 0,
        scripts: 0,
        replaces: false,
        created_ms: None,
    };
    let staged = Staged {
        key: SkillKey::User(name.into()),
        version: USER_VERSION.into(),
        snapshot: Some(snapshot),
        hash,
        replaces: false,
        source: None,
        base: None,
        diff: None,
    };
    lock(&skills.proposals).push((view, staged));
}

#[test]
fn add_waits_for_the_diff() {
    let dir = tempfile::tempdir().unwrap();
    let skills = skills(dir.path());
    waiting(&skills, "trip");
    let err = skills.answer_proposal("trip", true).unwrap_err();
    assert_eq!(
        err.to_string(),
        "PiDroid is still comparing this skill. Try Add again in a moment."
    );
    assert!(!dir.path().join("vfs/files/skills/trip").exists());
    // It is still there to answer.
    skills.answer_proposal("trip", false).unwrap();
}

#[test]
fn a_comparison_that_panics_still_lists_every_proposal() {
    let dir = tempfile::tempdir().unwrap();
    let skills = skills(dir.path());
    waiting(&skills, "one");
    waiting(&skills, "two");
    *lock(&skills.compare_panics) = Some("one".into());
    skills.compare_all(vec![("one".into(), true), ("two".into(), true)]);
    let listed = skills.proposals();
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert_eq!(listed[0].preview[0].text, crate::ext::proposal::NOT_STORED);
    assert_eq!(listed[0].diff_unreadable, 1);
    assert_eq!(listed[1].diff_unreadable, 0);
    skills.answer_proposal("one", true).unwrap();
    assert!(dir.path().join("vfs/files/skills/one/SKILL.md").exists());
}

/// The diff an update shows and the files Turn on checks for come from one read.
#[test]
fn an_update_compares_the_files_it_holds_turn_on_to() {
    let dir = tempfile::tempdir().unwrap();
    let skills = skills(dir.path());
    let installed = dir.path().join("vfs/files/skills/trip");
    let fetched = dir.path().join("fetched");
    for (at, body) in [(&installed, "Installed."), (&fetched, "Fetched.")] {
        std::fs::create_dir_all(at).unwrap();
        std::fs::write(at.join("SKILL.md"), md("trip", body)).unwrap();
    }
    let edit = installed.join("SKILL.md");
    *lock(&skills.after_current_read) = Some(Box::new(move || {
        std::fs::write(edit, md("trip", "Edited.")).unwrap();
    }));
    let source = SkillSource {
        url: "https://example.com/r.git".into(),
        reference: String::new(),
        folder: String::new(),
        commit: "c".into(),
        kind: RefKind::Branch,
    };
    let review = skills
        .review_fetched(&fetched, source, None)
        .unwrap()
        .unwrap();
    let diff: Vec<&str> = review.preview.iter().map(|l| l.text.as_str()).collect();
    assert!(diff.contains(&"-Installed."), "{diff:?}");
}

/// A row as 2.5.0 stored it, with no counts and no digest, is compared at the start and listed with its diff.
#[tokio::test]
async fn a_row_as_2_5_0_stored_it_is_compared_at_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let skills = skills(dir.path());
    let policy = crate::policy::PolicyStore::open(&dir.path().join("policy.db")).unwrap();
    let text = md("trip", "New.");
    let digest = crate::ext::store::hex(&snapshot(&text).digest());
    let view = serde_json::json!({
        "id": "p1", "name": "trip", "description": "D.", "skill_md": text, "skill_md_more_bytes": 0,
        "files": [{"path": "SKILL.md", "bytes": text.len()}],
        "diff_from_current": "+New.", "diff_truncated": 0, "scripts": 0, "replaces": false
    })
    .to_string();
    policy
        .with_tx(|tx| {
            tx.execute(
                "INSERT INTO skill_proposals(id, name, view_json, digest, replaces, created_ms) \
                 VALUES ('p1', 'trip', ?1, ?2, 0, 1)",
                rusqlite::params![view, digest],
            )?;
            tx.execute(
                "INSERT INTO skill_proposal_files(proposal, path, bytes) VALUES ('p1', 'SKILL.md', ?1)",
                [text.as_bytes()],
            )?;
            Ok(())
        })
        .unwrap();
    skills.attach_proposals(policy);
    let listed = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let listed = skills.proposals();
            if !listed.is_empty() {
                break listed;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(listed[0].preview.iter().any(|row| row.text == "+New."));
    assert!(!listed[0].diff_digest.is_empty());
    assert_eq!(listed[0].diff_unreadable, 0);
}
