// TODO: Replace tauri-plugin-store with Tauri Stronghold (Phase 3) for encrypted at-rest storage.
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

const STORE_PATH: &str = "credentials.json";

#[tauri::command]
pub fn auth_get_credential(app: AppHandle, provider: String) -> Result<Option<String>, String> {
    let store = app.store(STORE_PATH).map_err(|e| e.to_string())?;
    let val = store.get(&provider);
    match val {
        Some(serde_json::Value::String(s)) => Ok(Some(s)),
        Some(other) => Err(format!("stored value for provider '{provider}' is not a string: {other}")),
        None => Ok(None),
    }
}

#[tauri::command]
pub fn auth_set_credential(app: AppHandle, provider: String, key: String) -> Result<(), String> {
    let store = app.store(STORE_PATH).map_err(|e| e.to_string())?;
    store.set(provider, serde_json::Value::String(key));
    store.save().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn auth_list_providers(app: AppHandle) -> Result<Vec<String>, String> {
    let store = app.store(STORE_PATH).map_err(|e| e.to_string())?;
    Ok(store.keys())
}
