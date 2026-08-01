mod approval_policy;
mod binary_envelope;
mod deep_link;
mod extension_pins;
mod exports;
mod external_url;
mod fs_bridge;
#[cfg(target_os = "android")]
mod jni_util;
mod llm_request;
mod model_catalog;
mod mount;
mod net_fetch;
mod oauth_window;
mod platform_info;
mod service_ipc;
mod service_lifecycle;
mod share;

use approval_policy::ApprovalStore;
use std::path::PathBuf;
use tauri::Manager;

/// Resolve the per-install salt path before `tauri::Builder::default()` so the
/// Stronghold plugin can be registered with a real, existing file. Tauri's
/// own `app_data_dir()` isn't available pre-builder, so we resolve manually:
/// - Android: use the app's private data dir `/data/data/<pkg>/files` (the
///   `directories` crate returns None on Android, so we hardcode the layout).
/// - Everywhere else: use the `directories` crate's `data_local_dir()` which
///   matches Tauri's `app_data_dir()` for XDG/macOS/Windows.
///
/// Creates the salt with 32 random bytes if missing (mode 0600 on Unix).
fn ensure_vault_salt_path() -> PathBuf {
    use rand::RngCore;
    let data_dir: PathBuf = if cfg!(target_os = "android") {
        // Identifier from tauri.conf.json's `identifier` field.
        PathBuf::from("/data/data/app.pidroid/files")
    } else {
        let proj = directories::ProjectDirs::from("app", "pidroid", "pidroid")
            .expect("could not resolve project directories");
        proj.data_local_dir().to_path_buf()
    };
    std::fs::create_dir_all(&data_dir).expect("create app data dir");
    let salt_path = data_dir.join(".vault-salt");
    if !salt_path.exists() {
        let mut salt = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut salt);
        std::fs::write(&salt_path, salt).expect("write salt file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o600);
            let _ = std::fs::set_permissions(&salt_path, perms);
        }
    }
    salt_path
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let approvals = ApprovalStore::new();
    // Pre-grant the write_export scope for all exports/* paths so that
    // user-initiated session exports do not trigger an approval dialog.
    approvals.auto_grant("write_export", "exports");
    let salt_path = ensure_vault_salt_path();

    tauri::Builder::default()
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_stronghold::Builder::with_argon2(&salt_path).build())
        .plugin(tauri_plugin_file_downloader::init())
        .plugin(tauri_plugin_local_llm::init())
        .manage(approvals)
        .manage(llm_request::ActiveProvider::default())
        .manage(net_fetch::StreamRegistry::default())
        // Shared HTTP client for the static-allowlist command family
        // (llm_request, oauth_token_exchange/refresh, model_catalog_fetch) —
        // plain connection-pool/TLS config, no policy. `net_fetch` builds its
        // own client per request instead: its manual-redirect-with-reapproval
        // loop needs `redirect::Policy::none()`, which is itself
        // security-relevant and must not leak into the other commands.
        .manage(reqwest::Client::new())
        .invoke_handler(tauri::generate_handler![
            // fs_bridge
            fs_bridge::fs_read_bytes,
            fs_bridge::fs_write_bytes,
            fs_bridge::fs_mkdir,
            fs_bridge::fs_readdir,
            fs_bridge::fs_stat,
            fs_bridge::fs_remove,
            fs_bridge::fs_exists,
            fs_bridge::fs_realpath,
            fs_bridge::fs_copy_in,
            fs_bridge::read_resource,
            // approval_policy
            approval_policy::approval_request,
            approval_policy::approval_grant,
            approval_policy::approval_revoke,
            approval_policy::approval_enforce,
            // extension_pins
            extension_pins::pin_extension,
            extension_pins::check_extension_pin,
            // platform_info
            platform_info::platform_info,
            // llm_request
            llm_request::llm_request,
            llm_request::llm_set_active_provider,
            // model_catalog
            model_catalog::model_catalog_fetch,
            // net_fetch streaming — javascript tool network access (per-origin
            // approval), pull-based read-ahead
            net_fetch::net_fetch_open,
            net_fetch::net_fetch_read,
            net_fetch::net_fetch_abort,
            // deep_link
            deep_link::get_current_deep_link,
            // external_url
            external_url::open_url,
            // oauth_window
            oauth_window::oauth_open_url,
            oauth_window::oauth_token_exchange,
            oauth_window::oauth_token_refresh,
            // service_lifecycle (Phase 6 Task 5d / 5e)
            service_lifecycle::get_agent_service_status,
            service_lifecycle::start_agent_service,
            service_lifecycle::stop_agent_service,
            service_lifecycle::open_overlay_settings,
            service_lifecycle::agent_send,
            service_lifecycle::agent_recv,
            service_lifecycle::update_agent_notification,
            // exports + share — session export written to the cache dir and
            // handed to the native Android share sheet from there
            exports::export_write,
            share::share_file,
            // mount
            mount::snapshot::list_mounts,
        ])
        .setup(|app| {
            deep_link::setup_deep_link_handler(app)?;
            // Store the per-launch invoke key so AgentService can retrieve it
            // via the `Java_app_pidroid_AgentService_getServiceInvokeKey` JNI
            // function and inject it into the service WebView's JS context.
            // Also used in every synthesised `InvokeRequest` for direct dispatch.
            //
            // The key is set once here; subsequent calls to OnceLock::set are
            // no-ops (key never changes within a single app lifetime).
            let _ = service_ipc::SERVICE_INVOKE_KEY.set(app.invoke_key().to_owned());

            // Store the AppHandle for the direct-Rust-dispatch path (5c revised).
            // `SERVICE_APP_HANDLE` is used by `Java_app_pidroid_AgentService_serviceInvoke`
            // to look up the "main" Wry WebView and call `on_message` — bypassing the
            // main Activity WebView JS proxy and surviving main Activity destruction.
            #[cfg(target_os = "android")]
            {
                let _ = service_ipc::SERVICE_APP_HANDLE.set(app.handle().clone());
            }

            // Build the mount registry. Plan A registers only the root sandbox mount.
            // Plan B adds /home/user/.pi (OpfsDriver), etc.
            let mut registry = crate::mount::MountRegistry::new();
            let app_handle = app.handle();
            registry.register("/", std::sync::Arc::new(crate::mount::SandboxDriver::new(app_handle)))
                .map_err(|e| Box::<dyn std::error::Error>::from(e))?;
            registry.register(
                "/assets/pi-coding-agent",
                std::sync::Arc::new(crate::mount::BundledResourcesDriver::pi_coding_agent()),
            ).map_err(|e| Box::<dyn std::error::Error>::from(e))?;
            // Plan B Task 3.2: layer-1 OPFS mount.  The actual driver lives
            // in JS (`src/agent/fs-drivers/opfs.ts`); Rust only records the
            // mapping so the snapshot tells the worker where to dispatch.
            use crate::mount::MountPolicy;
            registry.register_js_with_policy("/home/user/.pi", "opfs",
                crate::mount::Capabilities::READ_WRITE, MountPolicy::DENY)
                .map_err(|e| Box::<dyn std::error::Error>::from(e))?;
            registry.register_js_with_policy("/home/user/.pi/resources", "opfs-resources",
                crate::mount::Capabilities::READ_WRITE, MountPolicy::READ_WRITE_APPROVAL)
                .map_err(|e| Box::<dyn std::error::Error>::from(e))?;
            registry.register_js_with_policy("/home/user/.pi/settings", "opfs-settings",
                crate::mount::Capabilities::READ_WRITE, MountPolicy::READ_WRITE_APPROVAL)
                .map_err(|e| Box::<dyn std::error::Error>::from(e))?;
            registry.register_js_with_policy("/home/user/.pi/models.json", "opfs-models",
                crate::mount::Capabilities::READ_WRITE, MountPolicy::READ_ONLY)
                .map_err(|e| Box::<dyn std::error::Error>::from(e))?;
            registry.register_js_with_policy("/home/user/.pi/agent/sessions", "opfs-sessions",
                crate::mount::Capabilities::READ_WRITE, MountPolicy::DENY)
                .map_err(|e| Box::<dyn std::error::Error>::from(e))?;
            registry.register_js_with_policy("/home/user/.pi/extensions", "opfs-ledger",
                crate::mount::Capabilities::READ_WRITE, MountPolicy::DENY)
                .map_err(|e| Box::<dyn std::error::Error>::from(e))?;
            let frozen = registry.freeze();
            app.manage(frozen);

            let pin_path = app
                .path()
                .app_data_dir()
                .map_err(|e| Box::<dyn std::error::Error>::from(e.to_string()))?
                .join(".extension-pins.json");
            app.manage(crate::extension_pins::ExtensionPinStore::load(pin_path));

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
