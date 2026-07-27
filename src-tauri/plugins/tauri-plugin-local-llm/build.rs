const COMMANDS: &[&str] = &[
    "load_model", "generate", "cancel_generation", "unload_model", "status", "get_device_soc",
];
fn main() {
    tauri_plugin::Builder::new(COMMANDS).android_path("android").build();
}
