use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Something that happened, with the time it happened at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub now_ms: u64,
    /// The local date, `"YYYY-MM-DD"`.
    pub local_day: String,
    pub utc_offset_secs: i32,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum What {
    /// The day's count of model traffic reached `percent` (80 or 100) of its cap.
    SpendingReached {
        metric: Metric,
        percent: u8,
        cap: u64,
        /// The local date the count belongs to.
        day: String,
    },
    /// The user set the daily limits.
    SetLimits { limits: Limits },
}

/// Which count of model traffic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Metric {
    Requests,
    Bytes,
}

/// Daily caps; `None` is unlimited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub daily_requests: Option<u64>,
    /// Request plus response bytes.
    pub daily_bytes: Option<u64>,
}

/// One SQL statement with its `?1`, `?2`, … parameters: `null`, a boolean, a number or a string.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Statement {
    pub sql: String,
    pub params: Vec<Value>,
}

/// What the trusted side asks of the kernel while it handles an event. A service only reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Service {
    Query(Statement),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Served {
    Rows(Vec<Vec<Value>>),
    Failed(String),
}

/// The answer to an event: the verdict, and what the kernel is to write. The writes and notices are committed in one
/// transaction; the audit rows follow it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub verdict: Verdict,
    pub writes: Vec<Statement>,
    pub audit: Vec<Audit>,
    pub notices: Vec<NoticeChange>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    /// The event is handled; there is nothing to decide.
    Done,
}

/// A row for the audit log: its kind and that kind's fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Audit {
    pub ext: Option<String>,
    pub kind: String,
    pub detail: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum NoticeChange {
    /// Adds a notice unless one of this `kind` and `key` was already added on `day`, dismissed or not.
    AddOnceADay {
        kind: String,
        key: String,
        day: String,
        detail: Value,
        /// Written only if the notice was added.
        audit: Option<Audit>,
    },
}

/// The kernel's services.
pub trait Kernel {
    fn serve(&self, call: Service) -> Served;
}

/// The trusted side.
pub trait Trusted: Send + Sync {
    fn handle(&self, event: Event, kernel: &dyn Kernel) -> Result<Reply, Unavailable>;
}

/// The event got no usable answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unavailable(pub String);

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unavailable {}

/// One event with everything that was said while it was handled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Exchange {
    pub name: String,
    pub event: Event,
    pub services: Vec<(Service, Served)>,
    pub reply: Reply,
}
