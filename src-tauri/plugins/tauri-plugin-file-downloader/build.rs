const COMMANDS: &[&str] = &[
    "start_download", "watch_download", "list_downloads", "cancel_download",
    "remove_download", "sha256", "get_downloads_root",
];
fn main() {
    tauri_plugin::Builder::new(COMMANDS).android_path("android").build();
}
