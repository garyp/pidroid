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

    fn register_inner(&mut self, prefix: &str, driver: DriverHandle, capabilities: Capabilities, mut policy: MountPolicy) -> Result<(), String> {
        let normalized = normalize_prefix(prefix)?;
        if self.entries.iter().any(|e| e.prefix == normalized) {
            return Err(format!("duplicate mount prefix: {normalized}"));
        }
        // Layer 1 (pi-coding-agent's trusted internal sync I/O) serves exactly
        // the JS/OPFS mounts and cannot serve Rust-backed mounts (no sync path).
        // Record that as per-mount policy so node-fs.ts reads it from the mount
        // table rather than hardcoding a driver-kind allowlist. This is a
        // dispatch capability, not agent-facing access control.
        let js = matches!(driver, DriverHandle::Js { .. });
        policy.layer1_read = js;
        policy.layer1_write = js;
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
        let readable_child_dirs = compute_readable_child_dirs(&self.entries);
        Arc::new(FrozenMountRegistry {
            entries: self.entries,
            child_mounts,
            readable_child_dirs,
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
    /// parent_path → immediate-child directory segments that lead to a
    /// layer-2-readable mount without crossing a denied mount. This is the
    /// synthetic-parent overlay the fs_bridge read commands union in so the
    /// agent's tools (and the js tool) can discover mounts like
    /// `/assets/pi-coding-agent` by listing. See fs_bridge.rs.
    readable_child_dirs: HashMap<String, Vec<String>>,
}

impl FrozenMountRegistry {
    pub fn entries(&self) -> &[MountEntry] { &self.entries }

    pub fn child_mounts(&self) -> &HashMap<String, Vec<(String, String)>> { &self.child_mounts }

    /// Synthetic child-directory names to overlay when listing `path`: child
    /// mounts the agent may read (`layer2_read`) and can reach by walking
    /// (no denied mount in between). Empty when `path` is not such a parent or
    /// is not a normalizable path.
    pub fn synthetic_child_dirs(&self, path: &str) -> Vec<String> {
        match normalize_path(path) {
            Ok(p) => self.readable_child_dirs.get(&p).cloned().unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    }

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

/// Build the synthetic-parent overlay index used by the fs_bridge read
/// commands. For each layer-2-readable mount, register its ancestor directory
/// segments so a caller listing an ancestor sees the path toward the mount —
/// but only when the descent from that ancestor into the mount does not cross a
/// **denied** (`!layer2_read`) mount. That gate keeps a readable mount buried
/// under a denied base (e.g. `resources` under a DENY `/home/user/.pi`) from
/// being advertised at a level from which it can't actually be walked, and
/// keeps deny-list mounts (sessions, ledger) invisible. Filtering is by
/// **per-mount policy**, not driver kind (design § 6 "Per-mount policies, not
/// per-kind").
fn compute_readable_child_dirs(entries: &[MountEntry]) -> HashMap<String, Vec<String>> {
    let readable_by_prefix: HashMap<&str, bool> = entries
        .iter()
        .map(|e| (e.prefix.as_str(), e.policy.layer2_read))
        .collect();
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for m in entries {
        if !m.policy.layer2_read {
            continue;
        }
        let parts: Vec<&str> = m.prefix.split('/').filter(|p| !p.is_empty()).collect();
        // Root mount ("/") has no ancestors to surface.
        for depth in 0..parts.len() {
            // Descent from the depth-th ancestor into `m` passes through the
            // prefixes at (depth+1)..=len-1 (len is `m` itself, readable by the
            // outer guard). If any of those is a registered denied mount, this
            // ancestor cannot list its way to `m`, so do not advertise here.
            let blocked = ((depth + 1)..parts.len()).any(|q_depth| {
                let q = format!("/{}", parts[..q_depth].join("/"));
                matches!(readable_by_prefix.get(q.as_str()), Some(false))
            });
            if blocked {
                continue;
            }
            let parent = if depth == 0 {
                "/".to_string()
            } else {
                format!("/{}", parts[..depth].join("/"))
            };
            let child_seg = parts[depth].to_string();
            let bucket = out.entry(parent).or_default();
            if !bucket.contains(&child_seg) {
                bucket.push(child_seg);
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

    /// Mirrors the production mount table (lib.rs): a read-only bundled-docs
    /// mount, plus the sensitivity-split OPFS mounts under a DENY /home/user/.pi
    /// base (some readable, some denied). Exercises the readable-child-dirs
    /// overlay that fs_bridge unions into readdir/stat/exists.
    fn production_like_registry() -> Arc<FrozenMountRegistry> {
        let mut r = MountRegistry::new();
        r.register_js_with_policy("/", "sandbox", Capabilities::READ_WRITE, MountPolicy::READ_WRITE_NO_APPROVAL).unwrap();
        r.register_js_with_policy("/assets/pi-coding-agent", "bundled_resources", Capabilities::READ_ONLY, MountPolicy::READ_ONLY).unwrap();
        r.register_js_with_policy("/home/user/.pi", "opfs", Capabilities::READ_WRITE, MountPolicy::DENY).unwrap();
        r.register_js_with_policy("/home/user/.pi/resources", "opfs-resources", Capabilities::READ_WRITE, MountPolicy::READ_WRITE_APPROVAL).unwrap();
        r.register_js_with_policy("/home/user/.pi/settings", "opfs-settings", Capabilities::READ_WRITE, MountPolicy::READ_WRITE_APPROVAL).unwrap();
        r.register_js_with_policy("/home/user/.pi/agent/sessions", "opfs-sessions", Capabilities::READ_WRITE, MountPolicy::DENY).unwrap();
        r.freeze()
    }

    #[test]
    fn registration_sets_layer1_policy_from_driver() {
        // Layer 1 (trusted internal sync I/O) serves the JS/OPFS mounts and not
        // the Rust-backed ones, recorded as per-mount policy at registration.
        let mut r = MountRegistry::new();
        r.register(
            "/assets/pi-coding-agent",
            Arc::new(crate::mount::BundledResourcesDriver::pi_coding_agent()),
        )
        .unwrap();
        r.register_js_with_policy("/home/user/.pi", "opfs", Capabilities::READ_WRITE, MountPolicy::DENY).unwrap();
        let frozen = r.freeze();
        let (rust_mount, _) = frozen.match_path("/assets/pi-coding-agent/README.md").unwrap();
        let (js_mount, _) = frozen.match_path("/home/user/.pi/x").unwrap();
        // Rust-backed mount: layer 1 cannot serve it.
        assert!(!rust_mount.policy.layer1_read && !rust_mount.policy.layer1_write);
        // JS/OPFS mount: layer 1 serves it even though layer 2 is DENY — layer 1
        // access is independent of the agent-facing layer-2 policy.
        assert!(js_mount.policy.layer1_read && js_mount.policy.layer1_write);
        assert!(!js_mount.policy.layer2_read && !js_mount.policy.layer2_write);
    }

    #[test]
    fn readable_child_dirs_surfaces_bundled_docs_at_root() {
        let frozen = production_like_registry();
        assert_eq!(frozen.synthetic_child_dirs("/"), vec!["assets".to_string()]);
        assert_eq!(frozen.synthetic_child_dirs("/assets"), vec!["pi-coding-agent".to_string()]);
    }

    #[test]
    fn readable_child_dirs_does_not_surface_readable_mounts_behind_a_denied_base() {
        // `resources`/`settings` are layer2-readable, but they live under the DENY
        // /home/user/.pi base which blocks listing — so they must not be advertised
        // at "/" or "/home"/"/home/user" (which would be a dead-end walk), and the
        // DENY base itself must never appear.
        let frozen = production_like_registry();
        assert!(frozen.synthetic_child_dirs("/").iter().all(|s| s != "home"));
        assert!(frozen.synthetic_child_dirs("/home").is_empty());
        assert!(frozen.synthetic_child_dirs("/home/user").is_empty());
    }

    #[test]
    fn readable_child_dirs_omits_denied_sibling_mounts() {
        // Directly under the (unreachable) .pi base, only readable sub-mounts are
        // listed; conversation history (DENY) is not — filtered by layer2_read.
        let frozen = production_like_registry();
        let mut under_pi = frozen.synthetic_child_dirs("/home/user/.pi");
        under_pi.sort();
        assert_eq!(under_pi, vec!["resources".to_string(), "settings".to_string()]);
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
