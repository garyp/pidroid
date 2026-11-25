//! The SQLite authorizer: what SQL from JS may not do.
//!
//! Installed after the connection is configured (WAL, `synchronous=NORMAL`, limits), so the
//! configuration pragmas themselves never pass through it. It runs at prepare time, so a
//! denied statement fails at prepare, before it touches any file.
//!
//! SQLite does not report every denial as `SQLITE_AUTH`: a denied function fails with
//! `SQLITE_ERROR` ("not authorized to use function"). So the callback also raises a flag on
//! each denial, which the facade reads to report `SqlDenied` whatever the error code.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rusqlite::hooks::{AuthAction, AuthContext, Authorization};

/// Pragmas JS may issue (read or write). Everything else is denied: most pragmas change
/// durability (`journal_mode`, `synchronous`), reach the file system (`temp_store_directory`)
/// or corrupt the schema (`writable_schema`).
///
/// The storage conformance run issues no pragmas, so nothing beyond the base list is here.
const ALLOWED_PRAGMAS: &[&str] = &[
    "user_version",
    "table_info",
    "index_list",
    "index_info",
    "foreign_key_list",
];

/// The authorizer callback installed on every facade connection; it sets `denied` whenever
/// it refuses something.
pub(crate) fn authorizer(
    denied: Arc<AtomicBool>,
) -> impl for<'r> FnMut(AuthContext<'r>) -> Authorization + Send + 'static {
    move |ctx| {
        let verdict = decide(&ctx);
        if verdict == Authorization::Deny {
            denied.store(true, Ordering::Relaxed);
        }
        verdict
    }
}

fn decide(ctx: &AuthContext<'_>) -> Authorization {
    match ctx.action {
        // Attach is how SQL reaches another file; `VACUUM INTO` attaches its target too.
        AuthAction::Attach { .. } | AuthAction::Detach { .. } => Authorization::Deny,
        AuthAction::Function { function_name }
            if function_name.eq_ignore_ascii_case("load_extension") =>
        {
            Authorization::Deny
        }
        AuthAction::Pragma { pragma_name, .. } => {
            if ALLOWED_PRAGMAS
                .iter()
                .any(|p| p.eq_ignore_ascii_case(pragma_name))
            {
                Authorization::Allow
            } else {
                Authorization::Deny
            }
        }
        _ => Authorization::Allow,
    }
}
