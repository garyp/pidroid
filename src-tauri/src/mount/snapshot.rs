// src-tauri/src/mount/snapshot.rs
//
// Wire format for the mount table snapshot sent to the worker.

use std::collections::HashMap;
use std::sync::Arc;

use serde::Serialize;
use tauri::State;

use crate::mount::{Capabilities, DriverHandle, FrozenMountRegistry, MountPolicy};

#[derive(Serialize)]
pub struct MountSnapshot {
    pub version: u32,
    pub entries: Vec<MountSnapshotEntry>,
    /// parent_path → list of (immediate_child_segment, child_driver_kind_string).
    /// Worker uses this to render synthetic parent directories, filtered by
    /// each layer's dispatch policy.
    pub child_mounts: HashMap<String, Vec<(String, String)>>,
}

#[derive(Serialize)]
pub struct MountSnapshotEntry {
    pub prefix: String,
    /// "sandbox" | "bundled_resources" | "js" (with js_driver_id populated for "js")
    pub driver_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub js_driver_id: Option<String>,
    pub capabilities: Capabilities,
    pub policy: MountPolicy,
}

pub(crate) fn build_snapshot(registry: &FrozenMountRegistry) -> MountSnapshot {
    let entries: Vec<MountSnapshotEntry> = registry
        .entries()
        .iter()
        .map(|e| {
            let (driver_kind, js_driver_id) = match &e.driver {
                DriverHandle::Rust(d) => (d.kind().to_string(), None),
                DriverHandle::Js { driver_id } => ("js".to_string(), Some(driver_id.clone())),
            };
            MountSnapshotEntry {
                prefix: e.prefix.clone(),
                driver_kind,
                js_driver_id,
                capabilities: e.capabilities,
                policy: e.policy,
            }
        })
        .collect();
    MountSnapshot {
        version: 1,
        entries,
        child_mounts: registry.child_mounts().clone(),
    }
}

#[tauri::command]
pub fn list_mounts(registry: State<Arc<FrozenMountRegistry>>) -> MountSnapshot {
    build_snapshot(&registry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mount::{Capabilities, MountRegistry};
    use std::sync::Arc;

    #[test]
    fn snapshot_includes_all_entries_and_child_mounts() {
        let mut r = MountRegistry::new();
        r.register_js("/", "root", Capabilities::READ_WRITE).unwrap();
        r.register_js("/assets/pi-coding-agent", "bundled", Capabilities::READ_ONLY).unwrap();
        let frozen: Arc<FrozenMountRegistry> = r.freeze();
        let snap = build_snapshot(&frozen);
        assert_eq!(snap.entries.len(), 2);
        assert!(snap.child_mounts.contains_key("/assets"));
    }

    #[test]
    fn snapshot_carries_policy() {
        let mut r = MountRegistry::new();
        r.register_js_with_policy("/home/user/.pi/agent/sessions", "opfs-sessions",
            Capabilities::READ_WRITE, MountPolicy::DENY).unwrap();
        let frozen: Arc<FrozenMountRegistry> = r.freeze();
        let snap = build_snapshot(&frozen);
        let e = snap.entries.iter().find(|e| e.prefix == "/home/user/.pi/agent/sessions").unwrap();
        assert!(!e.policy.layer2_read && !e.policy.layer2_write);
    }
}
