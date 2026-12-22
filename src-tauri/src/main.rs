// Prevents an extra console window on Windows app launches, including debug builds.
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    tauri_app_lib::run()
}
