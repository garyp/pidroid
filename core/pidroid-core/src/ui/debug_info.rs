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
    collect_with(host, root, &system_property)
}

/// [`collect`] with the system-property reader `prop` (a stub in tests).
pub fn collect_with(
    host: &HostInfo,
    root: &Path,
    prop: &dyn Fn(&str) -> Option<String>,
) -> UiDebugInfo {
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
        android_release: prop("ro.build.version.release"),
        android_sdk: prop("ro.build.version.sdk"),
        device_manufacturer: prop("ro.product.manufacturer"),
        device_model: prop("ro.product.model"),
        build_fingerprint: prop("ro.build.fingerprint"),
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
        "androidRelease": info.android_release,
        "androidSdk": info.android_sdk,
        "deviceManufacturer": info.device_manufacturer,
        "deviceModel": info.device_model,
        "buildFingerprint": info.build_fingerprint,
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
        let i = collect_with(&host(), dir.path(), &props);
        assert_eq!(i.android_release.as_deref(), Some("16"));
        assert_eq!(i.android_sdk.as_deref(), Some("36"));
        assert_eq!(i.device_manufacturer.as_deref(), Some("Google"));
        assert_eq!(i.device_model.as_deref(), Some("Pixel 9"));
        assert!(i.build_fingerprint.unwrap().starts_with("google/husky"));
        let j = to_json(&collect_with(&host(), dir.path(), &props));
        assert_eq!(j["deviceModel"], "Pixel 9");
        assert_eq!(j["androidSdk"], "36");
        // Off Android (here): nothing, and nothing else is affected.
        let none = collect(&host(), dir.path());
        assert_eq!(none.device_model, None);
        assert_eq!(to_json(&none)["deviceModel"], serde_json::Value::Null);
    }
}
