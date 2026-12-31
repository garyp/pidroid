//! The committed exchanges between the kernel and the trusted side (`core/trusted/tests/exchanges/`): each scenario
//! here, on a fixed clock, gives the exchanges in its file, which `core/trusted/tests/replay.rs` replays.
//! `PIDROID_EXCHANGES_UPDATE=1` rewrites the files.

use std::path::Path;
use std::sync::Arc;

use pidroid_core::broker::ManualClock;
use pidroid_core::gateway::{BudgetLimits, ModelBudget};
use pidroid_core::policy::{NoticeKind, PolicyStore};
use pidroid_trusted_iface::Exchange;

/// 2026-11-25T12:00Z.
const NOON_UTC: u64 = 1_795_608_000_000;

/// The exchanges `scenario` causes, named `names` in the order they happen.
fn recorded(names: &[&str], scenario: impl FnOnce()) -> Vec<Exchange> {
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("PIDROID_EXCHANGES", dir.path());
    scenario();
    std::env::remove_var("PIDROID_EXCHANGES");
    let mut files: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    files.sort();
    assert_eq!(files.len(), names.len(), "exchanges recorded");
    files
        .iter()
        .zip(names)
        .map(|(file, name)| {
            let mut x: Exchange = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
            x.name = name.to_string();
            x
        })
        .collect()
}

/// Compares `exchanges` with the committed `file`.
fn check(file: &str, exchanges: &[Exchange]) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../trusted/tests/exchanges")
        .join(file);
    if std::env::var_os("PIDROID_EXCHANGES_UPDATE").is_some() {
        let mut json = serde_json::to_string_pretty(exchanges).unwrap();
        json.push('\n');
        std::fs::write(&path, json).unwrap();
    }
    let committed: Vec<Exchange> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        exchanges, committed,
        "{file} (PIDROID_EXCHANGES_UPDATE=1 rewrites it)"
    );
}

#[test]
fn spending() {
    let dir = tempfile::tempdir().unwrap();
    let policy = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
    let budget = ModelBudget::new(policy.clone(), Arc::new(ManualClock::new(NOON_UTC)));
    let set = |daily_requests, daily_bytes| {
        budget
            .set_limits(BudgetLimits {
                daily_requests,
                daily_bytes,
            })
            .unwrap()
    };
    let exchanges = recorded(
        &[
            "limits set",
            "80% of bytes",
            "80% of requests",
            "the request limit",
            "limits raised",
            "80% of requests again the same day",
            "limits removed",
        ],
        || {
            set(Some(5), Some(1_000));
            budget.admit(800).unwrap();
            for _ in 0..4 {
                budget.admit(0).unwrap();
            }
            assert!(budget.admit(0).is_err());
            set(Some(10), None);
            for _ in 0..3 {
                budget.admit(0).unwrap();
            }
            set(None, None);
        },
    );
    check("spending.json", &exchanges);
    // One warning for each metric and one cap notice, each with one audit row.
    let kinds: Vec<_> = policy.notices().unwrap().iter().map(|n| n.kind).collect();
    assert_eq!(
        kinds,
        [
            NoticeKind::BudgetCap,
            NoticeKind::BudgetWarning,
            NoticeKind::BudgetWarning
        ]
    );
    let levels: Vec<_> = policy
        .audit_tail(100)
        .unwrap()
        .into_iter()
        .map(|r| r.detail["level"].clone())
        .collect();
    assert_eq!(levels, ["cap", "80%", "80%"]);
}
