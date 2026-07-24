// Persistent, Rust-owned extension pin ledger. Records (content-hash,
// capabilities) per extension name; the loader refuses any bundle that is
// unpinned or whose bytes don't match its pin. Lives at
// {app_data_dir}/.extension-pins.json — outside the agent-reachable workspace
// sandbox (sibling to .vault-salt), so a prompt-injected agent cannot forge it.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct ExtensionPin {
    pub hash: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default, rename = "approvedAt")]
    pub approved_at_ms: i64,
}

#[derive(Serialize, Deserialize)]
struct LedgerFile {
    /// Schema-version stamp written to the ledger file (always `1` today).
    /// Not yet read back — it exists as a forward-compat marker so a future
    /// format change can migrate old ledgers instead of silently mis-parsing.
    version: u32,
    pins: HashMap<String, ExtensionPin>,
}

#[derive(Serialize)]
pub struct PinCheckResult {
    pub approved: bool,
    pub capabilities: Vec<String>,
}

pub struct ExtensionPinStore {
    inner: Mutex<HashMap<String, ExtensionPin>>,
    path: PathBuf,
}

impl ExtensionPinStore {
    pub fn load(path: PathBuf) -> Self {
        let pins = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<LedgerFile>(&text) {
                Ok(f) => f.pins,
                Err(e) => {
                    eprintln!("[pidroid] extension pin ledger parse error ({e}); starting empty");
                    HashMap::new()
                }
            },
            Err(_) => HashMap::new(), // missing file = empty ledger
        };
        Self { inner: Mutex::new(pins), path }
    }

    pub fn pin(&self, name: &str, hash: String, capabilities: Vec<String>, approved_at_ms: i64) -> Result<(), String> {
        {
            let mut map = self.inner.lock().map_err(|e| e.to_string())?;
            map.insert(name.to_string(), ExtensionPin { hash, capabilities, approved_at_ms });
        }
        self.persist()
    }

    pub fn check(&self, name: &str, hash: &str) -> PinCheckResult {
        let map = match self.inner.lock() { Ok(m) => m, Err(_) => return PinCheckResult { approved: false, capabilities: vec![] } };
        match map.get(name) {
            Some(pin) if pin.hash == hash => PinCheckResult { approved: true, capabilities: pin.capabilities.clone() },
            _ => PinCheckResult { approved: false, capabilities: vec![] },
        }
    }

    fn persist(&self) -> Result<(), String> {
        let map = self.inner.lock().map_err(|e| e.to_string())?;
        let file = LedgerFile { version: 1, pins: map.clone() };
        let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&self.path, text).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }
}

#[tauri::command]
pub fn pin_extension(
    store: tauri::State<ExtensionPinStore>,
    name: String,
    hash: String,
    capabilities: Vec<String>,
    approved_at_ms: i64,
) -> Result<(), String> {
    store.pin(&name, hash, capabilities, approved_at_ms)
}

#[tauri::command]
pub fn check_extension_pin(
    store: tauri::State<ExtensionPinStore>,
    name: String,
    hash: String,
) -> PinCheckResult {
    store.check(&name, &hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_then_check_matches_and_mismatches() {
        let dir = std::env::temp_dir().join("pidroid-pin-test-1");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = ExtensionPinStore::load(dir.join(".extension-pins.json"));
        store.pin("memory", "abc123".into(), vec![], 100).unwrap();
        assert!(store.check("memory", "abc123").approved);
        assert!(!store.check("memory", "DIFFERENT").approved); // tampered
        assert!(!store.check("unknown", "abc123").approved);    // unpinned
    }

    #[test]
    fn pin_persists_across_reload() {
        let dir = std::env::temp_dir().join("pidroid-pin-test-2");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".extension-pins.json");
        { let s = ExtensionPinStore::load(path.clone()); s.pin("memory", "h".into(), vec!["network".into()], 7).unwrap(); }
        let reloaded = ExtensionPinStore::load(path);          // simulates app restart
        let r = reloaded.check("memory", "h");
        assert!(r.approved);
        assert_eq!(r.capabilities, vec!["network".to_string()]); // capabilities survive
    }

    #[test]
    fn pin_upsert_replaces_prior_version() {
        let dir = std::env::temp_dir().join("pidroid-pin-test-3");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let s = ExtensionPinStore::load(dir.join(".extension-pins.json"));
        s.pin("memory", "v1".into(), vec![], 1).unwrap();
        s.pin("memory", "v2".into(), vec![], 2).unwrap();      // re-approve new version
        assert!(!s.check("memory", "v1").approved);            // old hash no longer valid
        assert!(s.check("memory", "v2").approved);
    }
}
