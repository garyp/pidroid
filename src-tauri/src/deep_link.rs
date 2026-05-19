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
    // `on_open_url` fires for BOTH:
    //   - deep links delivered while the app is running (onNewIntent on Android)
    //   - deep links that cold-started the app (the initial intent)
    //
    // Earlier versions of this code also called `app.deep_link().get_current()`
    // for the cold-start case. On Android, calling that at setup time causes a
    // panic inside `Java_app_pidroid_Rust_onActivityCreate` (the plugin's
    // internal state isn't ready yet). Don't reintroduce that call — the
    // on_open_url callback covers cold start too.
    // Rust-side logging on Android Tauri doesn't reliably reach logcat
    // without a log backend (tauri-plugin-log etc.). We don't want that
    // dependency just for one event. The JS-side `subscribeDeepLink`
    // handler does its own console.log which surfaces as Tauri/Console.
    let handle = app.handle().clone();
    app.deep_link().on_open_url(move |event| {
        for url in event.urls() {
            let _ = handle.emit("pidroid://deep-link", url.to_string());
        }
    });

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
