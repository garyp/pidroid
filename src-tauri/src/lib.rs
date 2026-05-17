mod approval_policy;
mod auth_storage;
mod fs_bridge;

use approval_policy::ApprovalStore;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let approvals = ApprovalStore::new();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .plugin(tauri_plugin_http::init())
        .manage(approvals)
        .invoke_handler(tauri::generate_handler![
            fs_bridge::fs_read_file,
            fs_bridge::fs_write_file,
            fs_bridge::fs_mkdir,
            fs_bridge::fs_readdir,
            fs_bridge::fs_stat,
            fs_bridge::fs_remove,
            fs_bridge::fs_exists,
            fs_bridge::fs_realpath,
            auth_storage::auth_get_credential,
            auth_storage::auth_set_credential,
            auth_storage::auth_list_providers,
            approval_policy::approval_request,
            approval_policy::approval_grant,
            approval_policy::approval_revoke,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
