//! Audit events and the sinks that record them.
//!
//! Recording never fails the caller: the action being audited has already happened (or been
//! refused), so a storage error is logged and the event dropped.

use serde::Serialize;
use serde_json::Value;

/// One audited action. `ext` names the extension behind it, `None` for the core and the
/// harness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEvent {
    pub ext: Option<String>,
    pub kind: AuditKind,
}

/// What happened. Stored as the variant name (`kind`) and its fields as a JSON object
/// (`detail`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "detail")]
pub enum AuditKind {
    SqlDenied {
        db: String,
        detail: String,
    },
    /// One request hop; `status` is `None` when no response headers arrived.
    Egress {
        method: String,
        origin: String,
        status: Option<u16>,
        bytes_out: u64,
    },
    PlaceholderRefused {
        origin: String,
        /// `"body"`, `"url"`, `"header:<name>"`, `"location"` or `"method"`.
        place: String,
    },
    SsrfBlocked {
        host: String,
        ip: String,
    },
    /// A request was refused for want of a grant: its verb and path (a `net` path never holds
    /// the query), and the conversation and thread of its host call when known.
    CapabilityRequired {
        verb: String,
        path: String,
        conversation: Option<String>,
        thread: Option<String>,
    },
    /// A request was denied (a deny grant, the default, or the user's answer).
    CapabilityDenied {
        verb: String,
        path: String,
        conversation: Option<String>,
        thread: Option<String>,
    },
    /// npm's registry was looked up for a proposal's packages: under grant `grant`, which the answer to approval
    /// `approval` minted (`None` for one set in Settings).
    PackageLookUp {
        grant: Option<i64>,
        approval: Option<String>,
        conversation: Option<String>,
        thread: Option<String>,
    },
    /// A grant was stored; `conversation` is the thread root id of a `conversation` grant.
    GrantSet {
        verb: String,
        path: String,
        r#match: String,
        mode: String,
        scope: String,
        conversation: Option<String>,
    },
    GrantRevoked {
        verb: String,
        path: String,
        r#match: String,
        mode: String,
        scope: String,
        conversation: Option<String>,
    },
    ApprovalRequested {
        id: String,
        verb: String,
        path: String,
        conversation: Option<String>,
        thread: Option<String>,
    },
    ApprovalAnswered {
        id: String,
        decision: String,
        scope: String,
        /// The card's button (W3 C4): `"page"` (Allow on a page card), `"site"`, `"domain"`
        /// (site and subdomains), `"once"` (Allow once on a local-network card), `"allow"`
        /// (Allow on any other card) or `"deny"`.
        answer: String,
        /// How many items a picker answer allowed; `None` on any other card.
        picked: Option<usize>,
    },
    /// A mark of the model budget; the trusted side words the row (`crate::trusted`).
    Budget {
        metric: String,
        /// `"80%"` or `"cap"`.
        level: String,
    },
    SecretChanged {
        name: String,
        removed: bool,
    },
    /// An extension version was staged for the user's answer (`ext` is its name, as for the
    /// other extension kinds).
    ExtensionProposed {
        name: String,
        version: String,
        digest: String,
    },
    ExtensionInstalled {
        name: String,
        version: String,
        digest: String,
    },
    ExtensionRejected {
        name: String,
        version: String,
    },
    ExtensionEnabled {
        name: String,
        version: String,
    },
    ExtensionDisabled {
        name: String,
    },
    /// Installed versions were deleted: `version`, or every one with `None`.
    ExtensionDeleted {
        name: String,
        version: Option<String>,
    },
    /// A provider sign-in ended (Decision 15); `outcome` is a short code, never token text.
    SignIn {
        provider: String,
        method: String,
        outcome: String,
    },
    /// A sign-in's tokens were renewed, or the renewal failed.
    SignInRefresh {
        provider: String,
        outcome: String,
    },
    /// An MCP server sign-in (Phase 5, P14): `outcome` is `started`, `stored`, `cancelled`,
    /// `timed_out` or `failed: <Copy reason>`, never token text; `issuer_host` is the
    /// authorization server's host.
    McpSignIn {
        server: String,
        outcome: String,
        issuer_host: String,
    },
    /// An MCP sign-in's tokens were renewed, or the renewal failed, or a request was refused
    /// for an expired sign-in (Phase 5 Task 10): `outcome` is `ok`, `failed: <Copy reason>` or
    /// `refused: expired`, never token text; `issuer_host` is the authorization server's host
    /// (empty where egress refused a request, which does not read the sign-in's details).
    McpSignInRefresh {
        server: String,
        outcome: String,
        issuer_host: String,
    },
    Export,
    /// A read op of a device source reached Kotlin (Phase 6 design "Audit"; replaces
    /// `CalendarRead`): the source root, the op, how many items the request named, how many
    /// rows the checked result holds (`0` for a result with no list) and whether it was cut,
    /// and the conversation and thread of its host call when known. Never content, arguments,
    /// a query or names.
    DeviceRead {
        source: String,
        op: String,
        items: usize,
        rows: usize,
        truncated: bool,
        conversation: Option<String>,
        thread: Option<String>,
    },
    /// `harness.db` was copied before a Pi Durable upgrade ([`crate::backup`]): `from` is the
    /// version that last opened it (empty when its stamp was missing or unreadable), `to` the
    /// bundled version about to open it, `bytes` the copy's size.
    BackupMade {
        from: String,
        to: String,
        bytes: u64,
    },
    Restore {
        grants_restored: u32,
        /// The ids of the parts taken from the backup ([`crate::export::Part`]).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        parts: Vec<String>,
    },
}

impl AuditKind {
    /// The stored `(kind, detail)` pair; a variant without fields has detail `{}`.
    pub(crate) fn split(&self) -> (String, Value) {
        let mut v = serde_json::to_value(self).expect("audit kinds serialize");
        let kind = v["kind"].as_str().unwrap_or_default().to_string();
        let detail = match v.get_mut("detail") {
            Some(d) => d.take(),
            None => Value::Object(Default::default()),
        };
        (kind, detail)
    }
}

/// Where audit events go.
pub trait AuditSink: Send + Sync {
    /// Records `event`. Never fails the caller; an error is logged.
    fn record(&self, event: AuditEvent);
}

/// Test-only: keeps every event in memory.
#[cfg(any(test, feature = "test-hooks"))]
#[derive(Default)]
pub struct RecordingSink {
    pub events: std::sync::Mutex<Vec<AuditEvent>>,
}

#[cfg(any(test, feature = "test-hooks"))]
impl AuditSink for RecordingSink {
    fn record(&self, event: AuditEvent) {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(event);
    }
}
