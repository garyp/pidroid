//! The seam between the kernel and the trusted side (`pidroid_trusted_iface`): an event goes across, the trusted side
//! reads through the kernel's services while it handles it, and the kernel does what the reply says. In debug and test
//! builds every message is encoded and decoded on the way, as it will be between processes.

#[cfg(feature = "test-hooks")]
mod record;

use std::cell::RefCell;
use std::sync::Arc;

use pidroid_trusted_iface::{
    Audit, Event, Kernel, NoticeChange, Reply, Served, Service, Trusted, Unavailable, Verdict,
};
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::policy::{insert_notice_once_per_day, NoticeKind, PolicyError, PolicyStore};

pub(crate) struct Seam {
    policy: Arc<PolicyStore>,
    trusted: Arc<dyn Trusted>,
}

/// A reply that was carried out.
pub(crate) struct Committed {
    #[cfg_attr(not(test), allow(dead_code))] // every verdict is `Done`
    pub verdict: Verdict,
    /// The row id after each write: a new row's, for an insert.
    #[cfg_attr(not(test), allow(dead_code))] // no event inserts a row whose id is wanted
    pub row_ids: Vec<i64>,
}

impl Seam {
    pub(crate) fn new(policy: Arc<PolicyStore>, trusted: Arc<dyn Trusted>) -> Self {
        Self { policy, trusted }
    }

    /// Passes the event `build` makes to the trusted side and carries out its reply: the writes and notices in one
    /// transaction, then the audit rows, of which one that cannot be written is logged. `Err` means that nothing was
    /// written. It blocks, so it is not called with a lock of the kernel's held.
    pub(crate) fn ask(
        &self,
        build: &dyn Fn() -> Result<Event, PolicyError>,
    ) -> Result<Committed, Unavailable> {
        let event = encoded(build().map_err(unavailable)?)?;
        let services = Services {
            policy: &self.policy,
            served: RefCell::default(),
        };
        let reply = encoded(self.trusted.handle(event.clone(), &services)?)?;
        #[cfg(feature = "test-hooks")]
        record::record(&pidroid_trusted_iface::Exchange {
            name: String::new(),
            event,
            services: services.served.into_inner(),
            reply: reply.clone(),
        });
        self.commit(reply)
    }

    fn commit(&self, reply: Reply) -> Result<Committed, Unavailable> {
        let (row_ids, mut audit, added) = self
            .policy
            .with_tx(|tx| {
                let mut row_ids = Vec::new();
                for write in &reply.writes {
                    row_ids.push(self.policy.write_trusted(tx, write)?);
                }
                let mut audit: Vec<&Audit> = Vec::new();
                let mut added = false;
                for notice in &reply.notices {
                    let NoticeChange::AddOnceADay {
                        kind,
                        key,
                        day,
                        detail,
                        audit: row,
                    } = notice;
                    let kind = NoticeKind::parse(kind)?;
                    if insert_notice_once_per_day(tx, kind, key, day, detail)?.is_some() {
                        added = true;
                        audit.extend(row);
                    }
                }
                Ok((row_ids, audit, added))
            })
            .map_err(unavailable)?;
        if added {
            self.policy.notices_changed();
        }
        audit.extend(&reply.audit);
        for row in audit {
            if let Err(e) = self
                .policy
                .insert_audit_row(row.ext.as_deref(), &row.kind, &row.detail)
            {
                log::error!(target: "pidroid::trusted", "audit record lost ({}): {e}", row.kind);
            }
        }
        Ok(Committed {
            verdict: reply.verdict,
            row_ids,
        })
    }
}

/// The kernel's services while one event is handled.
struct Services<'a> {
    policy: &'a PolicyStore,
    /// What was asked and answered, for the recording.
    served: RefCell<Vec<(Service, Served)>>,
}

impl Kernel for Services<'_> {
    fn serve(&self, call: Service) -> Served {
        let served = encoded(call).and_then(|call| {
            let served = match &call {
                Service::Query(statement) => match self.policy.read_trusted(statement) {
                    Ok(rows) => Served::Rows(rows),
                    Err(e) => Served::Failed(e.to_string()),
                },
            };
            if cfg!(feature = "test-hooks") {
                self.served.borrow_mut().push((call, served.clone()));
            }
            encoded(served)
        });
        served.unwrap_or_else(|e| Served::Failed(e.0))
    }
}

/// The failure without its prefix, so that a caller that reports it as a storage failure words it once.
fn unavailable(e: PolicyError) -> Unavailable {
    let (PolicyError::Sqlite(why) | PolicyError::Corrupt(why)) = e;
    Unavailable(why)
}

/// `message` as the other side would receive it, in debug and test builds.
fn encoded<T: Serialize + DeserializeOwned>(message: T) -> Result<T, Unavailable> {
    if !cfg!(any(debug_assertions, feature = "test-hooks")) {
        return Ok(message);
    }
    serde_json::to_vec(&message)
        .and_then(|bytes| serde_json::from_slice(&bytes))
        .map_err(|e| Unavailable(format!("a message does not survive encoding: {e}")))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use pidroid_trusted_iface::{
        Audit, Limits, Metric, NoticeChange, Served, Service, Statement, Verdict, What,
    };
    use serde_json::{json, Value};

    use super::*;
    use crate::datadir::DataDir;
    use crate::policy::NoticeKind;

    type Handle = dyn FnMut(&dyn Kernel) -> Result<Reply, Unavailable> + Send;

    /// A trusted side that does what the test says.
    struct Scripted(Mutex<Box<Handle>>);

    impl Trusted for Scripted {
        fn handle(&self, _: Event, kernel: &dyn Kernel) -> Result<Reply, Unavailable> {
            (self.0.lock().unwrap())(kernel)
        }
    }

    /// The store as the agent opens it.
    fn store() -> (tempfile::TempDir, Arc<PolicyStore>) {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::open(dir.path().join("data")).unwrap();
        let policy = PolicyStore::in_data_dir(Arc::new(data)).unwrap();
        (dir, policy)
    }

    fn seam(
        policy: &Arc<PolicyStore>,
        handle: impl FnMut(&dyn Kernel) -> Result<Reply, Unavailable> + Send + 'static,
    ) -> Seam {
        Seam::new(
            policy.clone(),
            Arc::new(Scripted(Mutex::new(Box::new(handle)))),
        )
    }

    fn event() -> Result<Event, PolicyError> {
        Ok(Event {
            now_ms: 1,
            local_day: "2026-11-25".into(),
            utc_offset_secs: 0,
            what: What::SetLimits {
                limits: Limits {
                    daily_requests: None,
                    daily_bytes: None,
                },
            },
        })
    }

    fn reply() -> Reply {
        Reply {
            verdict: Verdict::Done,
            writes: Vec::new(),
            audit: Vec::new(),
            notices: Vec::new(),
        }
    }

    fn statement(sql: &str) -> Statement {
        Statement {
            sql: sql.into(),
            params: Vec::new(),
        }
    }

    fn audit(level: &str) -> Audit {
        Audit {
            ext: None,
            kind: "Budget".into(),
            detail: json!({ "metric": "requests", "level": level }),
        }
    }

    fn warning() -> NoticeChange {
        NoticeChange::AddOnceADay {
            kind: "BudgetWarning".into(),
            key: "requests".into(),
            day: "2026-11-25".into(),
            detail: json!({ "cap": 5 }),
            audit: Some(audit("80%")),
        }
    }

    /// The audit rows' levels, oldest first.
    fn levels(policy: &PolicyStore) -> Vec<Value> {
        let mut rows = policy.audit_tail(100).unwrap();
        rows.reverse();
        rows.into_iter()
            .map(|r| r.detail["level"].clone())
            .collect()
    }

    fn count(policy: &PolicyStore, table: &str) -> i64 {
        policy
            .with_tx(|tx| {
                Ok(tx.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?)
            })
            .unwrap()
    }

    const SETTING: &str = "INSERT INTO settings(key, value_json) VALUES (?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json RETURNING key";

    fn setting(value: &str) -> Statement {
        Statement {
            sql: SETTING.into(),
            params: vec![json!("k"), json!(value)],
        }
    }

    #[test]
    fn a_reply_commits_its_writes_and_notices_then_its_audit() {
        let (_dir, policy) = store();
        let mut changes = policy.subscribe_notices();
        changes.mark_unchanged();
        let seam = seam(&policy, |_| {
            Ok(Reply {
                writes: vec![setting("1"), setting("2")],
                notices: vec![warning()],
                audit: vec![audit("cap")],
                ..reply()
            })
        });
        let done = seam.ask(&event).unwrap();
        assert_eq!(done.verdict, Verdict::Done);
        assert_eq!(done.row_ids.len(), 2);
        let value: String = policy
            .with_tx(|tx| {
                Ok(
                    tx.query_row("SELECT value_json FROM settings WHERE key = 'k'", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(value, "2");
        let notices = policy.notices().unwrap();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].kind, NoticeKind::BudgetWarning);
        assert_eq!(notices[0].detail, json!({ "cap": 5 }));
        assert!(changes.has_changed().unwrap());
        assert_eq!(levels(&policy), [json!("80%"), json!("cap")]);
    }

    #[test]
    fn the_same_notice_twice_in_a_day_leaves_one_audit_row() {
        let (_dir, policy) = store();
        let seam = seam(&policy, |_| {
            Ok(Reply {
                notices: vec![warning()],
                ..reply()
            })
        });
        seam.ask(&event).unwrap();
        seam.ask(&event).unwrap();
        assert_eq!(count(&policy, "notices"), 1);
        assert_eq!(levels(&policy), [json!("80%")]);
    }

    #[test]
    fn a_failed_write_commits_nothing() {
        let (_dir, policy) = store();
        let seam = seam(&policy, |_| {
            Ok(Reply {
                writes: vec![setting("1"), statement("INSERT INTO nowhere VALUES (1)")],
                notices: vec![warning()],
                audit: vec![audit("cap")],
                ..reply()
            })
        });
        assert!(seam.ask(&event).is_err());
        for table in ["settings", "notices", "audit"] {
            assert_eq!(count(&policy, table), 0, "{table}");
        }
    }

    /// Runs `statements` as reads during one event.
    fn read(policy: &Arc<PolicyStore>, statements: &[&str]) -> Vec<Served> {
        let out = Arc::new(Mutex::new(Vec::new()));
        let (seen, sql): (_, Vec<Statement>) = (
            out.clone(),
            statements.iter().map(|s| statement(s)).collect(),
        );
        seam(policy, move |kernel| {
            for s in &sql {
                seen.lock()
                    .unwrap()
                    .push(kernel.serve(Service::Query(s.clone())));
            }
            Ok(reply())
        })
        .ask(&event)
        .unwrap();
        let out = out.lock().unwrap().clone();
        out
    }

    #[test]
    fn a_read_may_only_read() {
        let (_dir, policy) = store();
        let refused = [
            "INSERT INTO settings(key, value_json) VALUES ('k', '1')",
            "UPDATE settings SET value_json = '2'",
            "DELETE FROM settings",
            "COMMIT",
            "BEGIN",
            "SAVEPOINT a",
            "ATTACH ':memory:' AS other",
            "PRAGMA user_version",
            "SELECT * FROM pragma_user_version",
            "VACUUM",
            "SELECT 1; SELECT 2",
        ];
        for (sql, served) in refused.iter().zip(read(&policy, &refused)) {
            assert!(matches!(served, Served::Failed(_)), "{sql}: {served:?}");
        }
        assert_eq!(count(&policy, "settings"), 0);
        let served = read(
            &policy,
            &[
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 3) \
                 SELECT i FROM n",
                "SELECT value, upper('a'), NULL, 1.5 FROM json_each('[9007199254740993]')",
            ],
        );
        assert_eq!(
            served,
            [
                Served::Rows(vec![vec![json!(1)], vec![json!(2)], vec![json!(3)]]),
                Served::Rows(vec![vec![
                    json!(9007199254740993_i64),
                    json!("A"),
                    Value::Null,
                    json!(1.5)
                ]]),
            ]
        );
    }

    #[test]
    fn a_write_may_only_change_rows() {
        let (_dir, policy) = store();
        // Makes `sqlite_stat1`, one of SQLite's own tables that a plain statement may change.
        policy
            .with_tx(|tx| Ok(tx.execute_batch("ANALYZE")?))
            .unwrap();
        for sql in [
            "COMMIT",
            "SAVEPOINT a",
            "CREATE TABLE t (x)",
            "CREATE TEMP TABLE t (x)",
            "DROP TABLE settings",
            "ALTER TABLE settings ADD COLUMN x",
            "PRAGMA user_version = 1",
            "ATTACH ':memory:' AS other",
            "VACUUM",
            "DELETE FROM sqlite_stat1",
        ] {
            let done = seam(&policy, move |_| {
                Ok(Reply {
                    writes: vec![setting("1"), statement(sql)],
                    ..reply()
                })
            })
            .ask(&event);
            assert!(done.is_err(), "{sql}");
            assert_eq!(count(&policy, "settings"), 0, "{sql}");
        }
        let done = seam(&policy, |_| {
            Ok(Reply {
                writes: vec![
                    setting("1"),
                    setting("2"),
                    statement(
                        "INSERT INTO reports(at_ms, kind, json) VALUES (1, 'k', '{}') RETURNING id",
                    ),
                    statement("UPDATE settings SET value_json = '3'"),
                    statement("DELETE FROM settings"),
                ],
                ..reply()
            })
        })
        .ask(&event)
        .unwrap();
        assert_eq!(done.row_ids[2], 1);
    }

    #[test]
    fn the_kernel_is_not_limited_after_a_trusted_statement() {
        let (_dir, policy) = store();
        let create = |n: u8| {
            policy
                .with_tx(|tx| Ok(tx.execute(&format!("CREATE TABLE t{n} (x)"), [])?))
                .unwrap();
        };
        assert!(matches!(
            read(&policy, &["PRAGMA user_version"])[..],
            [Served::Failed(_)]
        ));
        create(1);
        assert!(matches!(
            read(&policy, &["SELECT 1"])[..],
            [Served::Rows(_)]
        ));
        create(2);
        let done = seam(&policy, |_| {
            Ok(Reply {
                writes: vec![statement("DROP TABLE settings")],
                ..reply()
            })
        })
        .ask(&event);
        assert!(done.is_err());
        create(3);
    }

    #[test]
    fn messages_survive_encoding() {
        fn same<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug + Clone>(message: T) {
            assert_eq!(encoded(message.clone()), Ok(message));
        }
        let big = "9007199254740993".to_string();
        let limits = Limits {
            daily_requests: Some(u64::MAX),
            daily_bytes: None,
        };
        let spending = What::SpendingReached {
            metric: Metric::Bytes,
            percent: 80,
            cap: 9_007_199_254_740_993,
            day: big.clone(),
        };
        for what in [spending, What::SetLimits { limits }] {
            same(Event {
                now_ms: u64::MAX,
                local_day: big.clone(),
                utc_offset_secs: -3600,
                what,
            });
        }
        let query = Service::Query(Statement {
            sql: big.clone(),
            params: vec![json!(big), Value::Null, json!(i64::MIN)],
        });
        same(query);
        same(Served::Rows(vec![vec![json!(big)]]));
        same(Served::Failed(big.clone()));
        same(Reply {
            writes: vec![statement(&big)],
            audit: vec![audit(&big)],
            notices: vec![warning()],
            ..reply()
        });
        same(Unavailable(big));
    }
}
