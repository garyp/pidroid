use serde::Serialize;
use tauri::{AppHandle, Manager};

#[derive(Serialize, Debug)]
pub struct PlatformInfo {
    pub os: String,
    pub version: String,
    pub app_data_dir: String,
}

#[tauri::command]
pub fn platform_info(app: AppHandle) -> Result<PlatformInfo, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?;
    Ok(PlatformInfo {
        os: std::env::consts::OS.to_string(),
        version: app.package_info().version.to_string(),
        app_data_dir: dir.to_string_lossy().into_owned(),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn os_string_is_one_of_known() {
        let os = std::env::consts::OS;
        assert!(["linux", "macos", "windows", "android", "ios"].contains(&os));
    }
}
