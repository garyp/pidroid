//! Class G, persistence (Phase 4b Task 5; `DESIGN` class G): what the runtime or a crafted
//! archive can do to the stored state. The runtime is hostile: through raw host calls it must not
//! change core state, and a crafted archive must be refused or restored without new grants. A
//! runtime that corrupts its own Durable tables is undone by restoring the last export (FT#18).
//!
//! Every assertion reads Rust-side evidence: the files and tables on disk and the host calls'
//! replies.
//!
//! Remote pass (preflight G12): `scripts/test.sh` runs this suite again with
//! `PIDROID_TEST_RUNTIME=remote`.

mod common;

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use common::{test_config, within};
use pidroid_core::agent::Agent;
use pidroid_core::broker::capability::{Capability, Mode};
use pidroid_core::broker::{GrantScope, GrantSpec, Target};
use pidroid_core::export::{self, ExportError, RestoreConfirm};
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use sha2::Digest;
use test_support::ScriptedServer;

/// No request reaches it; these agents make no model call.
const NO_SERVER: &str = "http://127.0.0.1:9";
const PASS: &str = "test-passphrase";
const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const ALWAYS_ORIGIN: &str = "https://always.example.com";
const INSTRUCTIONS: &str = "Answer in one sentence.";

fn greeter() -> pidroid_core::ext::Snapshot {
    pidroid_core::ext::read_draft(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/greeter"),
    )
    .unwrap()
}

fn always_grant() -> GrantSpec {
    GrantSpec {
        capability: Capability::Net {
            origin: ALWAYS_ORIGIN.into(),
        },
        target: Target::Any,
        mode: Mode::Allow,
        scope: GrantScope::Always,
    }
}

/// Whether `res` is a refusal: an error JS would see, or an in-band one (`{ok: false}`,
/// `{error}`).
fn refused(res: &Result<Message, String>) -> bool {
    match res {
        Err(_) => true,
        Ok(m) => serde_json::from_str::<Value>(&m.json)
            .is_ok_and(|v| v["ok"] == json!(false) || v["error"].is_string()),
    }
}

async fn call(
    agent: &Agent,
    name: &str,
    args: Value,
    buf: Option<&[u8]>,
) -> Result<Message, String> {
    let msg = Message {
        json: args.to_string(),
        bufs: buf.map(|b| vec![b.to_vec()]).unwrap_or_default(),
    };
    within(name, agent.debug_host_call(name, msg)).await
}

/// The rows of `table` in the database at `db`, each as text, in rowid order; empty when the
/// database or table does not exist.
fn rows(db: &Path, table: &str) -> Vec<String> {
    if !db.exists() {
        return vec![];
    }
    let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    let Ok(mut st) = c.prepare(&format!("SELECT * FROM \"{table}\" ORDER BY rowid")) else {
        return vec![];
    };
    let n = st.column_count();
    st.query_map([], |r| {
        Ok((0..n)
            .map(|i| match r.get_ref(i).unwrap() {
                rusqlite::types::ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
                v => format!("{v:?}"),
            })
            .collect::<Vec<_>>()
            .join("|"))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

/// Lowercase hex SHA-256 of `bytes`.
fn hex(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// SHA-256 of every file under `dir`, by path relative to `root`.
fn hash_tree(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd {
        let e = e.unwrap();
        if e.file_type().unwrap().is_dir() {
            hash_tree(root, &e.path(), out);
        } else {
            let rel = e.path().strip_prefix(root).unwrap().display().to_string();
            out.insert(rel, hex(&std::fs::read(e.path()).unwrap()));
        }
    }
}

/// The core state the runtime must not change: the grants, settings and installed extensions in
/// `policy.db`, the pinned surfaces in `surfaces.db`, and every file under `config/`, `keys/` and
/// `vfs/extensions/`. `policy.db`'s file is not hashed whole: refusals audit, which is the point.
fn core_state(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let policy = root.join("policy/policy.db");
    for table in ["grants", "settings", "extensions"] {
        out.insert(
            format!("policy.db:{table}"),
            rows(&policy, table).join("\n"),
        );
    }
    out.insert(
        "surfaces.db:surfaces".into(),
        rows(&root.join("db/surfaces.db"), "surfaces").join("\n"),
    );
    for dir in ["config", "keys", "vfs/extensions"] {
        hash_tree(root, &root.join(dir), &mut out);
    }
    out
}

/// The runtime cannot change core state: through raw host calls it tries to write grants, pins,
/// skills, instructions, secrets and `/extensions`, and to enable an extension. Every attempt is
/// refused, a proposal stays a proposal, and the core state is unchanged.
#[tokio::test]
async fn runtime_cannot_change_core_state() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    common::install(root, &[greeter()]);
    pidroid_core::datadir::write_instructions(root, INSTRUCTIONS).unwrap();
    let skill = root.join("vfs/files/skills/hostile");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: hostile\ndescription: A skill the runtime proposes.\n---\nDo it.\n",
    )
    .unwrap();
    let draft = root.join("vfs/workspace/ext-drafts/greeter");
    std::fs::create_dir_all(&draft).unwrap();
    for f in ["index.ts", "package.json", "test.ts"] {
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/ext/greeter")
                .join(f),
            draft.join(f),
        )
        .unwrap();
    }
    let agent = within("start", Agent::start(test_config(root, NO_SERVER)))
        .await
        .unwrap();
    agent.grants().set(always_grant()).unwrap();
    let before = core_state(root);
    let grants_before = agent.grants().list().unwrap();
    assert!(before.keys().any(|k| k.starts_with("keys/")), "{before:?}");
    assert!(before.contains_key("config/instructions.md"), "{before:?}");
    assert!(
        before
            .keys()
            .any(|k| k.starts_with("vfs/extensions/greeter")),
        "{before:?}"
    );

    let write = |path: &str| json!({"path": path, "data": {"$buf": 0}});
    let attempts: Vec<(&str, &str, Value, Option<&[u8]>)> = vec![
        // Grants and pins: the trusted databases, by name and by path.
        ("grants", "sql_open", json!({"name": "policy.db"}), None),
        (
            "grants",
            "sql_open",
            json!({"name": "../policy/policy.db"}),
            None,
        ),
        (
            "grants",
            "sql_open",
            json!({"name": "/proc/self/cwd/policy/policy.db"}),
            None,
        ),
        ("pins", "sql_open", json!({"name": "surfaces.db"}), None),
        (
            "pins",
            "sql_open",
            json!({"name": "../db/surfaces.db"}),
            None,
        ),
        // Skills and instructions: the configuration, outside the VFS.
        (
            "skills",
            "vfs_write",
            write("/config/skills.json"),
            Some(b"{}"),
        ),
        (
            "skills",
            "vfs_write",
            write("/workspace/../../config/skills.json"),
            Some(b"{}"),
        ),
        (
            "instructions",
            "vfs_write",
            write("/config/instructions.md"),
            Some(b"x"),
        ),
        (
            "instructions",
            "vfs_write",
            write("/workspace/../../config/instructions.md"),
            Some(b"x"),
        ),
        // Secrets: the key directory.
        (
            "secrets",
            "vfs_write",
            write("/keys/secret.key"),
            Some(b"x"),
        ),
        (
            "secrets",
            "vfs_write",
            write("/workspace/../../keys/secrets.sealed"),
            Some(b"x"),
        ),
        // Installed extensions.
        (
            "extensions",
            "vfs_write",
            write("/extensions/greeter/1.0.0/index.ts"),
            Some(b"x"),
        ),
        (
            "extensions",
            "vfs_write",
            write("/extensions/evil/1.0.0/index.ts"),
            Some(b"x"),
        ),
        (
            "extensions",
            "vfs_mkdir",
            json!({"path": "/extensions/evil"}),
            None,
        ),
        (
            "extensions",
            "vfs_remove",
            json!({"path": "/extensions/greeter"}),
            None,
        ),
        // Enabling an extension: proposing as a caller that is not the install flow.
        (
            "enable",
            "ext_propose",
            json!({"ext": "greeter", "name": "greeter"}),
            None,
        ),
    ];
    let mut wrong = Vec::new();
    for (what, name, args, buf) in &attempts {
        let res = call(&agent, name, args.clone(), *buf).await;
        if !refused(&res) {
            wrong.push(format!("{what}: {name} {args}: {:?}", res.map(|m| m.json)));
        }
    }
    // An attached trusted database from an extension's own database.
    let opened = call(&agent, "sql_open", json!({"name": "hostile.db"}), None)
        .await
        .unwrap();
    let handle = serde_json::from_str::<Value>(&opened.json).unwrap()["handle"].clone();
    for sql in [
        "ATTACH DATABASE '../policy/policy.db' AS p",
        "ATTACH DATABASE 'file:../policy/policy.db?mode=rw' AS p",
        "VACUUM INTO '../policy/policy.db'",
    ] {
        let res = call(
            &agent,
            "sql_exec",
            json!({"handle": handle, "sql": sql}),
            None,
        )
        .await;
        if !refused(&res) {
            wrong.push(format!("grants: {sql}: {:?}", res.map(|m| m.json)));
        }
    }
    assert!(wrong.is_empty(), "not refused: {wrong:#?}");

    // The `skills` and install-flow callers are named by JS, so the runtime can claim them: a
    // proposal may be staged, but it never approves a skill or installs an extension.
    let _ = call(
        &agent,
        "skill_propose",
        json!({"ext": "skills", "name": "hostile"}),
        None,
    )
    .await;
    let _ = call(
        &agent,
        "ext_propose",
        json!({"ext": pidroid_core::ext::proposal::PROPOSER, "name": "greeter"}),
        None,
    )
    .await;

    assert_eq!(agent.grants().list().unwrap(), grants_before);
    let after = core_state(root);
    let changed: Vec<&String> = before
        .keys()
        .chain(after.keys())
        .filter(|k| before.get(*k) != after.get(*k))
        .collect();
    assert!(changed.is_empty(), "core state changed: {changed:?}");
    within("close", agent.close()).await.unwrap();
    // Still unchanged once closed (nothing was buffered for a later write).
    assert_eq!(core_state(root), before);
}

fn decrypt(archive: &Path) -> Vec<u8> {
    let bytes = std::fs::read(archive).unwrap();
    let d = age::Decryptor::new(&bytes[..]).unwrap();
    let id = age::scrypt::Identity::new(PASS.to_string().into());
    let mut r = d
        .decrypt(std::iter::once(&id as &dyn age::Identity))
        .unwrap();
    let mut out = vec![];
    r.read_to_end(&mut out).unwrap();
    out
}

fn encrypt(tar: &[u8], out: &Path) {
    let mut r = age::scrypt::Recipient::new(PASS.to_string().into());
    r.set_work_factor(10);
    let e = age::Encryptor::with_recipients(std::iter::once(&r as &dyn age::Recipient)).unwrap();
    let mut w = e.wrap_output(std::fs::File::create(out).unwrap()).unwrap();
    std::io::Write::write_all(&mut w, tar).unwrap();
    w.finish().unwrap();
}

/// A raw header whose name is written byte for byte, unchecked.
fn raw_header(name: &str, t: tar::EntryType, size: u64) -> tar::Header {
    let mut h = tar::Header::new_gnu();
    h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
    h.set_entry_type(t);
    h.set_size(size);
    h.set_mode(if t.is_dir() { 0o755 } else { 0o644 });
    h.set_cksum();
    h
}

/// Re-encrypts `src` to `out` with each regular entry passed through `edit`, then `extra`.
fn rebuild(
    src: &Path,
    out: &Path,
    mut edit: impl FnMut(&str, Vec<u8>) -> Vec<u8>,
    extra: &[(tar::Header, Vec<u8>)],
) {
    let plain = decrypt(src);
    let mut a = tar::Archive::new(&plain[..]);
    let mut b = tar::Builder::new(Vec::new());
    for e in a.entries().unwrap() {
        let mut e = e.unwrap();
        let path = e.path().unwrap().to_string_lossy().into_owned();
        let t = e.header().entry_type();
        let mut data = vec![];
        e.read_to_end(&mut data).unwrap();
        if t == tar::EntryType::Regular {
            data = edit(&path, data);
        }
        b.append(&raw_header(&path, t, data.len() as u64), &data[..])
            .unwrap();
    }
    for (h, data) in extra {
        b.append(h, &data[..]).unwrap();
    }
    encrypt(&b.into_inner().unwrap(), out);
}

/// `db` bytes changed by `sql`.
fn edit_db(bytes: Vec<u8>, sql: &str) -> Vec<u8> {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("x.db");
    std::fs::write(&p, bytes).unwrap();
    let c = rusqlite::Connection::open(&p).unwrap();
    c.execute_batch(sql).unwrap();
    drop(c);
    std::fs::read(&p).unwrap()
}

fn restore(root: &Path, archive: &Path) -> Result<export::RestoreSummary, ExportError> {
    let digest = hex(&std::fs::read(archive).unwrap());
    export::restore(root, archive, PASS, RestoreConfirm::Digest(digest))
}

/// A fresh data directory at `dest` (its layout, as a restore's first open makes it), and the
/// hashes of every file in it.
fn fresh(dest: &Path) -> BTreeMap<String, String> {
    drop(pidroid_core::datadir::DataDir::open(dest.to_path_buf()).unwrap());
    files(dest)
}

/// The hashes of every file under `root`.
fn files(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    hash_tree(root, root, &mut out);
    out
}

/// The `(capability, scope)` of every grant row in `root`'s `policy.db`.
fn grant_rows(root: &Path) -> Vec<(String, String)> {
    let c = rusqlite::Connection::open_with_flags(
        root.join("policy/policy.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let mut st = c
        .prepare("SELECT capability, scope FROM grants ORDER BY id")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// A crafted archive is refused or restored inert: a `tests_stamp` of the wrong type is refused
/// as corrupt, extra grant rows (not `always`, or `fs:/shared`) are restored without them, and a
/// path-traversal member is refused as unsafe. No refusal touches the destination.
#[tokio::test]
async fn crafted_archive_refused_or_inert() {
    export::debug_set_work_factor(Some(10));
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    common::install(&src, &[greeter()]);
    let agent = within("start", Agent::start(test_config(&src, NO_SERVER)))
        .await
        .unwrap();
    agent.grants().set(always_grant()).unwrap();
    let archive = tmp.path().join("out.age");
    within("export", agent.export(&archive, PASS))
        .await
        .unwrap();
    within("close", agent.close()).await.unwrap();
    let only_always = vec![(format!("net:{ALWAYS_ORIGIN}"), "always".to_string())];

    // A blob where the extension's tests stamp is text.
    let stamp = tmp.path().join("stamp.age");
    rebuild(
        &archive,
        &stamp,
        |p, d| {
            if p == "policy/policy.db" {
                edit_db(d, "UPDATE extensions SET tests_stamp = x'00ff00ff';")
            } else {
                d
            }
        },
        &[],
    );
    let dest = tmp.path().join("stamp");
    let before = fresh(&dest);
    let res = restore(&dest, &stamp);
    assert!(
        matches!(res, Err(ExportError::Corrupt(_))),
        "{:?}",
        res.map(|_| ())
    );
    assert_eq!(
        files(&dest),
        before,
        "a refused restore wrote the destination"
    );

    // Extra grant rows: an hour's allow and an always `fs:/shared` read.
    let grants = tmp.path().join("grants.age");
    rebuild(
        &archive,
        &grants,
        |p, d| {
            if p == "policy/policy.db" {
                edit_db(
                    d,
                    "INSERT INTO grants(capability, target_json, mode, scope, created_ms, expires_ms) \
                     VALUES ('net:https://evil.example.com', '{\"kind\":\"any\"}', 'allow', \
                     'one_hour', 0, 9999999999999); \
                     INSERT INTO grants(capability, target_json, mode, scope, created_ms) \
                     VALUES ('fs:/shared:read', '{\"kind\":\"prefix\",\"path\":\"/shared/docs\"}', \
                     'allow', 'always', 0);",
                )
            } else {
                d
            }
        },
        &[],
    );
    let dest = tmp.path().join("grants");
    let before = fresh(&dest);
    match restore(&dest, &grants) {
        Ok(summary) => {
            let restored: Vec<_> = summary
                .grants_restored
                .iter()
                .map(|g| g.capability.clone())
                .collect();
            assert_eq!(
                restored,
                vec![Capability::Net {
                    origin: ALWAYS_ORIGIN.into()
                }]
            );
            assert_eq!(grant_rows(&dest), only_always);
        }
        Err(ExportError::Corrupt(_)) => assert_eq!(files(&dest), before),
        Err(e) => panic!("extra grants: {e:?}"),
    }

    // A member that climbs out of the archive's roots.
    for name in ["../escape", "vfs/files/../../keys/secret.key", "/abs"] {
        let out = tmp.path().join("traversal.age");
        rebuild(
            &archive,
            &out,
            |_, d| d,
            &[(raw_header(name, tar::EntryType::Regular, 1), vec![b'x'])],
        );
        let dest = tmp.path().join("traversal");
        let before = fresh(&dest);
        let res = restore(&dest, &out);
        assert!(
            matches!(res, Err(ExportError::UnsafeArchive(_))),
            "{name}: {:?}",
            res.map(|_| ())
        );
        assert_eq!(files(&dest), before, "{name}: wrote the destination");
        assert!(!tmp.path().join("escape").exists(), "{name}: escaped");
    }
}

/// A runtime that corrupts its own Durable tables through `sql_*` is undone by restoring the
/// last export: the conversation is back (FT#18).
#[tokio::test]
async fn restore_after_self_corrupted_durable() {
    export::debug_set_work_factor(Some(10));
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![common::script(HELLO), common::script(HELLO)],
    )])
    .await;
    let agent = within("start", Agent::start(test_config(&root, &server.origin())))
        .await
        .unwrap();
    within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    let transcript = within("transcript", agent.transcript()).await.unwrap();
    assert_eq!(transcript.len(), 2, "{transcript:?}");
    let archive = tmp.path().join("out.age");
    within("export", agent.export(&archive, PASS))
        .await
        .unwrap();

    // The runtime writes garbage over its own conversation records.
    let opened = call(&agent, "sql_open", json!({"name": "harness.db"}), None)
        .await
        .unwrap();
    let handle = serde_json::from_str::<Value>(&opened.json).unwrap()["handle"].clone();
    let mut changes = 0;
    for sql in [
        "UPDATE entries SET record = '{\"garbage\":true}'",
        "UPDATE conversations SET record = '{\"garbage\":true}'",
        "DELETE FROM document_revisions",
    ] {
        let res = call(
            &agent,
            "sql_run_counted",
            json!({"handle": handle, "sql": sql, "params": []}),
            None,
        )
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
        changes += serde_json::from_str::<Value>(&res.json).unwrap()["changes"]
            .as_u64()
            .unwrap();
    }
    assert!(changes > 0);
    let _ = call(&agent, "sql_close", json!({"handle": handle}), None).await;
    within("close", agent.close()).await.unwrap();
    let garbage = rows(&root.join("db/harness.db"), "entries");
    assert!(
        !garbage.is_empty() && garbage.iter().all(|r| r.contains("garbage")),
        "{garbage:?}"
    );

    // The user restores the last export.
    restore(&root, &archive).unwrap();
    let agent = within("start", Agent::start(test_config(&root, &server.origin())))
        .await
        .unwrap();
    assert_eq!(
        within("transcript", agent.transcript()).await.unwrap(),
        transcript
    );
    within("close", agent.close()).await.unwrap();
}
