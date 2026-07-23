// src-tauri/src/mount/registry.rs
//
// MountRegistry: source of truth for path → driver mapping.
// Built at app setup, frozen post-boot.

use std::collections::HashMap;
use std::sync::Arc;

use crate::mount::{Capabilities, FsDriver, FsError, MountPolicy, RelPath};

#[derive(Clone)]
pub enum DriverHandle {
    Rust(Arc<dyn FsDriver>),
    Js { driver_id: String },
}

#[derive(Clone)]
pub struct MountEntry {
    pub prefix: String,
    pub driver: DriverHandle,
    pub capabilities: Capabilities,
    pub policy: MountPolicy,
}

pub struct MountRegistry {
    entries: Vec<MountEntry>,
}

impl MountRegistry {
    pub fn new() -> Self {
        Self { entries: Vec::new() }
    }

    pub fn register(&mut self, prefix: &str, driver: Arc<dyn FsDriver>) -> Result<(), String> {
        let caps = driver.capabilities();
        let policy = default_policy(caps);
        self.register_inner(prefix, DriverHandle::Rust(driver), caps, policy)
    }

    pub fn register_js(&mut self, prefix: &str, driver_id: &str, capabilities: Capabilities) -> Result<(), String> {
        let policy = default_policy(capabilities);
        self.register_inner(prefix, DriverHandle::Js { driver_id: driver_id.to_string() }, capabilities, policy)
    }

    pub fn register_with_policy(&mut self, prefix: &str, driver: Arc<dyn FsDriver>, policy: MountPolicy) -> Result<(), String> {
        let caps = driver.capabilities();
        self.register_inner(prefix, DriverHandle::Rust(driver), caps, policy)
    }

    pub fn register_js_with_policy(&mut self, prefix: &str, driver_id: &str, capabilities: Capabilities, policy: MountPolicy) -> Result<(), String> {
        self.register_inner(prefix, DriverHandle::Js { driver_id: driver_id.to_string() }, capabilities, policy)
    }

    fn register_inner(&mut self, prefix: &str, driver: DriverHandle, capabilities: Capabilities, policy: MountPolicy) -> Result<(), String> {
        let normalized = normalize_prefix(prefix)?;
        if self.entries.iter().any(|e| e.prefix == normalized) {
            return Err(format!("duplicate mount prefix: {normalized}"));
        }
        self.entries.push(MountEntry {
            prefix: normalized,
            driver,
            capabilities,
            policy,
        });
        Ok(())
    }

    pub fn freeze(mut self) -> Arc<FrozenMountRegistry> {
        // Sort by prefix length descending so longest-prefix-match is a linear scan.
        self.entries.sort_by(|a, b| b.prefix.len().cmp(&a.prefix.len()));
        let child_mounts = compute_child_mounts(&self.entries);
        Arc::new(FrozenMountRegistry {
            entries: self.entries,
            child_mounts,
        })
    }
}

impl Default for MountRegistry {
    fn default() -> Self { Self::new() }
}

fn default_policy(caps: Capabilities) -> MountPolicy {
    if caps.writable { MountPolicy::READ_WRITE_NO_APPROVAL } else { MountPolicy::READ_ONLY }
}

pub struct FrozenMountRegistry {
    entries: Vec<MountEntry>,
    /// parent_path → list of (immediate_child_segment, child_driver_kind_string)
    child_mounts: HashMap<String, Vec<(String, String)>>,
}

impl FrozenMountRegistry {
    pub fn entries(&self) -> &[MountEntry] { &self.entries }

    pub fn child_mounts(&self) -> &HashMap<String, Vec<(String, String)>> { &self.child_mounts }

    /// Longest-prefix-match. Returns (matched entry, relative path within mount).
    pub fn match_path(&self, path: &str) -> Result<(&MountEntry, RelPath), FsError> {
        let normalized = normalize_path(path)?;
        for entry in &self.entries {
            if let Some(suffix) = strip_mount_prefix(&normalized, &entry.prefix) {
                let rel = RelPath::new(suffix)?;
                return Ok((entry, rel));
            }
        }
        Err(FsError::NotFound)
    }
}

fn normalize_prefix(raw: &str) -> Result<String, String> {
    if !raw.starts_with('/') {
        return Err(format!("mount prefix must start with /: {raw}"));
    }
    if raw.contains('\0') {
        return Err("mount prefix contains NUL byte".into());
    }
    if raw.split('/').any(|c| c == "..") {
        return Err("mount prefix contains .. component".into());
    }
    // Collapse runs of /, then strip trailing / (except for the root mount "/").
    let parts: Vec<&str> = raw.split('/').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return Ok("/".into());
    }
    Ok(format!("/{}", parts.join("/")))
}

fn normalize_path(raw: &str) -> Result<String, FsError> {
    if !raw.starts_with('/') {
        return Err(FsError::PermissionDenied { reason: format!("path must be absolute: {raw}") });
    }
    if raw.contains('\0') {
        return Err(FsError::PermissionDenied { reason: "path contains NUL byte".into() });
    }
    let parts: Vec<&str> = raw.split('/').filter(|p| !p.is_empty()).collect();
    for p in &parts {
        if *p == ".." {
            return Err(FsError::PermissionDenied { reason: "path contains .. component".into() });
        }
    }
    if parts.is_empty() { return Ok("/".into()); }
    Ok(format!("/{}", parts.join("/")))
}

/// Given normalized `path` and normalized mount `prefix`, return Some(rel) when
/// `path` is `prefix` or lives under it; None otherwise.
/// `rel` has no leading slash. Root mount ("/") matches everything.
fn strip_mount_prefix<'p>(path: &'p str, prefix: &str) -> Option<&'p str> {
    if prefix == "/" {
        // Special case: everything matches root; strip leading "/".
        return Some(path.trim_start_matches('/'));
    }
    if path == prefix {
        return Some("");
    }
    if let Some(rest) = path.strip_prefix(prefix) {
        if rest.starts_with('/') {
            return Some(&rest[1..]);
        }
    }
    None
}

fn driver_kind_string(handle: &DriverHandle) -> String {
    match handle {
        DriverHandle::Rust(d) => d.kind().to_string(),
        DriverHandle::Js { driver_id } => format!("js:{driver_id}"),
    }
}

fn compute_child_mounts(entries: &[MountEntry]) -> HashMap<String, Vec<(String, String)>> {
    let mut out: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for entry in entries {
        // Iterate ancestor paths of entry.prefix; for each strict ancestor,
        // record the immediate-child segment.
        let parts: Vec<&str> = entry.prefix.split('/').filter(|p| !p.is_empty()).collect();
        if parts.is_empty() {
            // Root mount has no strict ancestors.
            continue;
        }
        for depth in 0..parts.len() {
            let parent = if depth == 0 { "/".to_string() } else { format!("/{}", parts[..depth].join("/")) };
            let child_segment = parts[depth].to_string();
            let kind = driver_kind_string(&entry.driver);
            let bucket = out.entry(parent).or_default();
            if !bucket.iter().any(|(s, _)| s == &child_segment) {
                bucket.push((child_segment, kind));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_caps() -> Capabilities { Capabilities::READ_WRITE }

    #[test]
    fn rejects_bad_prefix() {
        let mut r = MountRegistry::new();
        assert!(r.register_js("no-leading-slash", "x", make_caps()).is_err());
        assert!(r.register_js("/../escape", "x", make_caps()).is_err());
        assert!(r.register_js("/has\0nul", "x", make_caps()).is_err());
    }

    #[test]
    fn normalizes_trailing_slashes_and_double_slashes() {
        let mut r = MountRegistry::new();
        r.register_js("/foo//bar/", "x", make_caps()).unwrap();
        let frozen = r.freeze();
        assert_eq!(frozen.entries()[0].prefix, "/foo/bar");
    }

    #[test]
    fn rejects_duplicate_prefix() {
        let mut r = MountRegistry::new();
        r.register_js("/foo", "x", make_caps()).unwrap();
        assert!(r.register_js("/foo", "y", make_caps()).is_err());
    }

    #[test]
    fn longest_prefix_match() {
        let mut r = MountRegistry::new();
        r.register_js("/", "root", make_caps()).unwrap();
        r.register_js("/home/user/.pi", "opfs", make_caps()).unwrap();
        let frozen = r.freeze();
        let (e, rel) = frozen.match_path("/home/user/.pi/sessions/a.jsonl").unwrap();
        assert_eq!(e.prefix, "/home/user/.pi");
        assert_eq!(rel.as_str(), "sessions/a.jsonl");
        let (e, rel) = frozen.match_path("/etc/passwd").unwrap();
        assert_eq!(e.prefix, "/");
        assert_eq!(rel.as_str(), "etc/passwd");
    }

    #[test]
    fn child_mounts_index_for_synthetic_parents() {
        let mut r = MountRegistry::new();
        r.register_js("/", "root", make_caps()).unwrap();
        r.register_js("/assets/pi-coding-agent", "x", make_caps()).unwrap();
        r.register_js("/home/user/.pi", "y", make_caps()).unwrap();
        let frozen = r.freeze();
        let cm = frozen.child_mounts();
        // /assets should have child "pi-coding-agent"
        assert!(cm.get("/assets").is_some());
        assert_eq!(cm.get("/assets").unwrap()[0].0, "pi-coding-agent");
        // /home/user should have child ".pi"
        assert!(cm.get("/home/user").is_some());
        assert_eq!(cm.get("/home/user").unwrap()[0].0, ".pi");
    }

    #[test]
    fn child_mounts_carry_driver_kind_for_layer_filtering() {
        // The layer-2 synthetic-parent overlay (src/agent/mount/layer-dispatcher.ts)
        // filters child mounts by their driver-kind string: bundled_resources is
        // shown to the agent, js:opfs is hidden. Pin the exact strings the JS
        // filter keys on, using the real drivers registered in lib.rs.
        let mut r = MountRegistry::new();
        r.register(
            "/assets/pi-coding-agent",
            Arc::new(crate::mount::BundledResourcesDriver::pi_coding_agent()),
        )
        .unwrap();
        r.register_js_with_policy(
            "/home/user/.pi",
            "opfs",
            Capabilities::READ_WRITE,
            crate::mount::MountPolicy::DENY,
        )
        .unwrap();
        let frozen = r.freeze();
        let root = frozen.child_mounts().get("/").unwrap();
        assert!(
            root.iter().any(|(seg, kind)| seg == "assets" && kind == "bundled_resources"),
            "docs mount must surface as ('assets', 'bundled_resources'); got {root:?}",
        );
        assert!(
            root.iter().any(|(seg, kind)| seg == "home" && kind == "js:opfs"),
            "opfs mount must surface as ('home', 'js:opfs') so layer-2 hides it; got {root:?}",
        );
    }

    #[test]
    fn match_path_rejects_dot_dot() {
        let mut r = MountRegistry::new();
        r.register_js("/", "root", make_caps()).unwrap();
        let frozen = r.freeze();
        assert!(frozen.match_path("/a/../b").is_err());
    }

    #[test]
    fn entry_carries_explicit_policy() {
        let mut r = MountRegistry::new();
        r.register_js_with_policy("/home/user/.pi/resources", "opfs-resources",
            Capabilities::READ_WRITE, MountPolicy::READ_WRITE_APPROVAL).unwrap();
        let frozen = r.freeze();
        let (e, _) = frozen.match_path("/home/user/.pi/resources/extensions/x.js").unwrap();
        assert!(e.policy.layer2_write && e.policy.requires_write_approval);
    }

    #[test]
    fn default_policy_derived_from_capabilities() {
        let mut r = MountRegistry::new();
        r.register_js("/ro", "x", Capabilities::READ_ONLY).unwrap();
        let frozen = r.freeze();
        let (e, _) = frozen.match_path("/ro/a").unwrap();
        assert!(e.policy.layer2_read && !e.policy.layer2_write);
    }
}
