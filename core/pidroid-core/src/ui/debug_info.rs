//! The build's and the phone's debug facts: one function ([`collect`]) read by both Settings →
//! Diagnostics ([`crate::ui::api::debug_info`]) and the bug report's `manifest.json`
//! ([`crate::ui::export_bug`]), so the two show the same fields. Only non-secret, non-conversation
//! facts belong here; per-thread counts stay in the bug report.

use std::path::Path;

use crate::ui::api::types::UiDebugInfo;

/// What the host says: the app's version and the operating system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInfo {
    /// `versionName`.
    pub version_name: String,
    /// `versionCode`.
    pub version_code: i64,
    /// The operating system, as Dart reports it.
    pub platform: String,
}

/// The build's commit (`build.rs`: `git rev-parse HEAD`, `-dirty`, or `unknown`).
pub const GIT_COMMIT: &str = env!("PIDROID_GIT_COMMIT");

/// Pi Durable's schema version in `<root>/db/harness.db`, if there is one.
fn harness_schema(root: &Path) -> Option<i64> {
    let path = root.join("db").join("harness.db");
    if !path.exists() {
        return None;
    }
    let conn = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    conn.query_row("SELECT max(version) FROM durable_schema", [], |r| {
        r.get::<_, Option<i64>>(0)
    })
    .ok()
    .flatten()
}

/// The debug facts for the host `host`, the data directory `root` (its Durable schema version).
pub fn collect(host: &HostInfo, root: &Path) -> UiDebugInfo {
    UiDebugInfo {
        app_version_name: host.version_name.clone(),
        app_version_code: host.version_code,
        core_version: env!("CARGO_PKG_VERSION").to_owned(),
        git_commit: GIT_COMMIT.to_owned(),
        runtime_build: crate::resources::RESOURCES_SHA256.to_owned(),
        api_stamp: crate::ext::api_stamp().to_owned(),
        harness_schema: harness_schema(root),
        policy_schema: crate::policy::schema_version(),
        surfaces_schema: crate::surfaces::SURFACES_VERSION,
        platform: host.platform.clone(),
        target: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
    }
}

/// `info` as the bug report's manifest `build` object.
pub fn to_json(info: &UiDebugInfo) -> serde_json::Value {
    serde_json::json!({
        "appVersionName": info.app_version_name,
        "appVersionCode": info.app_version_code,
        "coreVersion": info.core_version,
        "gitCommit": info.git_commit,
        "runtimeBuild": info.runtime_build,
        "apiStamp": info.api_stamp,
        "harnessSchema": info.harness_schema,
        "policySchema": info.policy_schema,
        "surfacesSchema": info.surfaces_schema,
        "platform": info.platform,
        "target": info.target,
    })
}
