// src-tauri/src/mount/snapshot.rs
//
// Wire format for the mount table snapshot sent to the worker.

use std::collections::HashMap;
use std::sync::Arc;

use serde::Serialize;
use tauri::State;

use crate::mount::{Capabilities, DriverHandle, FrozenMountRegistry};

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
}

#[tauri::command]
pub fn list_mounts(registry: State<Arc<FrozenMountRegistry>>) -> MountSnapshot {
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
            }
        })
        .collect();
    MountSnapshot {
        version: 1,
        entries,
        child_mounts: registry.child_mounts().clone(),
    }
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
        let snap = MountSnapshot {
            version: 1,
            entries: frozen.entries().iter().map(|e| {
                let (kind, jsid) = match &e.driver {
                    DriverHandle::Rust(d) => (d.kind().to_string(), None),
                    DriverHandle::Js { driver_id } => ("js".to_string(), Some(driver_id.clone())),
                };
                MountSnapshotEntry { prefix: e.prefix.clone(), driver_kind: kind, js_driver_id: jsid, capabilities: e.capabilities }
            }).collect(),
            child_mounts: frozen.child_mounts().clone(),
        };
        assert_eq!(snap.entries.len(), 2);
        assert!(snap.child_mounts.contains_key("/assets"));
    }
}
