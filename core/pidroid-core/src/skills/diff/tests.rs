use std::path::Path;
use std::sync::Arc;

use super::super::{
    lock, review_view, ImportReview, SkillKey, Skills, Staged, PREVIEW_TEXT_BYTES, USER_VERSION,
};
use super::Snapshot;
use crate::review::diff::marker_name;
use crate::skills::source::{RefKind, SkillSource};
use crate::ui::api::types::{UiDiffOf, UiSkillProposal};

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

/// Gives the waiting proposal at `i` another file.
fn add_file(skills: &Skills, i: usize, path: &str, bytes: &[u8]) {
    let mut list = lock(&skills.proposals);
    let staged = &mut list[i].1;
    let snapshot = staged.snapshot.as_mut().unwrap();
    snapshot.files.insert(path.into(), bytes.to_vec());
    staged.hash = snapshot.digest();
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
        md: None,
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
    add_file(&skills, 0, "notes.md", b"n\n");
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

/// The proposal's card counts a file the process died comparing, and counts it no more once it is compared again.
#[test]
fn a_card_follows_what_the_process_died_comparing() {
    let dir = tempfile::tempdir().unwrap();
    let skills = skills(dir.path());
    waiting(&skills, "trip");
    let big = "\n".repeat(290_000).into_bytes();
    add_file(&skills, 0, "big.txt", &big);
    skills.compare_all(vec![("trip".into(), true)]);
    let card = skills.proposals().remove(0);
    assert_eq!(card.diff_unreadable, 0);

    // It dies while the diff is made again for the screen.
    let guard = crate::datadir::diff_guard_dir(dir.path());
    let spools = crate::datadir::diff_cache_dir(dir.path());
    std::fs::create_dir_all(&guard).unwrap();
    std::fs::write(guard.join(marker_name("big.txt", None, Some(&big[..]))), "").unwrap();
    std::fs::remove_dir_all(&spools).unwrap();
    let spool = skills
        .proposal_spool("trip", Some(&card.diff_digest))
        .unwrap()
        .unwrap();
    assert!(spool.has_closed());
    assert_eq!(skills.proposals()[0].diff_unreadable, 1);

    spool.retry(&spools, &guard);
    skills.recompare("trip");
    let card = skills.proposals().remove(0);
    assert_eq!(card.diff_unreadable, 0);
    assert!(card.diff_rows > 290_000);

    // The card counts a file left out, and the spool has it compared: opening the diff brings the card up to date,
    // whether the spool has to be made or is there already.
    let open = || {
        skills
            .proposal_spool("trip", Some(&card.diff_digest))
            .unwrap()
            .unwrap();
        skills.proposals()[0].diff_unreadable
    };
    let spool = spools.join(&card.diff_digest);
    let compared = std::fs::read(&spool).unwrap();
    let marker = guard.join(marker_name("big.txt", None, Some(&big[..])));
    std::fs::write(&marker, "").unwrap();
    std::fs::remove_file(&spool).unwrap();
    assert_eq!(open(), 1);
    let left_out = std::fs::read(&spool).unwrap();
    std::fs::remove_file(&marker).unwrap();
    std::fs::remove_file(&spool).unwrap();
    assert_eq!(open(), 0, "made again");
    std::fs::write(&spool, left_out).unwrap();
    assert_eq!(open(), 1, "there, with more left out");
    std::fs::write(&spool, compared).unwrap();
    assert_eq!(open(), 0, "there, with less left out");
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
    assert_eq!(listed[0].skill_md.text, text);
    // A new skill of SKILL.md alone: the preview is all there is.
    assert_eq!(listed[0].preview, vec![]);
    assert!(!listed[0].diff_digest.is_empty());
    assert_eq!(listed[0].diff_unreadable, 0);
}

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        w.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(bytes).unwrap();
    }
    w.finish().unwrap().into_inner()
}

fn text_of(kind: &str, id: &str, path: &str) -> UiDiffOf {
    UiDiffOf {
        kind: kind.into(),
        id: id.into(),
        commit: None,
        path: Some(path.into()),
    }
}

/// Every chunk of the text `of`, joined back into the text.
fn read(skills: &Skills, of: &UiDiffOf, digest: &str) -> Option<String> {
    let spool = skills.text_spool(of, Some(digest)).unwrap()?;
    let mut out = String::new();
    for n in 0..spool.summary().chunks {
        for row in spool.chunk(n).unwrap() {
            if !row.continued && !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&row.text);
        }
    }
    Some(out)
}

#[test]
fn all_of_a_long_skill_md_is_read_past_its_preview() {
    let dir = tempfile::tempdir().unwrap();
    let skills = skills(dir.path());
    let body = format!("{}\u{202E}end", "a line of text\r\n".repeat(30_000));
    let md = md("long", &body);
    assert!(md.len() > 256 * 1024);
    let archive = zip(&[("long/SKILL.md", md.as_bytes())]);
    let ImportReview::Skill(review) = skills.import(&archive).unwrap() else {
        panic!("a package");
    };
    assert!(review.skill_md.more);
    assert_eq!(review.skill_md.text.len(), PREVIEW_TEXT_BYTES);
    let of = text_of("skill_import", &review.id, "SKILL.md");
    let want = md.replace("\r\n", "\n").replace('\u{202E}', "\u{FFFD}");
    let got = read(&skills, &of, &review.skill_md.digest).unwrap();
    assert!(
        Some(got.as_str()) == want.strip_suffix('\n'),
        "{}",
        got.len()
    );
    // Another text's digest, a file it does not have, and another kind are refused.
    assert!(read(&skills, &of, &"0".repeat(64)).is_none());
    for of in [
        text_of("skill_import", &review.id, "other.md"),
        text_of("skill_proposal", &review.id, "SKILL.md"),
        text_of("package_import", &review.id, "skills/long"),
    ] {
        assert!(read(&skills, &of, &review.skill_md.digest).is_none());
    }
    // It goes with its review.
    let spool = dir.path().join("diff").join(&review.skill_md.digest);
    let spool = skills.diff_place().0.join(spool.file_name().unwrap());
    assert!(spool.exists());
    skills.approve_review(&review.id).unwrap();
    assert!(!spool.exists());
    assert!(read(&skills, &of, &review.skill_md.digest).is_none());
}

#[test]
fn a_folders_review_reads_the_text_it_hashed() {
    let dir = tempfile::tempdir().unwrap();
    let skills = skills(dir.path());
    let folder = dir.path().join("vfs/files/skills/trip");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("SKILL.md"), md("trip", "Shown.")).unwrap();
    let review = skills.review(&SkillKey::User("trip".into())).unwrap();
    std::fs::write(folder.join("SKILL.md"), md("trip", "Edited.")).unwrap();
    let of = text_of("skill_import", &review.id, "SKILL.md");
    let got = read(&skills, &of, &review.skill_md.digest).unwrap();
    assert!(got.ends_with("Shown."), "{got}");
    assert!(!review.skill_md.more);
    assert_eq!(review.skill_md.text, md("trip", "Shown."));
}

#[test]
fn a_packages_skills_and_prompts_are_read_whole() {
    let dir = tempfile::tempdir().unwrap();
    let skills = skills(dir.path());
    let md = md("trip", &"x\n".repeat(4_000));
    let prompt = "Review $1.\n".repeat(1_000);
    let archive = zip(&[
        (
            "package/package.json",
            br#"{"name":"p","version":"1.0.0","keywords":["pi-package"]}"#,
        ),
        ("package/skills/trip/SKILL.md", md.as_bytes()),
        ("package/prompts/review.md", prompt.as_bytes()),
    ]);
    let ImportReview::Package(review) = skills.import(&archive).unwrap() else {
        panic!("a skill");
    };
    for (path, preview, whole) in [
        ("skills/trip", &review.skills[0].skill_md, &md),
        ("prompts/review", &review.prompts[0].text, &prompt),
    ] {
        assert!(preview.more);
        let of = text_of("package_import", &review.id, path);
        let got = read(&skills, &of, &preview.digest).unwrap();
        assert!(got == whole.strip_suffix('\n').unwrap(), "{path}");
    }
}

/// A proposal that a start lists again has the preview, which no row stores.
#[tokio::test]
async fn a_proposals_text_is_read_until_it_is_answered() {
    let dir = tempfile::tempdir().unwrap();
    let skills = skills(dir.path());
    waiting(&skills, "trip");
    skills.compare_all(vec![("trip".into(), true)]);
    let shown = skills.proposals().remove(0);
    let of = text_of("skill_proposal", "trip", "SKILL.md");
    let got = read(&skills, &of, &shown.skill_md.digest).unwrap();
    assert_eq!(Some(got.as_str()), md("trip", "New.").strip_suffix('\n'));
    skills.answer_proposal("trip", false).unwrap();
    assert!(read(&skills, &of, &shown.skill_md.digest).is_none());
}
