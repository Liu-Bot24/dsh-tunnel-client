use std::path::PathBuf;
use tauri::{AppHandle, Manager};
pub fn resolve(app: &AppHandle) -> tauri::Result<PathBuf> {
    if cfg!(debug_assertions) {
        Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources"))
    } else {
        app.path().resource_dir()
    }
}
