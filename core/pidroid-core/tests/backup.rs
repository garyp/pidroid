//! The backup before a Pi Durable upgrade (W10, Phase 4b Task 5: F15, F32, G19, G22, R3, R4), the
//! format inventory and the release data-dir fixtures.
//!
//! A fixture (`tests/fixtures/datadir-<version>/`) is what that release leaves: `data/` is a
//! data directory captured by `capture_release_fixture` (run by `scripts/capture-datadir-fixture.sh`)
//! after the stamp exists, and `export.age` an export of it, made by that version (passphrase
//! [`FIXTURE_PASSPHRASE`]). Each release adds its own beside the earlier ones and never
//! overwrites one.

use crate::common;
use crate::common::ByKind;

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{script, test_cipher, test_config, within};
use pidroid_core::agent::{Agent, AgentError, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::backup::{
    self, backup_before_upgrade, BackupError, BackupOutcome, OpenedBy, RESTORED_MARKER, STAMP,
};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{self, Verb};
use pidroid_core::broker::{GrantScope, GrantSpec};
use pidroid_core::datadir::DataDir;
use pidroid_core::export::{self, RestoreConfirm};
use pidroid_core::mcp::{AnytypeTier, McpAuth, McpServer, McpStore, ANYTYPE_DEFAULT_PACKAGE};
use pidroid_core::policy::PolicyStore;
use pidroid_core::providers::custom::{CustomModel, CustomProvider};
use pidroid_core::providers::oauth::CHATGPT;
use pidroid_core::providers::{builtin, oauth_binding};
use pidroid_core::secrets::{Credential, OAuthCredential, SecretStore};
use pidroid_core::skills::SkillKey;
use pidroid_core::surfaces::BASIC_CATALOG_V1;
use pidroid_core::ui::api::types::UiSurfaceInput;
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::ScriptedServer;
use zeroize::Zeroizing;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const TOOL_READ: &str = include_str!("fixtures/anthropic_tool_read_resources.sse");
/// No request reaches it.
const NO_SERVER: &str = "http://127.0.0.1:9";

/// The 2.0.0 release fixture.
const FIXTURE_2_0_0: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/datadir-2.0.0");
/// The 2.1.0 release fixture: what the 2.0.0 one holds, and a second conversation
/// ([`FIXTURE_PROPOSE_PROMPT`]) with an update of the greeter extension left unanswered.
const FIXTURE_2_1_0: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/datadir-2.1.0");
/// The 2.2.0 release fixture: what the 2.1.0 one holds, the unanswered update stored with the
/// tool call that proposed it.
const FIXTURE_2_2_0: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/datadir-2.2.0");
/// The 2.3.0 release fixture: what the 2.2.0 one holds, a saved GitHub token, and for each of a
/// git push that deletes or overwrites, a page read and page opening, a saved permission, an
/// unused Once answer and a waiting card.
const FIXTURE_2_3_0: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/datadir-2.3.0");
/// The 2.4.0 release fixture: what the 2.2.0 one holds, a saved GitHub token, and named
/// permissions of past conversations, git, Tinfoil and the greeter in the states 2.4.0 stores.
const FIXTURE_2_4_0: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/datadir-2.4.0");
/// The 2.5.0 release fixture: what the 2.2.0 one holds, and the cache of fetched model lists
/// (`db/models.db`), which is empty.
const FIXTURE_2_5_0: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/datadir-2.5.0");
/// The 2.6.0 release fixture: what the 2.5.0 one holds, the unanswered update stored as a review
/// that waits for the user's answer.
const FIXTURE_2_6_0: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/datadir-2.6.0");
/// Every release fixture.
const FIXTURES: [&str; 7] = [
    FIXTURE_2_0_0,
    FIXTURE_2_1_0,
    FIXTURE_2_2_0,
    FIXTURE_2_3_0,
    FIXTURE_2_4_0,
    FIXTURE_2_5_0,
    FIXTURE_2_6_0,
];
/// The fixture export's passphrase (test only).
const FIXTURE_PASSPHRASE: &str = "fixture-passphrase-test-only";
/// What the capture puts in the fixture, and `release_fixture_opens` finds there.
const FIXTURE_PROMPT: &str = "Read the PiDroid README.";
/// The first message of the conversation in which the capture proposes the greeter update.
const FIXTURE_PROPOSE_PROMPT: &str = "propose the greeter update";
const FIXTURE_GRANT_ORIGIN: &str = "https://fixture.example.org";
/// The path of the fixture's `conversation` grant (`write`, prefix), granted in its one
/// conversation so a later build reads every lasting scope back.
const FIXTURE_CONVERSATION_PATH: &str = "/fs/files/notes";
const FIXTURE_MCP: &str = "fixture-docs";
const FIXTURE_ANYTYPE: &str = "anytype";
const FIXTURE_SIGN_IN: &str = "fixture-signin";
const FIXTURE_SKILL: &str = "fixture-skill";
const FIXTURE_EXTENSION: &str = "greeter";
const FIXTURE_PROVIDER: &str = "fixture-llm";
const FIXTURE_SURFACE_TEXT: &str = "Pinned in the 2.0.0 fixture";
/// The saved budget limits: 250 requests and 50 MiB a day.
const FIXTURE_LIMITS: (i64, i64) = (250, 50 << 20);
/// What every failure about the fixture says.
const RECAPTURE: &str = "a release's fixture is what that release wrote and is never \
                         re-captured: a later format change migrates its data (AGENTS.md, \"Data \
                         compatibility\"), and a later release adds its own fixture beside it";

/// Plenty of free space.
fn plenty(_: &Path) -> io::Result<u64> {
    Ok(u64::MAX)
}

/// `db/harness.db` under `root` with table `t` holding `rows` rows, in WAL mode (left open: its
/// WAL holds the rows, as a live Durable database's does).
fn make_db(root: &Path, rows: i64) -> rusqlite::Connection {
    let c = rusqlite::Connection::open(root.join("db/harness.db")).unwrap();
    c.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))
        .unwrap();
    c.execute_batch("PRAGMA wal_autocheckpoint=0; CREATE TABLE t(x INTEGER);")
        .unwrap();
    for i in 0..rows {
        c.execute("INSERT INTO t VALUES (?1)", [i]).unwrap();
    }
    c
}

fn rows(db: &Path) -> Vec<i64> {
    let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    let mut s = c.prepare("SELECT x FROM t ORDER BY x").unwrap();
    s.query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn stamp(root: &Path) -> Option<String> {
    std::fs::read_to_string(root.join("db").join(STAMP)).ok()
}

fn stamp_of(v: &str) -> String {
    serde_json::to_string(&OpenedBy { durable: v.into() }).unwrap()
}

fn set_stamp(root: &Path, v: &str) {
    std::fs::write(root.join("db").join(STAMP), stamp_of(v)).unwrap();
}

fn backups(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = match std::fs::read_dir(root.join("backups")) {
        Ok(d) => d
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect(),
        Err(_) => vec![],
    };
    names.sort();
    names
}

fn audit_kinds(root: &Path, kind: &str) -> Vec<Value> {
    PolicyStore::open(&root.join("policy/policy.db"))
        .unwrap()
        .audit_tail(100)
        .unwrap()
        .into_iter()
        .filter(|r| r.kind == kind)
        .map(|r| r.detail)
        .collect()
}

fn sha256(path: &Path) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(std::fs::read(path).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A fresh directory (no `harness.db`) is only stamped.
#[test]
fn fresh_dir_stamps_no_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::open(tmp.path().to_path_buf()).unwrap();
    assert_eq!(
        backup_before_upgrade(&dir, "1.8.0", plenty).unwrap(),
        BackupOutcome::Fresh
    );
    assert_eq!(stamp(tmp.path()).as_deref(), Some(&*stamp_of("1.8.0")));
    assert_eq!(backups(tmp.path()), Vec::<String>::new());
}

/// F32: a missing or unreadable stamp next to an existing `harness.db` (after the release, a
/// real state) backs up first.
#[test]
fn missing_stamp_with_db_backs_up() {
    for broken in [None, Some("{not json"), Some(r#"{"durable":"../x"}"#)] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::open(tmp.path().to_path_buf()).unwrap();
        let _db = make_db(tmp.path(), 3);
        if let Some(text) = broken {
            std::fs::write(tmp.path().join("db").join(STAMP), text).unwrap();
        }
        match backup_before_upgrade(&dir, "1.8.0", plenty).unwrap() {
            BackupOutcome::BackedUp {
                from: None, path, ..
            } => {
                assert_eq!(
                    path,
                    tmp.path().join("backups/pre-durable-1.8.0/harness.db")
                );
                assert_eq!(rows(&path), vec![0, 1, 2], "{broken:?}");
            }
            other => panic!("{broken:?}: {other:?}"),
        }
        assert_eq!(stamp(tmp.path()).as_deref(), Some(&*stamp_of("1.8.0")));
        assert_eq!(
            audit_kinds(tmp.path(), "BackupMade")[0]["from"],
            json!(""),
            "{broken:?}"
        );
    }
}

/// A stamp that names the bundled version changes nothing.
#[test]
fn same_version_no_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::open(tmp.path().to_path_buf()).unwrap();
    let _db = make_db(tmp.path(), 1);
    set_stamp(tmp.path(), "1.8.0");
    assert_eq!(
        backup_before_upgrade(&dir, "1.8.0", plenty).unwrap(),
        BackupOutcome::Unchanged
    );
    assert_eq!(backups(tmp.path()), Vec::<String>::new());
    assert!(audit_kinds(tmp.path(), "BackupMade").is_empty());
}

/// A version change copies `harness.db` (WAL included) with the backup API: the copy opens,
/// its rows equal the source's, `BackupMade` is audited, and only then is the stamp written.
#[test]
fn version_change_backs_up_then_stamps() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::open(tmp.path().to_path_buf()).unwrap();
    let db = make_db(tmp.path(), 50);
    assert!(
        std::fs::metadata(tmp.path().join("db/harness.db-wal"))
            .unwrap()
            .len()
            > 0,
        "the rows are in the WAL"
    );
    set_stamp(tmp.path(), "1.7.0");
    let outcome = backup_before_upgrade(&dir, "1.8.0", plenty).unwrap();
    let BackupOutcome::BackedUp { from, path, bytes } = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(from.as_deref(), Some("1.7.0"));
    assert_eq!(
        path,
        tmp.path().join("backups/pre-durable-1.8.0/harness.db")
    );
    assert_eq!(bytes, std::fs::metadata(&path).unwrap().len());
    assert_eq!(rows(&path), (0..50).collect::<Vec<_>>());
    assert_eq!(rows(&tmp.path().join("db/harness.db")), rows(&path));
    let made = audit_kinds(tmp.path(), "BackupMade");
    assert_eq!(
        made,
        vec![json!({"from": "1.7.0", "to": "1.8.0", "bytes": bytes})]
    );
    assert_eq!(stamp(tmp.path()).as_deref(), Some(&*stamp_of("1.8.0")));
    assert_eq!(backups(tmp.path()), ["pre-durable-1.8.0"]);
    drop(db);
}

/// Putting the pre-update copy back removes the stamp last (review I1): a crash before the copy
/// is renamed into place, or after it but before the stamp goes, leaves the stamp naming the
/// bundled version, so the next start makes no backup and the only pre-update copy is never
/// overwritten by the migrated live database. Once the restore finishes, the next start backs
/// the restored database up again, and the copy still holds the pre-update rows.
#[test]
fn restore_preupdate_copy_crash_keeps_the_copy() {
    use pidroid_core::backup::{debug_restore_preupdate_stop, restore_preupdate_copy, RestoreStop};
    for stop in [RestoreStop::BeforeRename, RestoreStop::BeforeStamp] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::open(tmp.path().to_path_buf()).unwrap();
        let db = make_db(tmp.path(), 3);
        set_stamp(tmp.path(), "1.7.0");
        backup_before_upgrade(&dir, "1.8.0", plenty).unwrap();
        let copy = tmp.path().join("backups/pre-durable-1.8.0/harness.db");
        let copy_hash = sha256(&copy);
        // The update's changes to the live database (as a migration would make).
        db.execute("INSERT INTO t VALUES (100)", []).unwrap();
        drop(db);

        assert!(
            debug_restore_preupdate_stop(&dir, stop).unwrap(),
            "{stop:?}"
        );
        assert_eq!(
            stamp(tmp.path()).as_deref(),
            Some(&*stamp_of("1.8.0")),
            "{stop:?}: the stamp went before the copy was in place"
        );
        // The next start: no backup, the copy untouched.
        let outcome = backup_before_upgrade(&dir, "1.8.0", plenty).unwrap();
        assert_eq!(outcome, BackupOutcome::Unchanged, "{stop:?}");
        assert_eq!(
            sha256(&copy),
            copy_hash,
            "{stop:?}: the copy was overwritten"
        );
        assert_eq!(backups(tmp.path()), ["pre-durable-1.8.0"], "{stop:?}");

        // Trying again finishes the restore: the live rows are the copy's, the stamp is gone.
        assert!(restore_preupdate_copy(&dir).unwrap());
        assert_eq!(
            rows(&tmp.path().join("db/harness.db")),
            vec![0, 1, 2],
            "{stop:?}"
        );
        assert!(!tmp.path().join("db/harness.db-wal").exists(), "{stop:?}");
        assert_eq!(stamp(tmp.path()), None, "{stop:?}");
        assert_eq!(sha256(&copy), copy_hash, "{stop:?}");
        // The next start backs the restored database up again; the copy keeps the same rows.
        let outcome = backup_before_upgrade(&dir, "1.8.0", plenty).unwrap();
        assert!(
            matches!(outcome, BackupOutcome::BackedUp { from: None, .. }),
            "{stop:?}: {outcome:?}"
        );
        assert_eq!(rows(&copy), vec![0, 1, 2], "{stop:?}");
        assert_eq!(stamp(tmp.path()).as_deref(), Some(&*stamp_of("1.8.0")));
    }
}

/// One generation: a second upgrade's copy replaces the first.
#[test]
fn one_generation_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::open(tmp.path().to_path_buf()).unwrap();
    let db = make_db(tmp.path(), 2);
    set_stamp(tmp.path(), "1.7.0");
    backup_before_upgrade(&dir, "1.8.0", plenty).unwrap();
    db.execute("INSERT INTO t VALUES (2)", []).unwrap();
    let outcome = backup_before_upgrade(&dir, "1.9.0", plenty).unwrap();
    assert!(
        matches!(&outcome, BackupOutcome::BackedUp { from: Some(f), .. } if f == "1.8.0"),
        "{outcome:?}"
    );
    assert_eq!(backups(tmp.path()), ["pre-durable-1.9.0"]);
    assert_eq!(
        rows(&tmp.path().join("backups/pre-durable-1.9.0/harness.db")),
        [0, 1, 2]
    );
    assert_eq!(
        backup::preupdate_copy(tmp.path()),
        Some(tmp.path().join("backups/pre-durable-1.9.0/harness.db"))
    );
}

/// Review Focus 5: on a nearly full disk the backup fails, the upgrade does not run (the stamp
/// stays), the refusal names the space needed, and the original is untouched.
#[test]
fn backup_enospc_refuses_upgrade() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::open(tmp.path().to_path_buf()).unwrap();
    let db = make_db(tmp.path(), 1);
    // About 3 MiB of rows, so the space needed is a few MB.
    db.execute_batch(
        "CREATE TABLE big(b BLOB);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 48)
         INSERT INTO big SELECT randomblob(65536) FROM n;",
    )
    .unwrap();
    drop(db);
    set_stamp(tmp.path(), "1.7.0");
    let db_path = tmp.path().join("db/harness.db");
    let wal = tmp.path().join("db/harness.db-wal");
    let size = std::fs::metadata(&db_path).unwrap().len()
        + std::fs::metadata(&wal).map(|m| m.len()).unwrap_or(0);
    let needed = size + size.div_ceil(10);
    let needed_mb = needed.div_ceil(1 << 20);
    let (before_db, before_wal) = (sha256(&db_path), std::fs::read(&wal).ok());
    let free = |_: &Path| Ok(needed - 1);
    let err = backup_before_upgrade(&dir, "1.8.0", free).unwrap_err();
    assert_eq!(err, BackupError::NoSpace { needed_mb });
    assert_eq!(
        err.to_string(),
        format!(
            "PiDroid needs {needed_mb} MB free to back up your conversations before updating \
             them. Free some space and open PiDroid again."
        )
    );
    assert!(needed_mb >= 3, "{needed_mb}");
    assert_eq!(stamp(tmp.path()).as_deref(), Some(&*stamp_of("1.7.0")));
    assert_eq!(sha256(&db_path), before_db);
    assert_eq!(std::fs::read(&wal).ok(), before_wal);
    assert!(backup::preupdate_copy(tmp.path()).is_none());
    assert!(audit_kinds(tmp.path(), "BackupMade").is_empty());
    // Exactly enough space goes ahead.
    let free = |_: &Path| Ok(needed);
    assert!(matches!(
        backup_before_upgrade(&dir, "1.8.0", free).unwrap(),
        BackupOutcome::BackedUp { .. }
    ));
}

/// Final review Important 1: an interrupted backup's leftover `.partial-*` copy is removed before
/// the free-space check, so its space counts as free and it cannot lock the user out.
#[test]
fn backup_stale_partial_does_not_count_against_space() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::open(tmp.path().to_path_buf()).unwrap();
    let db = make_db(tmp.path(), 4);
    drop(db);
    set_stamp(tmp.path(), "1.7.0");
    let size = std::fs::metadata(tmp.path().join("db/harness.db"))
        .unwrap()
        .len()
        + std::fs::metadata(tmp.path().join("db/harness.db-wal"))
            .map(|m| m.len())
            .unwrap_or(0);
    let needed = size + size.div_ceil(10);
    // A crash after the copy leaves a partial of about the database's size.
    assert!(backup::debug_backup_stop_after_copy(&dir, "1.8.0", plenty).is_err());
    let left = backups(tmp.path());
    assert!(
        left.len() == 1 && left[0].starts_with(".partial-"),
        "{left:?}"
    );
    let partial = tmp.path().join("backups").join(&left[0]);
    // The disk reports exactly enough only once the partial is gone (as it would be).
    let free =
        |_: &Path| -> io::Result<u64> { Ok(if partial.exists() { needed - 1 } else { needed }) };
    assert!(matches!(
        backup_before_upgrade(&dir, "1.8.0", free).unwrap(),
        BackupOutcome::BackedUp { .. }
    ));
    assert!(!partial.exists());
    assert_eq!(backups(tmp.path()), ["pre-durable-1.8.0"]);
}

/// Final review Minor 3: a restore staging folder left in `db/` by a crash is removed at the next
/// start (and by the next restore), and never exported.
#[test]
fn stale_restore_staging_removed_and_not_exported() {
    export::debug_set_work_factor(Some(10));
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let leftover = root.join("db/.harness-restore-crashed");
    let plant = || {
        std::fs::create_dir_all(&leftover).unwrap();
        rusqlite::Connection::open(leftover.join("harness.db"))
            .unwrap()
            .execute_batch("CREATE TABLE t(x INTEGER);")
            .unwrap();
    };
    {
        let dir = DataDir::open(root.clone()).unwrap();
        make_db(&root, 2);
        set_stamp(&root, "0.0.1");
        backup_before_upgrade(&dir, "1.8.0", plenty).unwrap();
        plant();
        // Exported before any start removes it: the archive leaves it out.
        drop(dir);
        let archive = tmp.path().join("out.age");
        export::export_dir(&root, &archive, "pass").unwrap();
        let names = archive_names(&archive, "pass");
        assert!(
            names.iter().all(|n| !n.contains(".harness-restore-")),
            "{names:?}"
        );
        assert!(names.iter().any(|n| n == "db/harness.db"), "{names:?}");
        // The next start (stamp unchanged) removes it.
        let dir = DataDir::open(root.clone()).unwrap();
        assert_eq!(
            backup_before_upgrade(&dir, "1.8.0", plenty).unwrap(),
            BackupOutcome::Unchanged
        );
        assert!(!leftover.exists());
        // So does the next restore of the pre-update copy.
        plant();
        assert!(backup::restore_preupdate_copy(&dir).unwrap());
        assert!(!leftover.exists());
        let left: Vec<_> = std::fs::read_dir(root.join("db"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".harness-restore-"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }
}

/// R4: a stamp newer than the bundled version (a restored newer export) refuses: no backup,
/// no new stamp, and the agent does not open the database.
#[tokio::test]
async fn newer_than_bundled_stamp_refuses() {
    let tmp = tempfile::tempdir().unwrap();
    {
        let dir = DataDir::open(tmp.path().to_path_buf()).unwrap();
        make_db(tmp.path(), 2);
        set_stamp(tmp.path(), "1.9.0");
        let err = backup_before_upgrade(&dir, "1.8.0", plenty).unwrap_err();
        assert_eq!(
            err,
            BackupError::Newer {
                stamp: "1.9.0".into(),
                bundled: "1.8.0".into()
            }
        );
        // A restored export from a newer version refuses the same way.
        std::fs::write(tmp.path().join("db").join(RESTORED_MARKER), b"").unwrap();
        assert!(matches!(
            backup_before_upgrade(&dir, "1.8.0", plenty),
            Err(BackupError::Newer { .. })
        ));
        assert_eq!(backups(tmp.path()), Vec::<String>::new());
        assert_eq!(stamp(tmp.path()).as_deref(), Some(&*stamp_of("1.9.0")));
    }
    // Through the agent, with this build's own version.
    let newer = format!("{}.0.0", 1000);
    set_stamp(tmp.path(), &newer);
    let before = sha256(&tmp.path().join("db/harness.db"));
    let res = within("start", Agent::start(test_config(tmp.path(), NO_SERVER))).await;
    assert!(
        matches!(res, Err(AgentError::Backup(BackupError::Newer { .. }))),
        "{:?}",
        res.err()
    );
    assert_eq!(sha256(&tmp.path().join("db/harness.db")), before);
    assert_eq!(backups(tmp.path()), Vec::<String>::new());
}

/// R4: the copy is synced and renamed into place before the stamp is written. A crash after
/// the copy (before the rename) leaves only a partial copy: no pre-update copy is offered, the
/// stamp is the old one, and the next start backs up again and removes the partial one.
#[test]
fn backup_synced_and_renamed_before_stamp() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::open(tmp.path().to_path_buf()).unwrap();
    let _db = make_db(tmp.path(), 4);
    set_stamp(tmp.path(), "1.7.0");
    assert!(backup::debug_backup_stop_after_copy(&dir, "1.8.0", plenty).is_err());
    let left = backups(tmp.path());
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].starts_with(".partial-"), "{left:?}");
    assert!(
        tmp.path()
            .join("backups")
            .join(&left[0])
            .join("harness.db")
            .is_file(),
        "the copy was written"
    );
    assert!(backup::preupdate_copy(tmp.path()).is_none());
    assert_eq!(stamp(tmp.path()).as_deref(), Some(&*stamp_of("1.7.0")));
    assert!(audit_kinds(tmp.path(), "BackupMade").is_empty());

    assert!(matches!(
        backup_before_upgrade(&dir, "1.8.0", plenty).unwrap(),
        BackupOutcome::BackedUp { .. }
    ));
    assert_eq!(backups(tmp.path()), ["pre-durable-1.8.0"]);
    assert_eq!(stamp(tmp.path()).as_deref(), Some(&*stamp_of("1.8.0")));
}

/// F32's departure: a restored export from an older version is not backed up (the archive is
/// the copy); the stamp is written and the marker removed.
#[test]
fn restored_older_export_not_backed_up() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::open(tmp.path().to_path_buf()).unwrap();
    let _db = make_db(tmp.path(), 1);
    set_stamp(tmp.path(), "1.7.0");
    std::fs::write(tmp.path().join("db").join(RESTORED_MARKER), b"").unwrap();
    assert_eq!(
        backup_before_upgrade(&dir, "1.8.0", plenty).unwrap(),
        BackupOutcome::RestoredExport {
            from: Some("1.7.0".into())
        }
    );
    assert_eq!(backups(tmp.path()), Vec::<String>::new());
    assert!(!tmp.path().join("db").join(RESTORED_MARKER).exists());
    assert_eq!(stamp(tmp.path()).as_deref(), Some(&*stamp_of("1.8.0")));
}

/// `backups/` is never exported, a restore empties it, and the restored data keeps the
/// exporting install's stamp, marked as restored.
#[tokio::test]
async fn backups_not_exported() {
    export::debug_set_work_factor(Some(10));
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    {
        let dir = DataDir::open(root.clone()).unwrap();
        make_db(&root, 3);
        set_stamp(&root, "0.0.1");
        backup_before_upgrade(&dir, "1.8.0", plenty).unwrap();
    }
    assert_eq!(backups(&root), ["pre-durable-1.8.0"]);
    let archive = tmp.path().join("out.age");
    export::export_dir(&root, &archive, "pass").unwrap();
    let names = archive_names(&archive, "pass");
    assert!(names.iter().all(|n| !n.starts_with("backups")), "{names:?}");
    assert!(!names.iter().any(|n| n.ends_with(STAMP)), "{names:?}");
    assert_eq!(manifest(&archive, "pass")["durable"], json!("1.8.0"));

    let summary = export::inspect_archive(&archive, "pass").unwrap();
    assert_eq!(summary.durable.as_deref(), Some("1.8.0"));
    export::restore(
        &root,
        &archive,
        "pass",
        RestoreConfirm::Digest(summary.digest),
    )
    .unwrap();
    assert_eq!(backups(&root), Vec::<String>::new());
    assert!(backup::preupdate_copy(&root).is_none());
    assert_eq!(stamp(&root).as_deref(), Some(&*stamp_of("1.8.0")));
    assert!(root.join("db").join(RESTORED_MARKER).exists());
}

/// A question and its answer come back with the conversations alone, and a search finds them.
#[tokio::test]
async fn a_question_and_its_answer_come_back_with_the_conversations() {
    export::debug_set_work_factor(Some(10));
    let call = common::tool_call_sse(
        "ask_user",
        &json!({"question": "Which colour?", "options": ["red", "green"]}),
    );
    let server =
        ScriptedServer::start(vec![("/v1/messages", vec![script(&call), script(HELLO)])]).await;
    let tmp = tempfile::tempdir().unwrap();
    let (from, to) = (tmp.path().join("from"), tmp.path().join("to"));
    let app = app_on(&from, &server.origin());
    app.set_ui_visible(true);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    common::ask_and_answer(&app, &from).await;
    within("shutdown", app.shutdown()).await.unwrap();

    let archive = tmp.path().join("out.age");
    export::export_dir(&from, &archive, "pass").unwrap();
    let summary = export::inspect_archive(&archive, "pass").unwrap();
    export::restore_with_keys(
        &to,
        &archive,
        "pass",
        RestoreConfirm::Digest(summary.digest),
        &export::Parts::from([export::Part::Conversations]),
        &|| unreachable!("the archive holds no keys"),
    )
    .unwrap();
    let app = app_on(&to, &server.origin());
    app.set_ui_visible(true);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let found = within("search", app.search_conversations("green"))
        .await
        .unwrap();
    assert_eq!(found.hits.len(), 1, "{found:?}");
    let hit = &found.hits[0];
    assert_eq!((hit.who.as_str(), hit.excerpt.as_str()), ("user", "green"));
    within("open", app.open_conversation(&hit.id))
        .await
        .unwrap();
    assert!(within("show", app.show_entry(&hit.id, &hit.entry_id))
        .await
        .unwrap());
    let shown = app.watch_conversation().borrow().clone();
    let entry = shown.items.iter().find(|i| i.key == hit.entry_id).unwrap();
    assert_eq!(entry.exchange.as_ref().unwrap().question, "Which colour?");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// An archived conversation is archived after a restore.
#[tokio::test]
async fn an_archived_conversation_comes_back_archived() {
    export::debug_set_work_factor(Some(10));
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let tmp = tempfile::tempdir().unwrap();
    let (from, to) = (tmp.path().join("from"), tmp.path().join("to"));
    let app = app_on(&from, &server.origin());
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    within("submit", app.submit_text("Trip", vec![]))
        .await
        .unwrap();
    let id = app.selected_conversation().unwrap();
    within(
        "archive",
        app.set_conversation_meta(&id, None, None, Some(true)),
    )
    .await
    .unwrap();
    within("shutdown", app.shutdown()).await.unwrap();

    let archive = tmp.path().join("out.age");
    export::export_dir(&from, &archive, "pass").unwrap();
    let summary = export::inspect_archive(&archive, "pass").unwrap();
    export::restore_with_keys(
        &to,
        &archive,
        "pass",
        RestoreConfirm::Digest(summary.digest),
        &export::Parts::from([export::Part::Conversations]),
        &|| unreachable!("the archive holds no keys"),
    )
    .unwrap();
    let app = app_on(&to, &server.origin());
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let mut list = app.watch_conversations();
    let rows = within("list", list.wait_for(|l| !l.is_empty()))
        .await
        .unwrap()
        .clone();
    assert!(rows.iter().any(|r| r.id == id && r.archived), "{rows:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// 2.5.0 stored no archived state: every conversation opens unarchived.
#[tokio::test]
async fn release_2_5_0_fixture_opens_with_nothing_archived() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let tmp = fixture_copy(FIXTURE_2_5_0);
    let app = open_release(FIXTURE_2_5_0, tmp.path(), &server.origin()).await;
    let mut list = app.watch_conversations();
    let rows = within("list", list.wait_for(|l| !l.is_empty()))
        .await
        .unwrap()
        .clone();
    assert!(rows.iter().all(|r| !r.archived), "{rows:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The member names of an export.
fn archive_names(archive: &Path, pass: &str) -> Vec<String> {
    let mut a = tar::Archive::new(decrypt(archive, pass));
    a.entries()
        .unwrap()
        .map(|e| e.unwrap().path().unwrap().to_string_lossy().into_owned())
        .collect()
}

fn manifest(archive: &Path, pass: &str) -> Value {
    let mut a = tar::Archive::new(decrypt(archive, pass));
    for e in a.entries().unwrap() {
        let mut e = e.unwrap();
        if e.path().unwrap().to_str() == Some("manifest.json") {
            let mut s = String::new();
            e.read_to_string(&mut s).unwrap();
            return serde_json::from_str(&s).unwrap();
        }
    }
    panic!("no manifest")
}

fn decrypt(archive: &Path, pass: &str) -> std::io::Cursor<Vec<u8>> {
    let bytes = std::fs::read(archive).unwrap();
    let d = age::Decryptor::new(&bytes[..]).unwrap();
    let id = age::scrypt::Identity::new(pass.to_string().into());
    let mut r = d
        .decrypt(std::iter::once(&id as &dyn age::Identity))
        .unwrap();
    let mut out = vec![];
    r.read_to_end(&mut out).unwrap();
    std::io::Cursor::new(out)
}

fn app_on(root: &Path, origin: &str) -> Arc<App> {
    App::new(AppConfig::new(
        test_config(root, origin),
        RecordingPlatform::new(),
    ))
}

/// R3: Settings → Backup offers "Restore the copy from before the update" only when a copy
/// exists; with one, it puts the conversations back as they were before the upgrade, and the
/// copy stays.
#[tokio::test]
async fn restore_preupdate_copy_only_when_present() {
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        (0..4).map(|_| script(HELLO)).collect(),
    )])
    .await;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = app_on(root, &server.origin());
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    assert!(!app.has_preupdate_copy());
    assert!(matches!(
        within("restore", app.restore_preupdate_copy()).await,
        Err(AppError::Invalid(_))
    ));
    assert_eq!(app.status(), AppStatus::Running, "nothing was stopped");
    within("first", app.submit("before the update", "r1"))
        .await
        .unwrap();
    within("shutdown", app.shutdown()).await.unwrap();

    // An older Durable opened it last: the next start backs it up.
    set_stamp(root, "0.0.1");
    let app = app_on(root, &server.origin());
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    assert!(app.has_preupdate_copy());
    let before = transcript(&app).await;
    assert_eq!(before.len(), 2, "{before:?}");
    within("second", app.submit("after the update", "r2"))
        .await
        .unwrap();
    assert_eq!(transcript(&app).await.len(), 4);

    let status = within("restore", app.restore_preupdate_copy())
        .await
        .unwrap();
    assert_eq!(status, AppStatus::Running);
    assert_eq!(transcript(&app).await, before);
    assert!(app.has_preupdate_copy(), "the copy stays");
    assert_eq!(
        stamp(root).as_deref(),
        Some(&*stamp_of(pidroid_runtime_version()))
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

fn pidroid_runtime_version() -> &'static str {
    pidroid_core::agent::DURABLE_VERSION
}

async fn transcript(app: &App) -> Vec<(String, String)> {
    app.with_agent(async |a| a.transcript().await.unwrap())
        .await
        .unwrap()
}

// ---------------------------------------------------------------------------------------------
// The release fixtures (G22) and the format inventory (G19).
// ---------------------------------------------------------------------------------------------

/// Copies `from` into `to`, recursively.
/// Copies a tree with the modes PiDroid gives its data directory (0700 directories, 0600
/// files): git keeps neither, and the key directory refuses group or other access.
fn copy_tree(from: &Path, to: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(to).unwrap();
    std::fs::set_permissions(to, std::fs::Permissions::from_mode(0o700)).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dst = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &dst);
        } else {
            std::fs::copy(e.path(), &dst).unwrap();
            std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }
}

/// Every file under `root`, relative.
fn files_under(root: &Path) -> Vec<PathBuf> {
    walkdir::WalkDir::new(root)
        .into_iter()
        .map(|e| e.unwrap())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.path().strip_prefix(root).unwrap().to_path_buf())
        .collect()
}

fn fixture_data(fixture: &str) -> PathBuf {
    let data = Path::new(fixture).join("data");
    assert!(
        data.is_dir(),
        "no fixture at {}: {RECAPTURE}",
        data.display()
    );
    data
}

/// The fixture's data directory, copied to a fresh temporary directory.
fn fixture_copy(fixture: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    copy_tree(&fixture_data(fixture), tmp.path());
    tmp
}

/// Each fixture holds no key but the test wrapper's: the key file is wrapped by `PlainKey` (a
/// test wrapper, never the Keystore), `keys/` holds only it and the sealed file, and every
/// stored credential is a test value.
#[test]
fn fixture_holds_no_key_but_test_wrapper() {
    for fixture in FIXTURES {
        holds_only_test_keys(fixture);
    }
}

fn holds_only_test_keys(fixture: &str) {
    let data = fixture_data(fixture);
    let mut keys: Vec<String> = std::fs::read_dir(data.join("keys"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    keys.sort();
    assert_eq!(keys, ["secret.key", "secrets.sealed"], "{RECAPTURE}");
    let head = std::fs::read(data.join("keys/secret.key")).unwrap();
    assert_eq!(
        head[0],
        pidroid_core::secrets::KEY_FILE_FORMAT,
        "key file format: {RECAPTURE}"
    );
    assert_eq!(
        head[1], 0,
        "the key file is not PlainKey-wrapped: {RECAPTURE}"
    );
    for f in files_under(&data) {
        let name = f.to_string_lossy().to_lowercase();
        assert!(
            !(name.ends_with(".jks") || name.ends_with(".keystore") || name.contains("private")),
            "{name}: {RECAPTURE}"
        );
    }
    let tmp = fixture_copy(fixture);
    let dir = Arc::new(DataDir::open(tmp.path().to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(dir.clone()).unwrap();
    let secrets = SecretStore::open(dir.secrets_file(), test_cipher(tmp.path()), policy);
    let names: Vec<String> = secrets
        .list()
        .unwrap()
        .into_iter()
        .map(|(b, _)| b.name)
        .collect();
    assert!(names.len() >= 3, "{names:?}: {RECAPTURE}");
    for name in names {
        let (_, credential) = secrets.credential_for_test(&name).unwrap().unwrap();
        let values = match credential {
            Credential::ApiKey { key } => vec![key.to_string()],
            Credential::Oauth(o) => vec![o.access.to_string(), o.refresh.to_string()],
        };
        for v in values {
            assert!(
                v.starts_with("test"),
                "{name} holds a non-test value: {RECAPTURE}"
            );
        }
    }
}

async fn open_release(fixture: &str, root: &Path, origin: &str) -> Arc<App> {
    let app = App::new(AppConfig::new(
        common::config_without_key(root, origin),
        RecordingPlatform::new(),
    ));
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::Running,
        "{RECAPTURE}"
    );
    // The stores the release wrote at older versions are migrated.
    let user_version = |p: &Path| -> i64 {
        rusqlite::Connection::open_with_flags(p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(
        user_version(&root.join("policy/policy.db")),
        pidroid_core::policy::SCHEMA_VERSION
    );
    assert_eq!(
        user_version(&root.join("db/surfaces.db")),
        pidroid_core::surfaces::SURFACES_VERSION
    );
    // ...to the schema a fresh store has, table for table.
    let schema = |p: &Path| -> Vec<(String, String, Option<String>)> {
        let c =
            rusqlite::Connection::open_with_flags(p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap();
        let mut stmt = c
            .prepare("SELECT type, name, sql FROM sqlite_schema ORDER BY type, name")
            .unwrap();
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        rows.collect::<rusqlite::Result<_>>().unwrap()
    };
    let fresh = tempfile::tempdir().unwrap();
    drop(PolicyStore::open(&fresh.path().join("policy.db")).unwrap());
    drop(pidroid_core::surfaces::SurfaceStore::open(fresh.path()).unwrap());
    assert_eq!(
        schema(&root.join("policy/policy.db")),
        schema(&fresh.path().join("policy.db"))
    );
    assert_eq!(
        schema(&root.join("db/surfaces.db")),
        schema(&fresh.path().join("surfaces.db"))
    );
    let fixture_stamp: OpenedBy = serde_json::from_slice(
        &std::fs::read(fixture_data(fixture).join("db").join(STAMP)).unwrap(),
    )
    .unwrap();
    assert_eq!(
        backup::preupdate_copy(root).is_some(),
        fixture_stamp.durable != pidroid_runtime_version(),
        "a Durable change backs the fixture up"
    );
    let read = conversation_starting(&app, FIXTURE_PROMPT).await;
    assert!(read.len() >= 2, "{read:?}");
    let grants = app.grants().await.unwrap();
    assert!(
        grants.iter().any(|g| g.verb == "read"
            && g.path == common::net(FIXTURE_GRANT_ORIGIN).as_str()
            && g.scope == "always"),
        "{grants:?}"
    );
    let conversations = app.watch_conversations().borrow().clone();
    assert!(
        grants.iter().any(|g| g.verb == "write"
            && g.path == FIXTURE_CONVERSATION_PATH
            && g.mode == "allow"
            && g.scope == "conversation"
            && g.conversation
                .as_ref()
                .is_some_and(|c| conversations.iter().any(|v| &v.id == c))),
        "the conversation grant: {grants:?}; {RECAPTURE}"
    );
    let shown = app.mcp_servers().await.unwrap();
    let signed_in = shown.iter().find(|s| s.name == FIXTURE_SIGN_IN);
    assert!(
        signed_in.is_some_and(|s| s.auth_kind == "oauth"
            && s.has_token
            && s.sign_in_need.is_none()
            && s.auth_host.as_deref() == Some("auth.fixture.example.org")),
        "the fixture's MCP sign-in: {signed_in:?}; {RECAPTURE}"
    );
    let servers: Vec<String> = shown.into_iter().map(|s| s.name).collect();
    assert!(
        servers.contains(&FIXTURE_MCP.to_string())
            && servers.contains(&FIXTURE_ANYTYPE.to_string())
            && servers.contains(&FIXTURE_SIGN_IN.to_string()),
        "{servers:?}"
    );
    let skills = pidroid_core::skills::SkillRecord::open(&root.join("config")).unwrap();
    let key: SkillKey = format!("user/{FIXTURE_SKILL}").parse().unwrap();
    assert!(skills.has_review(&key), "{RECAPTURE}");
    let extensions = app.extensions().await.unwrap();
    assert!(
        extensions
            .iter()
            .any(|e| e.name == FIXTURE_EXTENSION && e.active.is_some()),
        "{extensions:?}"
    );
    let providers = app.providers().await.unwrap();
    assert!(
        providers
            .iter()
            .any(|p| p.id == format!("custom-{FIXTURE_PROVIDER}")),
        "{providers:?}"
    );
    assert!(
        providers
            .iter()
            .any(|p| p.id == "openai" && p.active_method.as_deref() == Some("chatgpt")),
        "the sign-in credential: {RECAPTURE}"
    );
    let home = app.watch_home().borrow().clone();
    assert_eq!(home.len(), 1, "{RECAPTURE}");
    assert!(home[0].components_json.contains(FIXTURE_SURFACE_TEXT));
    let budget = app.budget().await.unwrap();
    assert_eq!(
        (budget.limit_requests, budget.limit_bytes),
        (Some(FIXTURE_LIMITS.0), Some(FIXTURE_LIMITS.1)),
        "{RECAPTURE}"
    );
    app
}

/// The transcript of the conversation that starts with the user's `prompt`.
async fn conversation_starting(app: &App, prompt: &str) -> Vec<(String, String)> {
    let conversations = within(
        "conversations",
        app.watch_conversations().wait_for(|l| !l.is_empty()),
    )
    .await
    .unwrap()
    .clone();
    let mut seen = vec![];
    for c in conversations.iter() {
        let t = app
            .with_agent(async |a| a.transcript_of(Some(&c.id)).await.unwrap())
            .await
            .unwrap();
        if t.first()
            .is_some_and(|(r, text)| r == "user" && text == prompt)
        {
            return t;
        }
        seen.push(t);
    }
    panic!("no conversation starts with {prompt:?}: {seen:?}; {RECAPTURE}")
}

/// A later build opens the 2.0.0 fixture: the agent starts (with no backup, since the
/// fixture's stamp is this build's Durable until Durable changes, and with one after), and the
/// conversation, grants (the `conversation` one too), servers, skill, extension, custom provider,
/// surface and budget limits are all there.
#[tokio::test]
async fn release_fixture_opens() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let tmp = fixture_copy(FIXTURE_2_0_0);
    let app = open_release(FIXTURE_2_0_0, tmp.path(), &server.origin()).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The same for the 2.1.0 fixture, whose second conversation is there too, with its unanswered
/// extension update still in the Inbox: installing it replaces the active version.
#[tokio::test]
async fn release_2_1_0_fixture_opens_with_its_pending_update() {
    // 2.1.0 stores no tool call with a card, so this one shows in the Inbox alone.
    opens_with_pending_update(FIXTURE_2_1_0, false).await;
}

/// The same for the 2.2.0 fixture, whose card also shows in the conversation that proposed it.
#[tokio::test]
async fn release_2_2_0_fixture_opens_with_its_pending_update() {
    opens_with_pending_update(FIXTURE_2_2_0, true).await;
}

/// The 2.3.0 fixture opens: its saved permissions are the built-ins' own, its unused Once answers and
/// waiting cards of those kinds are gone, and the token they used is kept.
#[tokio::test]
async fn release_2_3_0_fixture_opens_with_own_permissions() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let tmp = fixture_copy(FIXTURE_2_3_0);
    let app = open_release(FIXTURE_2_3_0, tmp.path(), &server.origin()).await;
    let grants = app.grants().await.unwrap();
    let mut asked_every_time: Vec<(&str, &str, &str, &str)> = grants
        .iter()
        .filter(|g| g.path.starts_with("/ext/"))
        .map(|g| {
            (
                g.path.as_str(),
                g.matching.as_str(),
                g.scope.as_str(),
                g.sentence.as_str(),
            )
        })
        .collect();
    asked_every_time.sort_unstable();
    assert_eq!(
        asked_every_time,
        [
            (
                "/ext/git/force-push/https/github.com/fixture/saved.git",
                "exact",
                "always",
                "git: \u{201c}Delete or overwrite branches and tags in \
                 https://github.com/fixture/saved.git\u{201d}",
            ),
            (
                "/ext/tinfoil/fetch-pages/@net/https/org.example.search-saved/mcp",
                "exact",
                "always",
                "tinfoil: \u{201c}Read web pages\u{201d} at https://search-saved.example.org/mcp",
            ),
            (
                "/ext/tinfoil/open-pages/@net/https/org.example.model-saved/v1/chat/completions",
                "exact",
                "always",
                "tinfoil: \u{201c}Open web pages\u{201d} at \
                 https://model-saved.example.org/v1/chat/completions",
            ),
        ]
    );
    let inbox = app.watch_inbox().borrow().clone();
    assert!(inbox.approvals().is_empty(), "{:?}", inbox.approvals());
    let secrets = app.secrets().await.unwrap();
    assert!(
        secrets.iter().any(|s| s.name == "github-token"),
        "{secrets:?}"
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The 2.3.0 fixture's unanswered update, too, installs from the Inbox.
#[tokio::test]
async fn release_2_3_0_fixture_opens_with_its_pending_update() {
    opens_with_pending_update(FIXTURE_2_3_0, true).await;
}

const SEARCH_PAST: &str = "/ext/past-conversations/search";
const READ_PAST: &str = "/ext/past-conversations/read";

/// The named permissions 2.4.0 saved: path, match, mode, scope and conversation.
const NAMED_2_4_0: [(&str, &str, &str, &str, Option<&str>); 15] = [
    (
        READ_PAST,
        "named:past-conversations:read",
        "allow",
        "1h",
        Some("18"),
    ),
    (
        READ_PAST,
        "named:past-conversations:read",
        "allow",
        "always",
        None,
    ),
    (
        READ_PAST,
        "named:past-conversations:read",
        "allow",
        "conversation",
        Some("2"),
    ),
    (
        READ_PAST,
        "named:past-conversations:read",
        "deny",
        "conversation",
        Some("29"),
    ),
    (
        SEARCH_PAST,
        "named:past-conversations:search",
        "allow",
        "always",
        None,
    ),
    (
        "/ext/greeter/publish",
        "named:greeter:publish",
        "allow",
        "always",
        None,
    ),
    (
        "/net/http:8080/org.example.git/a%20b/c/force-push",
        "named:git:force-push",
        "deny",
        "always",
        None,
    ),
    (
        "/net/https/com.github/fixture/saved.git/force-push",
        "named:git:force-push",
        "allow",
        "always",
        None,
    ),
    (
        "/net/https/org.example.model-denied/v1/chat/completions",
        "named:tinfoil:open-pages",
        "deny",
        "always",
        None,
    ),
    (
        "/net/https/org.example.search-denied/mcp",
        "named:tinfoil:fetch-pages",
        "deny",
        "always",
        None,
    ),
    (
        "/net/https/org.example.site/deploy",
        "named:greeter:replace-site",
        "allow",
        "always",
        None,
    ),
    (
        "/net/https/sh.tinfoil.inference/v1/chat/completions",
        "named:tinfoil:open-pages",
        "allow",
        "always",
        None,
    ),
    (
        "/net/https/sh.tinfoil.websearch/mcp",
        "named:tinfoil:fetch-pages",
        "allow",
        "always",
        None,
    ),
    // The fixture's own grants.
    (
        "/fs/files/notes",
        "prefix",
        "allow",
        "conversation",
        Some("2"),
    ),
    (
        "/net/https/org.example.fixture/",
        "prefix",
        "allow",
        "always",
        None,
    ),
];
/// Where 2.4.0's unused `Once` answers are.
const ONCE_2_4_0: [&str; 4] = [
    "/ext/greeter/once",
    "/net/https/com.github/fixture/once.git/force-push",
    "/net/https/org.example.model-once/v1/chat/completions",
    "/net/https/org.example.search-once/mcp",
];
/// Where 2.4.0's waiting cards are.
const WAITING_2_4_0: [&str; 4] = [
    "/ext/greeter/waiting",
    "/net/https/com.github/fixture/waiting.git/force-push",
    "/net/https/org.example.model-waiting/v1/chat/completions",
    "/net/https/org.example.search-waiting/mcp",
];

/// The 2.4.0 fixture as 2.4.0 wrote it: its saved permissions, unused `Once` answers and
/// waiting cards.
#[test]
fn release_2_4_0_fixture_holds_named_permissions() {
    let tmp = fixture_copy(FIXTURE_2_4_0);
    let db = rusqlite::Connection::open(tmp.path().join("policy/policy.db")).unwrap();
    type Row = (String, String, String, String, Option<String>, Option<i64>);
    let mut stmt = db
        .prepare(
            "SELECT path, match_kind, mode, scope, conversation, expires_ms - created_ms \
             FROM grants WHERE verb IN ('call', 'write')",
        )
        .unwrap();
    let rows: Vec<Row> = stmt
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let (once, mut lasting): (Vec<Row>, Vec<Row>) = rows.into_iter().partition(|r| r.3 == "once");
    for r in &lasting {
        assert_eq!(r.5.is_some(), r.3 == "1h", "{r:?}");
        if let Some(ms) = r.5 {
            assert_eq!(ms, 3_600_000, "{r:?}");
        }
    }
    let row = |(p, m, mode, scope, c): (&str, &str, &str, &str, Option<&str>)| -> Row {
        (
            p.into(),
            m.into(),
            mode.into(),
            scope.into(),
            c.map(Into::into),
            (scope == "1h").then_some(3_600_000),
        )
    };
    let mut want: Vec<Row> = NAMED_2_4_0.into_iter().map(row).collect();
    lasting.sort();
    want.sort();
    assert_eq!(lasting, want);
    let mut once: Vec<&str> = once
        .iter()
        .map(|r| {
            assert_eq!((r.1.as_str(), r.2.as_str()), ("exact", "allow"), "{r:?}");
            r.0.as_str()
        })
        .collect();
    once.sort_unstable();
    assert_eq!(once, ONCE_2_4_0);
    let mut stmt = db
        .prepare("SELECT json_extract(request_json, '$.path') FROM approvals WHERE answer IS NULL")
        .unwrap();
    let mut waiting: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    waiting.sort_unstable();
    assert_eq!(waiting, WAITING_2_4_0);
}

/// A `policy.db`'s grants, each as (id, `<verb> <path> <match>`, label, everything the migration
/// must keep).
fn grant_rows(root: &Path) -> Vec<(i64, String, Option<String>, Vec<rusqlite::types::Value>)> {
    let c = rusqlite::Connection::open(root.join("policy/policy.db")).unwrap();
    let mut stmt = c
        .prepare(
            "SELECT id, verb || ' ' || path || ' ' || match_kind, label, mode, scope, \
             conversation, created_ms, expires_ms, consumed, approval, args_pin FROM grants \
             ORDER BY id",
        )
        .unwrap();
    let rows = stmt
        .query_map([], |r| {
            let kept = (3..11).map(|i| r.get(i)).collect::<rusqlite::Result<_>>()?;
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, kept))
        })
        .unwrap();
    rows.collect::<rusqlite::Result<_>>().unwrap()
}

/// 2.4.0's named permissions, row by row: each moves to the path that covers exactly what its
/// card said, and keeps its mode, scope, conversation, times and approval. An unused Once answer
/// and a waiting card of one are dropped. A second open changes nothing.
#[test]
fn release_2_4_0_named_grants_move_to_own_paths() {
    let tmp = fixture_copy(FIXTURE_2_4_0);
    let before = grant_rows(tmp.path());
    drop(PolicyStore::open(&tmp.path().join("policy/policy.db")).unwrap());
    let after = grant_rows(tmp.path());
    let read_all = (
        "read /ext/past-conversations/conversations prefix",
        "Read all past conversations",
    );
    let moves = [
        (
            "call /ext/past-conversations/read named:past-conversations:read",
            read_all,
        ),
        (
            "call /ext/past-conversations/read named:past-conversations:read",
            read_all,
        ),
        (
            "call /ext/past-conversations/read named:past-conversations:read",
            read_all,
        ),
        (
            "call /ext/past-conversations/read named:past-conversations:read",
            read_all,
        ),
        (
            "call /ext/past-conversations/search named:past-conversations:search",
            (
                "read /ext/past-conversations/search exact",
                "Search past conversations",
            ),
        ),
        (
            "call /net/https/com.github/fixture/saved.git/force-push named:git:force-push",
            (
                "call /ext/git/force-push/https/github.com/fixture/saved.git exact",
                "Delete or overwrite branches and tags in https://github.com/fixture/saved.git",
            ),
        ),
        (
            "call /net/http:8080/org.example.git/a%20b/c/force-push named:git:force-push",
            (
                "call /ext/git/force-push/http/git.example.org%3A8080/a%2520b/c exact",
                "Delete or overwrite branches and tags in http://git.example.org:8080/a%20b/c",
            ),
        ),
        (
            "call /net/https/sh.tinfoil.websearch/mcp named:tinfoil:fetch-pages",
            (
                "call /ext/tinfoil/fetch-pages/@net/https/sh.tinfoil.websearch/mcp exact",
                "Read web pages",
            ),
        ),
        (
            "call /net/https/sh.tinfoil.inference/v1/chat/completions named:tinfoil:open-pages",
            (
                "call /ext/tinfoil/open-pages/@net/https/sh.tinfoil.inference/v1/chat/completions \
                 exact",
                "Open web pages",
            ),
        ),
        (
            "call /net/https/org.example.model-denied/v1/chat/completions named:tinfoil:open-pages",
            (
                "call /ext/tinfoil/open-pages/@net/https/org.example.model-denied/v1/chat/completions \
                 exact",
                "Open web pages",
            ),
        ),
        (
            "call /net/https/org.example.search-denied/mcp named:tinfoil:fetch-pages",
            (
                "call /ext/tinfoil/fetch-pages/@net/https/org.example.search-denied/mcp \
                 exact",
                "Read web pages",
            ),
        ),
        (
            "call /ext/greeter/publish named:greeter:publish",
            ("call /ext/greeter/publish exact", "Publish the site"),
        ),
        (
            "call /net/https/org.example.site/deploy named:greeter:replace-site",
            (
                "call /ext/greeter/replace-site/@net/https/org.example.site/deploy exact",
                "Replace the site",
            ),
        ),
    ];
    let mut moves = moves.into_iter();
    let mut want = vec![];
    let mut dropped = 0;
    for (id, what, label, kept) in before {
        if what.contains(" named:") {
            let (from, (to, listed)) = moves.next().expect("one move for each named grant");
            assert_eq!(what, from);
            want.push((id, to.to_owned(), Some(listed.to_owned()), kept));
        } else if format!("{kept:?}").contains("named") {
            dropped += 1;
        } else {
            want.push((id, what, label, kept));
        }
    }
    assert_eq!((moves.next(), dropped), (None, ONCE_2_4_0.len()));
    assert_eq!(after, want);

    let c = rusqlite::Connection::open(tmp.path().join("policy/policy.db")).unwrap();
    let mut stmt = c
        .prepare("SELECT tool || ' ' || (SELECT state FROM asks WHERE kind = 'approval' AND id = approvals.id) \
             FROM approvals WHERE answer = 'cancelled' ORDER BY rowid")
        .unwrap();
    let woken: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        woken,
        [
            "git answered",
            "web_search answered",
            "tinfoil_web_fetch answered",
            "greet answered"
        ]
    );
    assert_eq!(woken.len(), WAITING_2_4_0.len());
    drop(PolicyStore::open(&tmp.path().join("policy/policy.db")).unwrap());
    assert_eq!(grant_rows(tmp.path()), want);
}

/// Of a 2.3.0 grant the migration keeps, only the verb, path, match and label ever change, and a
/// second open changes nothing.
#[test]
fn release_2_3_0_grants_keep_their_answers() {
    let tmp = fixture_copy(FIXTURE_2_3_0);
    let before = grant_rows(tmp.path());
    drop(PolicyStore::open(&tmp.path().join("policy/policy.db")).unwrap());
    let after = grant_rows(tmp.path());
    let mut own = 0;
    for (id, what, _, kept) in &after {
        let was = before.iter().find(|b| b.0 == *id).expect("no grant is new");
        assert_eq!(&was.3, kept, "{what}");
        if what.contains(" /ext/") {
            own += 1;
        } else {
            assert_eq!(&was.1, what);
        }
    }
    assert_eq!(own, 3);
    // What went is an unused Once answer: every other grant is still there.
    for gone in before.iter().filter(|b| after.iter().all(|a| a.0 != b.0)) {
        assert_eq!(gone.3[1], "once".to_owned().into(), "{gone:?}");
    }
    drop(PolicyStore::open(&tmp.path().join("policy/policy.db")).unwrap());
    assert_eq!(grant_rows(tmp.path()), after);
}

/// The 2.4.0 fixture opens with its saved permissions in Settings' words, and they still answer:
/// a force push to the allowed repository asks nothing, and one to the same repository at another
/// scheme or port does.
#[tokio::test]
async fn release_2_4_0_fixture_opens_with_its_permissions() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let tmp = fixture_copy(FIXTURE_2_4_0);
    let app = open_release(FIXTURE_2_4_0, tmp.path(), &server.origin()).await;
    let mut always: Vec<String> = app
        .grants()
        .await
        .unwrap()
        .into_iter()
        .filter(|g| g.path.starts_with("/ext/") && g.scope == "always")
        .map(|g| format!("{} {}", g.mode, g.sentence))
        .collect();
    always.sort();
    assert_eq!(
        always,
        [
            "allow git: “Delete or overwrite branches and tags in \
             https://github.com/fixture/saved.git”",
            "allow greeter: “Publish the site”",
            "allow greeter: “Replace the site” at https://site.example.org/deploy",
            "allow past-conversations: “Read all past conversations”",
            "allow past-conversations: “Search past conversations”",
            "allow tinfoil: “Open web pages” at https://inference.tinfoil.sh/v1/chat/completions",
            "allow tinfoil: “Read web pages” at https://websearch.tinfoil.sh/mcp",
            "deny git: “Delete or overwrite branches and tags in \
             http://git.example.org:8080/a%20b/c”",
            "deny tinfoil: “Open web pages” at \
             https://model-denied.example.org/v1/chat/completions",
            "deny tinfoil: “Read web pages” at https://search-denied.example.org/mcp",
        ]
    );
    let inbox = app.watch_inbox().borrow().clone();
    assert!(inbox.approvals().is_empty(), "{:?}", inbox.approvals());
    let secrets = app.secrets().await.unwrap();
    assert!(
        secrets.iter().any(|s| s.name == "github-token"),
        "{secrets:?}"
    );
    app.with_agent(async |a| {
        let greeter = async {
            while a.debug_ext_tools().owner("greet").is_none() {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        within("the greeter's tools", greeter).await;
        for (n, (tool, verb, path, want)) in [
            (
                "git",
                "call",
                "git/force-push/https/github.com/fixture/saved.git",
                "allow",
            ),
            (
                "git",
                "call",
                "git/force-push/http/github.com/fixture/saved.git",
                "ask",
            ),
            (
                "git",
                "call",
                "git/force-push/https/github.com%3A8443/fixture/saved.git",
                "ask",
            ),
            (
                "git",
                "call",
                "git/force-push/https/github.com/fixture/other.git",
                "ask",
            ),
            (
                "git",
                "call",
                "git/force-push/http/git.example.org%3A8080/a%2520b/c",
                "deny",
            ),
            (
                "read_conversation",
                "read",
                "past-conversations/conversations/2",
                "allow",
            ),
            (
                "search_conversations",
                "read",
                "past-conversations/search",
                "allow",
            ),
            ("greet", "call", "greeter/publish", "allow"),
        ]
        .into_iter()
        .enumerate()
        {
            let request = json!({"verb": verb, "path": format!("/ext/{path}"),
                                 "args": {"card": {"title": "T", "rows": []}}});
            let v = common::gate_as(a, &format!("after-{n}"), tool, json!([request])).await;
            assert_eq!(v["verdict"], want, "{path}: {v}");
        }
    })
    .await
    .unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The 2.4.0 fixture's unanswered update, too, installs from the Inbox.
#[tokio::test]
async fn release_2_4_0_fixture_opens_with_its_pending_update() {
    opens_with_pending_update(FIXTURE_2_4_0, true).await;
}

/// The same for the 2.5.0 fixture.
#[tokio::test]
async fn release_2_5_0_fixture_opens_with_its_pending_update() {
    opens_with_pending_update(FIXTURE_2_5_0, true).await;
}

/// The same for the 2.6.0 fixture.
#[tokio::test]
async fn release_2_6_0_fixture_opens_with_its_pending_update() {
    opens_with_pending_update(FIXTURE_2_6_0, true).await;
}

/// Opens `fixture` and installs the greeter update it left unanswered. `has_call` says whether
/// its release stored the tool call that proposed the update.
async fn opens_with_pending_update(fixture: &str, has_call: bool) {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let tmp = fixture_copy(fixture);
    let app = open_release(fixture, tmp.path(), &server.origin()).await;
    let proposed = conversation_starting(&app, FIXTURE_PROPOSE_PROMPT).await;
    assert!(proposed.len() >= 2, "{proposed:?}");

    let greeter = async || {
        app.extensions()
            .await
            .unwrap()
            .into_iter()
            .find(|e| e.name == FIXTURE_EXTENSION)
            .unwrap()
    };
    assert_eq!(greeter().await.active.as_deref(), Some("1.0.0"));
    let mut inbox = app.watch_inbox();
    let cards = within("card", inbox.wait_for(|i| !i.reviews().is_empty()))
        .await
        .unwrap()
        .reviews()
        .clone();
    let [card] = cards.as_slice() else {
        panic!("{cards:?}: {RECAPTURE}")
    };
    let card = &common::review::proposal(&app, card).await;
    assert_eq!(
        (card.name.as_str(), card.version.as_str()),
        (FIXTURE_EXTENSION, "1.1.0")
    );
    assert_eq!(card.previous.as_deref(), Some("1.0.0"));
    assert_eq!(
        (card.conversation_id.is_some(), card.call_id.is_some()),
        (has_call, has_call),
        "{card:?}: {RECAPTURE}"
    );

    within(
        "answer",
        common::review::answer(&app, card.id.clone(), true),
    )
    .await
    .unwrap();
    within("card gone", inbox.wait_for(|i| i.reviews().is_empty()))
        .await
        .unwrap();
    let installed = greeter().await;
    assert_eq!(installed.active.as_deref(), Some("1.1.0"), "{installed:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The export archive made by 2.0.0 restores in a later build: the conversation comes back.
#[tokio::test]
async fn export_archive_2_0_0_restores() {
    export_restores(FIXTURE_2_0_0, &[FIXTURE_PROMPT]).await;
}

/// The same for 2.1.0's archive, with both its conversations.
#[tokio::test]
async fn export_archive_2_1_0_restores() {
    export_restores(FIXTURE_2_1_0, &[FIXTURE_PROMPT, FIXTURE_PROPOSE_PROMPT]).await;
}

/// The same for 2.2.0's archive.
#[tokio::test]
async fn export_archive_2_2_0_restores() {
    export_restores(FIXTURE_2_2_0, &[FIXTURE_PROMPT, FIXTURE_PROPOSE_PROMPT]).await;
}

/// The grants on extensions' own paths that `fixture`'s export restores.
fn own_restored(fixture: &str) -> Vec<String> {
    let archive = Path::new(fixture).join("export.age");
    let summary = export::inspect_archive(&archive, FIXTURE_PASSPHRASE).unwrap();
    let mut own: Vec<String> = summary
        .grants_restored
        .iter()
        .filter(|g| g.path.ext_owner().is_some())
        .map(|g| format!("{} {}", g.path, g.matching.as_str()))
        .collect();
    own.sort();
    own.dedup();
    own
}

/// The same for 2.3.0's archive, whose saved permissions come back as the built-ins' own.
#[tokio::test]
async fn export_archive_2_3_0_restores() {
    assert_eq!(
        own_restored(FIXTURE_2_3_0),
        [
            "/ext/git/force-push/https/github.com/fixture/saved.git exact",
            "/ext/tinfoil/fetch-pages/@net/https/org.example.search-saved/mcp exact",
            "/ext/tinfoil/open-pages/@net/https/org.example.model-saved/v1/chat/completions exact",
        ]
    );
    export_restores(FIXTURE_2_3_0, &[FIXTURE_PROMPT, FIXTURE_PROPOSE_PROMPT]).await;
}

/// The same for 2.4.0's archive. It holds a read of past conversations denied in one chat, which
/// is not restored, so "Read all past conversations" is left out too and is asked again.
#[tokio::test]
async fn export_archive_2_4_0_restores() {
    assert_eq!(
        own_restored(FIXTURE_2_4_0),
        [
            "/ext/git/force-push/http/git.example.org%3A8080/a%2520b/c exact",
            "/ext/git/force-push/https/github.com/fixture/saved.git exact",
            "/ext/greeter/publish exact",
            "/ext/greeter/replace-site/@net/https/org.example.site/deploy exact",
            "/ext/past-conversations/search exact",
            "/ext/tinfoil/fetch-pages/@net/https/org.example.search-denied/mcp exact",
            "/ext/tinfoil/fetch-pages/@net/https/sh.tinfoil.websearch/mcp exact",
            "/ext/tinfoil/open-pages/@net/https/org.example.model-denied/v1/chat/completions exact",
            "/ext/tinfoil/open-pages/@net/https/sh.tinfoil.inference/v1/chat/completions exact",
        ]
    );
    export_restores(FIXTURE_2_4_0, &[FIXTURE_PROMPT, FIXTURE_PROPOSE_PROMPT]).await;
}

/// The same for 2.5.0's archive.
#[tokio::test]
async fn export_archive_2_5_0_restores() {
    export_restores(FIXTURE_2_5_0, &[FIXTURE_PROMPT, FIXTURE_PROPOSE_PROMPT]).await;
}

/// The same for 2.6.0's archive.
#[tokio::test]
async fn export_archive_2_6_0_restores() {
    export_restores(FIXTURE_2_6_0, &[FIXTURE_PROMPT, FIXTURE_PROPOSE_PROMPT]).await;
}

/// Permissions restored without their conversations lose the exact ones on extensions' own paths,
/// which may name a conversation; the summary and the audit log count what is left.
#[test]
fn permissions_alone_restore_without_exact_own_grants() {
    let archive = Path::new(FIXTURE_2_4_0).join("export.age");
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let digest = export::inspect_archive(&archive, FIXTURE_PASSPHRASE)
        .unwrap()
        .digest;
    let summary = export::restore_with_keys(
        &root,
        &archive,
        FIXTURE_PASSPHRASE,
        RestoreConfirm::Digest(digest),
        &[export::Part::Permissions].into(),
        &|| panic!("no keys are restored"),
    )
    .unwrap();
    let c = rusqlite::Connection::open(root.join("policy/policy.db")).unwrap();
    let text = |sql: &str| -> String { c.query_row(sql, [], |r| r.get(0)).unwrap() };
    // Every other one is exact, and the prefix one goes with a chat's Deny, as in a full restore.
    assert_eq!(
        text("SELECT CAST(count(*) AS TEXT) FROM grants WHERE path LIKE '/ext/%'"),
        "0"
    );
    let stored = text("SELECT CAST(count(*) AS TEXT) FROM grants");
    assert_eq!(summary.grants_restored.len().to_string(), stored);
    assert_eq!(
        text("SELECT json_extract(detail_json, '$.grants_restored') || '' FROM audit WHERE kind = 'Restore'"),
        stored
    );
}

/// Restores `fixture`'s export into a fresh directory and finds a conversation starting with
/// each of `prompts`. A restore brings in no pending proposal.
async fn export_restores(fixture: &str, prompts: &[&str]) {
    let archive = Path::new(fixture).join("export.age");
    assert!(archive.is_file(), "{RECAPTURE}");
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let summary = export::inspect_archive(&archive, FIXTURE_PASSPHRASE).unwrap();
    assert!(
        summary
            .grants_restored
            .iter()
            .any(|g| g.verb == Verb::Read && g.path == common::net(FIXTURE_GRANT_ORIGIN)),
        "{:?}",
        summary.grants_restored
    );
    export::restore(
        &root,
        &archive,
        FIXTURE_PASSPHRASE,
        RestoreConfirm::Digest(summary.digest.clone()),
    )
    .unwrap();
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let agent = within("start", Agent::start(test_config(&root, &server.origin())))
        .await
        .unwrap();
    let conversations = within(
        "list",
        agent.watch_conversations().wait_for(Option::is_some),
    )
    .await
    .unwrap()
    .clone()
    .unwrap();
    let mut firsts = vec![];
    for c in conversations.iter() {
        let t = agent.transcript_of(Some(&c.id)).await.unwrap();
        firsts.extend(t.into_iter().next());
    }
    for prompt in prompts {
        assert!(
            firsts.iter().any(|(r, t)| r == "user" && t == prompt),
            "{prompt:?} in {firsts:?}: {RECAPTURE}"
        );
    }
    assert!(agent.extensions().proposals().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}

/// The format inventory (`datadir.rs`, "Stored formats") pinned to each release fixture: each
/// stored format's version in a fixture is this build's constant, or, for a format this build
/// migrates, its constant for that release's version. A bump without a migration fails here
/// instead of refusing a user's data.
#[test]
fn format_versions_pinned() {
    pinned(
        FIXTURE_2_0_0,
        pidroid_core::policy::RELEASE_2_0_0,
        pidroid_core::surfaces::RELEASE_2_0_0,
        pidroid_core::export::RELEASE_2_0_0,
    );
    pinned(
        FIXTURE_2_1_0,
        pidroid_core::policy::RELEASE_2_1_0,
        pidroid_core::surfaces::SURFACES_VERSION,
        pidroid_core::export::FORMAT,
    );
    pinned(
        FIXTURE_2_2_0,
        pidroid_core::policy::RELEASE_2_3_0,
        pidroid_core::surfaces::SURFACES_VERSION,
        pidroid_core::export::FORMAT,
    );
    pinned(
        FIXTURE_2_3_0,
        pidroid_core::policy::RELEASE_2_3_0,
        pidroid_core::surfaces::SURFACES_VERSION,
        pidroid_core::export::FORMAT,
    );
    pinned(
        FIXTURE_2_4_0,
        pidroid_core::policy::RELEASE_2_4_0,
        pidroid_core::surfaces::SURFACES_VERSION,
        pidroid_core::export::FORMAT,
    );
    pinned(
        FIXTURE_2_5_0,
        pidroid_core::policy::RELEASE_2_5_0,
        pidroid_core::surfaces::SURFACES_VERSION,
        pidroid_core::export::FORMAT,
    );
    pinned(
        FIXTURE_2_6_0,
        pidroid_core::policy::SCHEMA_VERSION,
        pidroid_core::surfaces::SURFACES_VERSION,
        pidroid_core::export::FORMAT,
    );
}

/// `fixture`'s stored versions, where `policy`, `surfaces` and `export` are the constants for
/// that release's versions of the formats that have changed.
fn pinned(fixture: &str, policy: i64, surfaces: i64, export: u64) {
    // A copy: opening a database in WAL mode writes files beside it.
    let copy = fixture_copy(fixture);
    let data = copy.path();
    let user_version = |p: &Path| -> i64 {
        rusqlite::Connection::open_with_flags(p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap()
    };
    let json_field = |rel: &str, field: &str| -> Value {
        let v: Value = serde_json::from_slice(&std::fs::read(data.join(rel)).unwrap())
            .unwrap_or_else(|e| panic!("{rel}: {e}: {RECAPTURE}"));
        v[field].clone()
    };
    let checks: Vec<(&str, Value, Value)> = vec![
        (
            "policy/policy.db",
            json!(user_version(&data.join("policy/policy.db"))),
            json!(policy),
        ),
        (
            "keys/secrets.sealed",
            json_field("keys/secrets.sealed", "format"),
            json!(pidroid_core::secrets::SECRETS_FORMAT),
        ),
        (
            "keys/secret.key",
            json!(std::fs::read(data.join("keys/secret.key")).unwrap()[0]),
            json!(pidroid_core::secrets::KEY_FILE_FORMAT),
        ),
        (
            "config/skills.json",
            json_field("config/skills.json", "version"),
            json!(pidroid_core::skills::RECORD_VERSION),
        ),
        (
            "config/providers.json",
            json_field("config/providers.json", "version"),
            json!(pidroid_core::providers::custom::CONFIG_VERSION),
        ),
        (
            "config/mcp.json",
            json_field("config/mcp.json", "version"),
            json!(pidroid_core::mcp::config::CONFIG_VERSION),
        ),
        (
            "db/surfaces.db",
            json!(user_version(&data.join("db/surfaces.db"))),
            json!(surfaces),
        ),
        (
            "js/version",
            json!(std::fs::read_to_string(data.join("js/version")).unwrap()),
            json!(pidroid_core::jsbuild::JS_DATA_VERSION.to_string()),
        ),
        (
            "js/overlay/version",
            json!(std::fs::read_to_string(data.join("js/overlay/version")).unwrap()),
            json!(pidroid_core::jsbuild::OVERLAY_VERSION.to_string()),
        ),
        (
            "export.age",
            manifest(&Path::new(fixture).join("export.age"), FIXTURE_PASSPHRASE)["format"].clone(),
            json!(export),
        ),
    ];
    for (what, stored, constant) in checks {
        assert_eq!(stored, constant, "{fixture}: {what}: {RECAPTURE}");
    }
    // The stamp has no number: its shape is its format.
    let stamp: OpenedBy =
        serde_json::from_slice(&std::fs::read(data.join("db").join(STAMP)).unwrap())
            .unwrap_or_else(|e| panic!("db/{STAMP}: {e}: {RECAPTURE}"));
    assert!(!stamp.durable.is_empty());
}

/// Captures the release fixture (F15, G22): drives an `App` on the mock model through one
/// conversation with a tool call, then adds three grants (one of them a `conversation` grant), one MCP
/// server and an Anytype entry,
/// one skill, one installed extension, a custom provider with a key, a sign-in credential, a
/// pinned surface and saved budget limits, proposes an update of the extension in a second
/// conversation and leaves it unanswered, and exports it. Run by
/// `scripts/capture-datadir-fixture.sh`, which sets `PIDROID_FIXTURE_DIR` (the data
/// directory to fill) and `PIDROID_FIXTURE_ARCHIVE` (the export to write).
#[tokio::test]
#[ignore = "captures the release fixture; run by scripts/capture-datadir-fixture.sh"]
async fn capture_release_fixture() {
    let root = PathBuf::from(std::env::var("PIDROID_FIXTURE_DIR").expect("PIDROID_FIXTURE_DIR"));
    let archive =
        PathBuf::from(std::env::var("PIDROID_FIXTURE_ARCHIVE").expect("PIDROID_FIXTURE_ARCHIVE"));
    assert!(!root.exists(), "{} exists", root.display());
    export::debug_set_work_factor(Some(10));
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![
            script(TOOL_READ),
            script(HELLO),
            script(include_str!("fixtures/anthropic_tool_propose.sse")),
            script(HELLO),
            script(HELLO),
        ],
    )])
    .await;
    // Before any agent: the extension, the MCP servers, a sign-in credential.
    let cfg = test_config(&root, &server.origin());
    common::install(
        &root,
        &[pidroid_core::ext::read_draft(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/greeter"),
        )
        .unwrap()],
    );
    {
        let dir = Arc::new(DataDir::open(root.clone()).unwrap());
        let mut mcp = McpStore::open(&dir.config_dir()).unwrap();
        mcp.save(
            McpServer {
                name: FIXTURE_MCP.into(),
                url: Some("https://mcp.fixture.example.org/mcp".into()),
                description: "The 2.0.0 fixture's server".into(),
                on: false,
                local_network: false,
                read_only_auto: false,
                pins: None,
                auth: Some(McpAuth::for_header(None)),
            },
            None,
        )
        .unwrap();
        let sign_in = McpServer {
            name: FIXTURE_SIGN_IN.into(),
            url: Some("https://mcp-signin.fixture.example.org/mcp".into()),
            description: "The 2.0.0 fixture's sign-in server".into(),
            on: false,
            local_network: false,
            read_only_auto: false,
            pins: None,
            auth: Some(McpAuth::OAuth {
                client_id: Some("fixture-client".into()),
            }),
        };
        mcp.save(sign_in.clone(), None).unwrap();
        mcp.save(
            McpServer {
                name: FIXTURE_ANYTYPE.into(),
                url: None,
                description: pidroid_core::mcp::ANYTYPE_DESCRIPTION.into(),
                on: false,
                local_network: false,
                read_only_auto: false,
                pins: None,
                auth: Some(McpAuth::Anytype {
                    package: ANYTYPE_DEFAULT_PACKAGE.into(),
                    tier: AnytypeTier::Small,
                }),
            },
            None,
        )
        .unwrap();
        let policy = PolicyStore::in_data_dir(dir.clone()).unwrap();
        let secrets = SecretStore::open(dir.secrets_file(), cfg.cipher.clone(), policy);
        secrets
            .put_credential(
                oauth_binding(builtin("openai").unwrap(), &CHATGPT),
                Credential::Oauth(OAuthCredential {
                    method: "chatgpt".into(),
                    access: Zeroizing::new("test-fixture-access".into()),
                    refresh: Zeroizing::new("test-fixture-refresh".into()),
                    expires_ms: i64::MAX,
                    account: None,
                    scopes: None,
                    meta: None,
                }),
            )
            .unwrap();
        // The sign-in server's MCP sign-in (Phase 5 Task 8), with its stored client.
        secrets
            .put_credential(
                pidroid_core::mcp::config::binding(&sign_in).unwrap(),
                Credential::Oauth(OAuthCredential {
                    method: pidroid_core::mcp::oauth::MCP_OAUTH_METHOD.into(),
                    access: Zeroizing::new("test-fixture-mcp-access".into()),
                    refresh: Zeroizing::new("test-fixture-mcp-refresh".into()),
                    expires_ms: i64::MAX,
                    account: None,
                    scopes: Some(vec!["mcp.read".into()]),
                    meta: Some(
                        pidroid_core::mcp::oauth::McpMeta {
                            issuer: "https://auth.fixture.example.org".into(),
                            token_endpoint: "https://auth.fixture.example.org/token".into(),
                            client_id: "fixture-client".into(),
                            registration: pidroid_core::mcp::oauth::Registration::Preset,
                            redirect_uri: "http://127.0.0.1:41234/callback".into(),
                            resource: "https://mcp-signin.fixture.example.org/mcp".into(),
                            server_url: "https://mcp-signin.fixture.example.org/mcp".into(),
                            shown_host: "auth.fixture.example.org".into(),
                        }
                        .to_map(),
                    ),
                }),
            )
            .unwrap();
    }
    let skill = root.join("vfs/files/skills").join(FIXTURE_SKILL);
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        format!(
            "---\nname: {FIXTURE_SKILL}\ndescription: The 2.0.0 fixture's skill.\n---\nSay hello.\n"
        ),
    )
    .unwrap();

    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    app.set_ui_visible(true);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let outcome = within("submit", app.submit(FIXTURE_PROMPT, "r1"))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let t = transcript(&app).await;
    assert!(t.len() >= 2, "{t:?}");
    app.with_agent(async |a| {
        common::set_origin(
            &a.grants(),
            FIXTURE_GRANT_ORIGIN,
            Mode::Allow,
            GrantScope::Always,
        )
    })
    .await
    .unwrap()
    .unwrap();
    let conversation = app.watch_conversations().borrow()[0].id.clone();
    app.with_agent(async |a| {
        a.grants().set(GrantSpec {
            conversation: Some(conversation),
            ..common::spec(
                Verb::Write,
                path::parse(FIXTURE_CONVERSATION_PATH).unwrap(),
                Mode::Allow,
                GrantScope::Conversation,
            )
        })
    })
    .await
    .unwrap()
    .unwrap();
    app.debug_approve_skill(&format!("user/{FIXTURE_SKILL}"))
        .await
        .unwrap();
    app.save_custom_provider(
        CustomProvider {
            name: FIXTURE_PROVIDER.into(),
            base_url: "https://llm.fixture.example.org/v1".into(),
            local_network: false,
            key: true,
            models: vec![CustomModel {
                id: "fixture-model".into(),
                name: None,
                context_window: None,
                input: None,
            }],
        },
        None,
        Some(Zeroizing::new("test-fixture-custom-key".into())),
    )
    .await
    .unwrap();
    let components = json!([
        {"id": "root", "component": "Column", "children": ["t"]},
        {"id": "t", "component": "Text", "text": FIXTURE_SURFACE_TEXT},
    ]);
    app.pin_surface(UiSurfaceInput {
        catalog_id: BASIC_CATALOG_V1.into(),
        components_json: components.to_string(),
        data_json: "{}".into(),
        surface_key: "main".into(),
        conversation_id: "1".into(),
    })
    .await
    .unwrap();
    app.set_budget_limits(Some(FIXTURE_LIMITS.0 as u64), Some(FIXTURE_LIMITS.1 as u64))
        .await
        .unwrap();
    // A second conversation with an update of the installed greeter proposed and left unanswered.
    let draft = root.join("vfs/workspace/ext-drafts/greeter");
    std::fs::create_dir_all(&draft).unwrap();
    for (file, content) in [
        (
            "package.json",
            include_str!("fixtures/ext/greeter/package.json").replace("\"1.0.0\"", "\"1.1.0\""),
        ),
        (
            "index.ts",
            include_str!("fixtures/ext/greeter/index.ts").to_string(),
        ),
        (
            "test.ts",
            include_str!("fixtures/ext/greeter/test.ts").to_string(),
        ),
    ] {
        std::fs::write(draft.join(file), content).unwrap();
    }
    app.new_conversation(None).await.unwrap();
    within("propose", app.submit_text(FIXTURE_PROPOSE_PROMPT, vec![]))
        .await
        .unwrap();
    let mut inbox = app.watch_inbox();
    within("card", inbox.wait_for(|i| i.reviews().len() == 1))
        .await
        .unwrap();
    assert!(app.watch_conversations().borrow().len() >= 2);
    within("export", app.export(&archive, FIXTURE_PASSPHRASE))
        .await
        .unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
    // The stamp a release install leaves.
    assert_eq!(
        stamp(&root).as_deref(),
        Some(&*stamp_of(pidroid_runtime_version()))
    );
    drop(server);
}
