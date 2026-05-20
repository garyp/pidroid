use tauri::{
    plugin::{Builder, TauriPlugin},
    Runtime,
};

/// Initialise the plugin.
///
/// This plugin ships no JS-callable commands — its purpose is to bundle the
/// custom PiDroid Android Kotlin classes (MainActivity, AgentService,
/// MainWebViewHolder) and the associated manifest fragment (permissions +
/// AgentService declaration) via Tauri's standard plugin Android-path mechanism.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("pidroid-android").build()
}
