//! The build's and the phone's debug facts: one function ([`collect`]) read by both Settings →
//! Diagnostics ([`crate::ui::api::debug_info`]) and the bug report's `manifest.json`
//! ([`crate::ui::export_bug`]), so the two show the same fields. Only non-secret, non-conversation
//! facts belong here; per-thread counts stay in the bug report.

use std::path::Path;

use crate::jsbuild::packages::{recorded_builds, BuildOutcome};
use crate::trusted_supervisor::record::{self, Range, Record};
use crate::ui::api::types::{UiBuildOutcome, UiDebugInfo, UiPackageBuild, UiTrustedProcess};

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

/// An Android system property (`getprop`), cut to a short line; `None` when unset or off Android.
#[cfg(target_os = "android")]
fn system_property(name: &str) -> Option<String> {
    use std::ffi::{c_char, c_int, CString};
    extern "C" {
        fn __system_property_get(name: *const c_char, value: *mut c_char) -> c_int;
    }
    // PROP_VALUE_MAX is 92.
    let mut buf = [0 as c_char; 92];
    let key = CString::new(name).ok()?;
    // SAFETY: `key` is NUL-terminated and `buf` holds PROP_VALUE_MAX bytes, which the call
    // fills with a NUL-terminated value.
    let len = unsafe { __system_property_get(key.as_ptr(), buf.as_mut_ptr()) };
    if len <= 0 {
        return None;
    }
    let bytes: Vec<u8> = buf[..len as usize].iter().map(|c| *c as u8).collect();
    Some(String::from_utf8_lossy(&bytes).trim().to_owned()).filter(|v| !v.is_empty())
}

/// Off Android there are no system properties.
#[cfg(not(target_os = "android"))]
fn system_property(_name: &str) -> Option<String> {
    None
}

/// The debug facts for the host `host`, the data directory `root` (its Durable schema version).
pub fn collect(host: &HostInfo, root: &Path) -> UiDebugInfo {
    collect_with(
        host,
        root,
        &system_property,
        crate::trusted_supervisor::ENABLED,
    )
}

/// [`collect`] with the system-property reader `prop` (a stub in tests); `trusted` says
/// whether to show the process record.
pub fn collect_with(
    host: &HostInfo,
    root: &Path,
    prop: &dyn Fn(&str) -> Option<String>,
    trusted: bool,
) -> UiDebugInfo {
    UiDebugInfo {
        app_version_name: host.version_name.clone(),
        app_version_code: host.version_code,
        core_version: env!("CARGO_PKG_VERSION").to_owned(),
        git_commit: GIT_COMMIT.to_owned(),
        runtime_build: crate::resources::RESOURCES_SHA256.to_owned(),
        api_stamp: crate::ext::api_stamp(),
        harness_schema: harness_schema(root),
        policy_schema: crate::policy::schema_version(),
        surfaces_schema: crate::surfaces::SURFACES_VERSION,
        platform: host.platform.clone(),
        target: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        android_release: prop("ro.build.version.release"),
        android_sdk: prop("ro.build.version.sdk"),
        device_manufacturer: prop("ro.product.manufacturer"),
        device_model: prop("ro.product.model"),
        build_fingerprint: prop("ro.build.fingerprint"),
        trusted_process: trusted.then(|| trusted_process(root)).flatten(),
        package_builds: package_builds(root),
    }
}

/// The package builds recorded in the data directory `root`.
fn package_builds(root: &Path) -> Vec<UiPackageBuild> {
    let bytes = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
    recorded_builds(root)
        .into_iter()
        .map(|b| UiPackageBuild {
            at_ms: b.at_ms,
            input_bytes: bytes(b.input_bytes),
            set_bytes: bytes(b.set_bytes),
            needed_bytes: bytes(b.needed_bytes),
            free_bytes: bytes(b.free_bytes),
            peak_bytes: b.peak_bytes.map(bytes),
            outcome: match b.outcome {
                BuildOutcome::Built => UiBuildOutcome::Built,
                BuildOutcome::NotStarted => UiBuildOutcome::NotStarted,
                BuildOutcome::RanOut => UiBuildOutcome::RanOut,
                BuildOutcome::Stopped => UiBuildOutcome::Stopped,
                BuildOutcome::Failed => UiBuildOutcome::Failed,
            },
        })
        .collect()
}

/// The process record of the data directory `root`.
fn trusted_process(root: &Path) -> Option<UiTrustedProcess> {
    let path = record::path(root);
    if !path.exists() {
        return None;
    }
    let r = Record::load(&path, 0);
    let latest = |v: Option<Range>| v.map(|r| r.latest as i64);
    let highest = |v: Option<Range>| v.map(|r| r.highest as i64);
    Some(UiTrustedProcess {
        since_ms: r.since_ms as i64,
        running: r.running,
        app_starts: r.app_starts,
        restarts: r.restarts,
        last_restart_ms: r.last_restart_ms.map(|v| v as i64),
        spawn_failures: r.spawn_failures,
        unanswered: r.unanswered,
        other_stops: r.other_stops.values().sum(),
        other_crashes: r.other_crashes.values().sum(),
        start_ms: latest(r.start_ms),
        start_highest_ms: highest(r.start_ms),
        ready_after_return_ms: latest(r.ready_after_return_ms),
        ready_after_return_highest_ms: highest(r.ready_after_return_ms),
        ping_us: latest(r.ping_us),
        ping_highest_us: highest(r.ping_us),
        big_ping_us: latest(r.big_ping_us),
        big_ping_highest_us: highest(r.big_ping_us),
        pss_kb: latest(r.pss_kb),
        pss_highest_kb: highest(r.pss_kb),
        private_kb: latest(r.private_kb),
        private_highest_kb: highest(r.private_kb),
        swap_pss_kb: latest(r.swap_pss_kb),
        swap_pss_highest_kb: highest(r.swap_pss_kb),
    })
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
        "androidRelease": info.android_release,
        "androidSdk": info.android_sdk,
        "deviceManufacturer": info.device_manufacturer,
        "deviceModel": info.device_model,
        "buildFingerprint": info.build_fingerprint,
        "packageBuilds": info.package_builds.iter().map(|b| serde_json::json!({
            "atMs": b.at_ms,
            "inputBytes": b.input_bytes,
            "setBytes": b.set_bytes,
            "neededBytes": b.needed_bytes,
            "freeBytes": b.free_bytes,
            "peakBytes": b.peak_bytes,
            "outcome": format!("{:?}", b.outcome),
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> HostInfo {
        HostInfo {
            version_name: "1".into(),
            version_code: 1,
            platform: "p".into(),
        }
    }

    #[test]
    fn a_recorded_package_build_is_shown_and_is_in_the_report() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("build-memory.json"),
            r#"{"format":1,"builds":[{"atMs":5,"inputBytes":4,"setBytes":3,"neededBytes":2,"freeBytes":1,"peakBytes":null,"outcome":"notStarted"}]}"#,
        )
        .unwrap();
        let info = collect_with(&host(), dir.path(), &|_| None, false);
        assert_eq!(info.package_builds[0].outcome, UiBuildOutcome::NotStarted);
        let j = to_json(&info);
        assert_eq!(j["packageBuilds"][0]["freeBytes"], 1);
        assert_eq!(j["packageBuilds"][0]["outcome"], "NotStarted");
    }

    #[test]
    fn reads_the_process_record_beside_the_data_directory() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("pidroid");
        assert_eq!(
            collect_with(&host(), &data, &|_| None, true).trusted_process,
            None
        );
        let mut r = Record::load(&record::path(&data), 7);
        r.restarted(8, None, "gone", serde_json::Value::Null);
        r.other_stops.insert("runtime".into(), 2);
        r.other_stops.insert("convert".into(), 1);
        r.other_crashes.insert("codemode".into(), 4);
        r.save(&record::path(&data)).unwrap();
        let shown = |on| collect_with(&host(), &data, &|_| None, on).trusted_process;
        // A build without the process shows nothing, whatever an earlier build recorded.
        assert_eq!(shown(false), None);
        let t = shown(true).unwrap();
        assert_eq!((t.since_ms, t.restarts, t.other_stops), (7, 1, 3));
        assert_eq!(t.other_crashes, 4);
        assert_eq!(t.last_restart_ms, Some(8));
    }

    #[test]
    fn reads_the_device_properties() {
        let props = |n: &str| {
            Some(
                match n {
                    "ro.build.version.release" => "16",
                    "ro.build.version.sdk" => "36",
                    "ro.product.manufacturer" => "Google",
                    "ro.product.model" => "Pixel 9",
                    "ro.build.fingerprint" => "google/husky/husky:16/BP1A/1:user/release-keys",
                    _ => return None,
                }
                .to_owned(),
            )
        };
        let dir = tempfile::tempdir().unwrap();
        let i = collect_with(&host(), dir.path(), &props, false);
        assert_eq!(i.android_release.as_deref(), Some("16"));
        assert_eq!(i.android_sdk.as_deref(), Some("36"));
        assert_eq!(i.device_manufacturer.as_deref(), Some("Google"));
        assert_eq!(i.device_model.as_deref(), Some("Pixel 9"));
        assert!(i.build_fingerprint.unwrap().starts_with("google/husky"));
        let j = to_json(&collect_with(&host(), dir.path(), &props, false));
        assert_eq!(j["deviceModel"], "Pixel 9");
        assert_eq!(j["androidSdk"], "36");
        // Off Android (here): nothing, and nothing else is affected.
        let none = collect(&host(), dir.path());
        assert_eq!(none.device_model, None);
        assert_eq!(to_json(&none)["deviceModel"], serde_json::Value::Null);
    }
}
