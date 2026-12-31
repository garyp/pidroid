//! The model gateway's daily budget (spec §7.5).
//!
//! Egress counts every request to a model route's origin (any provider, keyed or not; any
//! method, any path, on the route or not; every redirect hop), with its request body bytes, and
//! the response bytes as JS reads them. Counts land in `policy.db`'s `budget_usage` row for the
//! current local day ([`local_day`]), so the day rolls over at the device's local midnight.
//!
//! A cap is checked when a request starts ([`ModelBudget::admit`]): a response already streaming
//! finishes even if it crosses the cap. Crossing 80% of a cap adds one `BudgetWarning` notice
//! per metric per local day; a refusal adds one `BudgetCap` notice and one `Budget{level:"cap"}`
//! audit row per local day (ruling S5), so Durable's retries of a refused request add neither.
//! Counting and comparing happen here. What a crossed mark adds, and the stored limits, are the
//! trusted side's (`crate::trusted`).
//!
//! The cap covers AI providers only (preflight F2; `docs/release/known-limits.md`, "Spending"):
//! an MCP endpoint's traffic (an ordinary `tools/call` included) and a `net:`-granted origin that
//! no model route uses are not counted. A server and a provider never share an origin
//! ([`crate::mcp::config`]), so no MCP hop is a provider's. The defaults are
//! [`BudgetLimits::default`]; [`budget_line`] words them for Settings.
//!
//! Spend (tokens, cost) is not parsed here: it comes from Durable's `harness.usage()`
//! ([`Agent::usage`](crate::agent::Agent::usage)).

use std::sync::{Arc, Mutex};

use pidroid_trusted::TrustedSide;
use pidroid_trusted_iface::{Event, Limits, Metric, Unavailable, What};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::broker::{local_day, Clock};
use crate::policy::{PolicyError, PolicyStore};
use crate::trusted::Seam;

/// The `settings` key holding the limits.
pub(crate) const LIMITS_KEY: &str = "budget.limits";

/// Daily caps; `None` is unlimited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetLimits {
    pub daily_requests: Option<u64>,
    /// Request plus response bytes.
    pub daily_bytes: Option<u64>,
}

impl Default for BudgetLimits {
    /// 300 requests and 100 MiB a day (`DESIGN` W7, Decision 25).
    fn default() -> Self {
        Self {
            daily_requests: Some(300),
            daily_bytes: Some(100 << 20),
        }
    }
}

/// The line Settings shows on the Providers and Budgets pages and once after the first
/// credential is saved (Copy; Phase 4b G11, G18): what the saved `limits` stop, and that they are
/// no limit in money. Bytes show as whole MB, `bytes / 1,048,576` (the Budgets field stores whole
/// MiB, F19), so the default shows `100 MB`.
pub fn budget_line(limits: &BudgetLimits) -> String {
    const CHANGE: &str = "Change it in Settings \u{2192} Budgets.";
    let requests = limits.daily_requests.map(|n| match n {
        1 => "1 request".to_string(),
        n => format!("{} requests", grouped(n)),
    });
    let bytes = limits
        .daily_bytes
        .map(|n| format!("{} MB", grouped(n / (1 << 20))));
    let what = match (requests, bytes) {
        (Some(r), Some(b)) => format!("{r} or {b}"),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => {
            return format!("PiDroid has no daily limit on calls to AI providers. {CHANGE}")
        }
    };
    format!(
        "PiDroid stops calling AI providers after {what} a day. This is not a limit in money. \
         {CHANGE}"
    )
}

/// `n` with a comma between each group of three digits (`1,500`).
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetStatus {
    /// The local date, `"YYYY-MM-DD"`.
    pub day: String,
    pub requests: u64,
    pub bytes: u64,
    pub limits: BudgetLimits,
}

#[derive(Debug, thiserror::Error)]
#[error("BudgetExceeded: {0}")]
pub struct BudgetError(pub String);

/// The refusal of a request over metric `m`'s cap.
fn cap_error(m: Metric) -> BudgetError {
    BudgetError(format!(
        "the daily model {} cap is reached; it resets at local midnight",
        name(m)
    ))
}

pub struct ModelBudget {
    policy: Arc<PolicyStore>,
    seam: Seam,
    clock: Arc<dyn Clock>,
    limits: Mutex<BudgetLimits>,
}

fn name(m: Metric) -> &'static str {
    match m {
        Metric::Requests => "requests",
        Metric::Bytes => "bytes",
    }
}

fn cap(m: Metric, l: &BudgetLimits) -> Option<u64> {
    match m {
        Metric::Requests => l.daily_requests,
        Metric::Bytes => l.daily_bytes,
    }
}

/// The metric that is at or over its cap, and the cap.
fn reached(limits: &BudgetLimits, requests: u64, bytes: u64) -> Option<(Metric, u64)> {
    [(Metric::Requests, requests), (Metric::Bytes, bytes)]
        .into_iter()
        .find_map(|(m, n)| cap(m, limits).filter(|cap| n >= *cap).map(|cap| (m, cap)))
}

impl ModelBudget {
    /// The budget stored in `policy`, with its limits read from its settings (the defaults if
    /// none are stored or they cannot be read).
    pub fn new(policy: Arc<PolicyStore>, clock: Arc<dyn Clock>) -> Arc<Self> {
        let limits = read_limits(&policy).unwrap_or_else(|e| {
            log::error!(target: "pidroid::gateway", "budget limits unreadable, using defaults: {e}");
            None
        });
        Arc::new(Self {
            seam: Seam::new(policy.clone(), Arc::new(TrustedSide)),
            policy,
            clock,
            limits: Mutex::new(limits.unwrap_or_default()),
        })
    }

    /// Admits one request that sends `bytes_out` body bytes: refused when today's count is at
    /// or over either cap, else counted.
    pub fn admit(&self, bytes_out: u64) -> Result<(), BudgetError> {
        let limits = self.limits();
        let day = local_day(&*self.clock);
        let res = self.policy.with_tx(|tx| {
            let (requests, bytes) = read_row(tx, &day)?;
            if let Some(over) = reached(&limits, requests, bytes) {
                return Ok(Err(over));
            }
            add(tx, &day, 1, bytes_out)?;
            Ok(Ok((requests, bytes)))
        });
        match res {
            Ok(Ok((requests, bytes))) => {
                self.warn(&day, &limits, Metric::Requests, requests, requests + 1);
                let after = bytes.saturating_add(bytes_out);
                self.warn(&day, &limits, Metric::Bytes, bytes, after);
                Ok(())
            }
            Ok(Err((m, cap))) => {
                self.cap_reached(&day, m, cap);
                Err(cap_error(m))
            }
            // Fail closed: a request that cannot be counted is not sent.
            Err(e) => Err(BudgetError(format!("budget storage: {e}"))),
        }
    }

    /// Whether one request would be admitted now, without counting it: refused as
    /// [`Self::admit`] refuses (with its cap notice) when today's count is at or over either
    /// cap. Egress checks it before it renews a sign-in's token for a request (Phase 4b Task 3).
    pub fn check(&self) -> Result<(), BudgetError> {
        let limits = self.limits();
        let day = local_day(&*self.clock);
        let res = self.policy.with_tx(|tx| {
            let (requests, bytes) = read_row(tx, &day)?;
            Ok(reached(&limits, requests, bytes))
        });
        match res {
            Ok(None) => Ok(()),
            Ok(Some((m, cap))) => {
                self.cap_reached(&day, m, cap);
                Err(cap_error(m))
            }
            Err(e) => Err(BudgetError(format!("budget storage: {e}"))),
        }
    }

    /// Counts `n` response bytes; never refuses (a cap is checked when a request starts).
    pub fn add_bytes(&self, n: u64) {
        if n == 0 {
            return;
        }
        let limits = self.limits();
        let day = local_day(&*self.clock);
        let res = self.policy.with_tx(|tx| {
            let (_, bytes) = read_row(tx, &day)?;
            add(tx, &day, 0, n)?;
            Ok(bytes)
        });
        match res {
            Ok(before) => self.warn(
                &day,
                &limits,
                Metric::Bytes,
                before,
                before.saturating_add(n),
            ),
            Err(e) => log::error!(target: "pidroid::gateway", "response bytes not counted: {e}"),
        }
    }

    /// Today's counts and the limits.
    pub fn status(&self) -> BudgetStatus {
        let day = local_day(&*self.clock);
        let (requests, bytes) = self
            .policy
            .with_tx(|tx| read_row(tx, &day))
            .unwrap_or_else(|e| {
                log::error!(target: "pidroid::gateway", "budget unreadable: {e}");
                (0, 0)
            });
        BudgetStatus {
            day,
            requests,
            bytes,
            limits: self.limits(),
        }
    }

    /// Stores new limits; they apply from the next request. For the trusted UI only.
    pub fn set_limits(&self, l: BudgetLimits) -> Result<(), PolicyError> {
        let limits = Limits {
            daily_requests: l.daily_requests,
            daily_bytes: l.daily_bytes,
        };
        self.seam
            .ask(&|| Ok(self.event(What::SetLimits { limits })))
            .map_err(|e| PolicyError::Sqlite(e.0))?;
        let stored = read_limits(&self.policy)?;
        *self.limits.lock().unwrap_or_else(|e| e.into_inner()) = stored.unwrap_or_default();
        Ok(())
    }

    fn limits(&self) -> BudgetLimits {
        *self.limits.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Tells the trusted side when a count crosses 80% of its cap.
    fn warn(&self, day: &str, limits: &BudgetLimits, m: Metric, before: u64, after: u64) {
        let Some(cap) = cap(m, limits) else { return };
        let mark = u128::from(cap) * 4;
        if u128::from(before) * 5 >= mark || u128::from(after) * 5 < mark {
            return;
        }
        if let Err(e) = self.spending_reached(day, m, 80, cap) {
            log::error!(target: "pidroid::gateway", "budget warning lost: {e}");
        }
    }

    /// Tells the trusted side that a request was refused at `m`'s cap.
    fn cap_reached(&self, day: &str, m: Metric, cap: u64) {
        if let Err(e) = self.spending_reached(day, m, 100, cap) {
            log::error!(target: "pidroid::gateway", "budget cap notice lost: {e}");
        }
    }

    fn spending_reached(
        &self,
        day: &str,
        metric: Metric,
        percent: u8,
        cap: u64,
    ) -> Result<(), Unavailable> {
        let what = What::SpendingReached {
            metric,
            percent,
            cap,
            day: day.into(),
        };
        self.seam.ask(&|| Ok(self.event(what.clone())))?;
        Ok(())
    }

    fn event(&self, what: What) -> Event {
        let now_ms = self.clock.now_ms();
        Event {
            now_ms,
            local_day: local_day(&*self.clock),
            utc_offset_secs: self.clock.local_offset_secs(now_ms),
            what,
        }
    }
}

fn read_limits(policy: &PolicyStore) -> Result<Option<BudgetLimits>, PolicyError> {
    let stored: Option<String> = policy.with_tx(|tx| {
        Ok(tx
            .query_row(
                "SELECT value_json FROM settings WHERE key = ?1",
                [LIMITS_KEY],
                |r| r.get(0),
            )
            .optional()?)
    })?;
    stored
        .map(|s| {
            serde_json::from_str(&s)
                .map_err(|e| PolicyError::Corrupt(format!("bad budget limits: {e}")))
        })
        .transpose()
}

fn read_row(tx: &rusqlite::Transaction<'_>, day: &str) -> Result<(u64, u64), PolicyError> {
    let row: Option<(i64, i64)> = tx
        .query_row(
            "SELECT requests, bytes FROM budget_usage WHERE day = ?1",
            [day],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (r, b) = row.unwrap_or_default();
    Ok((r.max(0) as u64, b.max(0) as u64))
}

fn add(
    tx: &rusqlite::Transaction<'_>,
    day: &str,
    requests: u64,
    bytes: u64,
) -> Result<(), PolicyError> {
    let as_i64 = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
    tx.execute(
        "INSERT INTO budget_usage(day, requests, bytes) VALUES (?1, ?2, ?3) \
         ON CONFLICT(day) DO UPDATE SET requests = requests + excluded.requests, \
         bytes = bytes + excluded.bytes",
        params![day, as_i64(requests), as_i64(bytes)],
    )?;
    Ok(())
}
