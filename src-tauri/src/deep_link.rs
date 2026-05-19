/// Deep-link handling for the `pidroid://` custom URL scheme.
///
/// On Android, the OS delivers incoming VIEW intents (deep links) to the
/// activity that registered the `pidroid` scheme in AndroidManifest.xml.
/// `tauri-plugin-deep-link` captures those intents and emits a Tauri event
/// so the JS side can subscribe and act (e.g. complete OAuth flows).
///
/// Event name: `pidroid://deep-link`
/// Payload:    `string` — the URI that triggered the deep link.
use tauri::{App, Emitter};
use tauri_plugin_deep_link::DeepLinkExt;

/// Register the deep-link event handler on app setup.
///
/// Listens for incoming `pidroid://` URIs and re-emits them as a named
/// Tauri event (`pidroid://deep-link`) with the raw URI string as payload.
/// The JS side subscribes via `@tauri-apps/api/event` `listen()`.
pub fn setup_deep_link_handler(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    app.deep_link().on_open_url(move |event| {
        for url in event.urls() {
            let uri = url.to_string();
            eprintln!("[pidroid] deep link received: {uri}");
            if let Err(e) = handle.emit("pidroid://deep-link", uri.clone()) {
                eprintln!("[pidroid] failed to emit deep-link event for {uri}: {e}");
            }
        }
    });

    // Check for a deep link that was delivered on cold start (the app was
    // launched *by* a deep-link rather than receiving one while running).
    let handle2 = app.handle().clone();
    if let Ok(Some(urls)) = app.deep_link().get_current() {
        for url in urls {
            let uri = url.to_string();
            eprintln!("[pidroid] deep link on cold start: {uri}");
            if let Err(e) = handle2.emit("pidroid://deep-link", uri.clone()) {
                eprintln!("[pidroid] failed to emit cold-start deep-link event for {uri}: {e}");
            }
        }
    }

    Ok(())
}

/// Return the URI(s) that cold-started the app, if any.
///
/// Useful for the JS side to call once at startup to handle deep links that
/// launched the app (rather than deep links that arrived while it was running).
#[tauri::command]
pub fn get_current_deep_link(app: tauri::AppHandle) -> Result<Option<Vec<String>>, String> {
    app.deep_link()
        .get_current()
        .map(|opt| opt.map(|urls| urls.iter().map(|u| u.to_string()).collect()))
        .map_err(|e| format!("deep-link get_current failed: {e}"))
}
