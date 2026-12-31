//! What the user is told about model traffic, and the limits the user sets (design 4.8). The kernel counts and
//! compares.

use pidroid_trusted_iface::{Audit, Limits, Metric, NoticeChange, Reply, Statement, Verdict};
use serde_json::json;

/// The settings key the limits are stored under.
const LIMITS_KEY: &str = "budget.limits";

/// A count reached 80% of its cap, or the cap itself: one notice, and its audit row, a day. Each metric warns once;
/// the cap is told once for both.
pub(crate) fn reached(metric: Metric, percent: u8, cap: u64, day: String) -> Reply {
    let metric = match metric {
        Metric::Requests => "requests",
        Metric::Bytes => "bytes",
    };
    let (kind, key, detail, level) = if percent < 100 {
        let detail = json!({ "metric": metric, "cap": cap, "day": day });
        ("BudgetWarning", metric, detail, "80%")
    } else {
        let detail = json!({ "metric": metric, "day": day });
        ("BudgetCap", "cap", detail, "cap")
    };
    Reply {
        notices: vec![NoticeChange::AddOnceADay {
            kind: kind.into(),
            key: key.into(),
            day,
            detail,
            audit: Some(Audit {
                ext: None,
                kind: "Budget".into(),
                detail: json!({ "metric": metric, "level": level }),
            }),
        }],
        ..done()
    }
}

pub(crate) fn set_limits(limits: Limits) -> Reply {
    let value = serde_json::to_string(&limits).expect("limits serialize");
    Reply {
        writes: vec![Statement {
            sql: "INSERT INTO settings(key, value_json) VALUES (?1, ?2) \
                  ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json"
                .into(),
            params: vec![LIMITS_KEY.into(), value.into()],
        }],
        ..done()
    }
}

fn done() -> Reply {
    Reply {
        verdict: Verdict::Done,
        writes: Vec::new(),
        audit: Vec::new(),
        notices: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    fn notice(kind: &str, key: &str, detail: Value, level: &str) -> Vec<NoticeChange> {
        vec![NoticeChange::AddOnceADay {
            kind: kind.into(),
            key: key.into(),
            day: "2026-11-25".into(),
            detail,
            audit: Some(Audit {
                ext: None,
                kind: "Budget".into(),
                detail: json!({ "metric": "bytes", "level": level }),
            }),
        }]
    }

    #[test]
    fn eighty_percent_warns_once_a_day_for_each_metric() {
        let reply = reached(Metric::Bytes, 80, 100, "2026-11-25".into());
        assert_eq!(
            reply.notices,
            notice(
                "BudgetWarning",
                "bytes",
                json!({ "metric": "bytes", "cap": 100, "day": "2026-11-25" }),
                "80%"
            )
        );
        assert!(reply.writes.is_empty() && reply.audit.is_empty());
    }

    #[test]
    fn a_reached_limit_tells_once_a_day_whatever_the_metric() {
        let reply = reached(Metric::Bytes, 100, 100, "2026-11-25".into());
        assert_eq!(
            reply.notices,
            notice(
                "BudgetCap",
                "cap",
                json!({ "metric": "bytes", "day": "2026-11-25" }),
                "cap"
            )
        );
    }

    #[test]
    fn set_limits_writes_the_settings_row() {
        let reply = set_limits(Limits {
            daily_requests: Some(2),
            daily_bytes: None,
        });
        assert_eq!(
            reply.writes,
            [Statement {
                sql: "INSERT INTO settings(key, value_json) VALUES (?1, ?2) \
                      ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json"
                    .into(),
                params: vec![
                    json!("budget.limits"),
                    json!(r#"{"daily_requests":2,"daily_bytes":null}"#)
                ],
            }]
        );
        assert!(reply.notices.is_empty());
    }
}
