/// Deep-link handling for the `pidroid://` custom URL scheme.
///
/// ## Platform split
///
/// **Android:** deep links are delivered by `MainActivity.kt` (Kotlin side) via
/// `window.dispatchEvent(new CustomEvent('pidroid-deep-link', ...))`, bypassing
/// `tauri-plugin-deep-link` and tao's JNI `handle_intent` path entirely.
///
/// tao 0.35.2 panics with `NullPtr("get_object_class")` in
/// `ndk_glue.rs:511` whenever `android.intent.action.VIEW` arrives — whether the
/// app is already running or cold-starting. This is tracked upstream as
/// tauri-apps/tao#1217 and is unfixed in any released tao version as of 2026-05-19.
///
/// The Kotlin workaround intercepts VIEW intents in `onCreate` / `onNewIntent`,
/// preventing them from reaching tao's JNI path, and delivers them to the
/// WebView via JavaScript. See `src-tauri/android/app/.../MainActivity.kt`.
///
/// **Non-Android (desktop):** `tauri-plugin-deep-link`'s `on_open_url` is
/// registered normally and emits a `pidroid://deep-link` Tauri event.
///
/// ## AndroidManifest note
///
/// The `<intent-filter>` for `pidroid://` is still declared in
/// `AndroidManifest.xml` — it is required for Android to route incoming VIEW
/// intents to our activity. The plugin registers this via its `tauri.conf.json`
/// `mobile` config. We keep `tauri-plugin-deep-link` as a Cargo dep for that
/// reason even though its Rust callback is not used on Android.
#[cfg(not(target_os = "android"))]
use tauri::Emitter;
use tauri::App;
#[cfg(not(target_os = "android"))]
use tauri_plugin_deep_link::DeepLinkExt;

/// Register the deep-link event handler on app setup.
///
/// On Android this is a no-op — the Kotlin `MainActivity` handles delivery.
/// On all other platforms the `tauri-plugin-deep-link` callback is registered
/// and emits `pidroid://deep-link` Tauri events to the JS side.
pub fn setup_deep_link_handler(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(not(target_os = "android"))]
    {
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
    }

    // On Android: do nothing here. The Kotlin MainActivity intercepts VIEW
    // intents and dispatches them to the WebView as CustomEvents, completely
    // bypassing tao's panicking JNI path.
    #[cfg(target_os = "android")]
    let _ = app; // suppress unused warning

    Ok(())
}

/// Return the URI(s) that cold-started the app, if any.
///
/// On Android this always returns `Ok(None)` — cold-start URIs are delivered
/// via the Kotlin bridge's `notifyReady()` / CustomEvent mechanism instead.
/// On desktop this delegates to `tauri-plugin-deep-link`.
#[tauri::command]
pub fn get_current_deep_link(app: tauri::AppHandle) -> Result<Option<Vec<String>>, String> {
    #[cfg(not(target_os = "android"))]
    {
        app.deep_link()
            .get_current()
            .map(|opt| opt.map(|urls| urls.iter().map(|u| u.to_string()).collect()))
            .map_err(|e| format!("deep-link get_current failed: {e}"))
    }

    #[cfg(target_os = "android")]
    {
        let _ = app;
        // Cold-start URIs are replayed via the Kotlin bridge CustomEvent path.
        Ok(None)
    }
}
