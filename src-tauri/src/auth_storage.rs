// TODO: Replace stub with tauri-plugin-store impl (Task 2).
#[tauri::command]
pub fn auth_get_credential(_provider: String) -> Result<Option<String>, String> {
    Ok(None)
}
#[tauri::command]
pub fn auth_set_credential(_provider: String, _key: String) -> Result<(), String> {
    Ok(())
}
#[tauri::command]
pub fn auth_list_providers() -> Result<Vec<String>, String> {
    Ok(vec![])
}
