//! Memory: WebView2 is most of the launcher's memory. Measured idle (private MB): GPU process
//! ~100, Battlelog page ~90, launcher UI ~45, browser + services ~60. Without hardware
//! acceleration the GPU process drops to ~17 MB (≈85 MB less in total) and the simple UI
//! still draws fine on the CPU, so that is the default; Settings can turn it back on.
//! The choice is read before any WebView exists (`apply_browser_args`), so changing it needs
//! a restart.

use std::path::PathBuf;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

fn settings_file() -> Option<PathBuf> {
    // Tauri's app_config_dir for this identifier, available before the app is built.
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("com.bl.launcher").join("settings.json"))
}

fn load() -> Value {
    settings_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| json!({}))
}

fn hardware_acceleration() -> bool {
    load()["hardwareAcceleration"].as_bool().unwrap_or(false)
}

/// Adds the WebView2 switches for the saved settings (before the first WebView is created).
pub fn apply_browser_args() {
    if hardware_acceleration() {
        return;
    }
    let key = "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS";
    let current = std::env::var(key).unwrap_or_default();
    if !current.contains("--disable-gpu") {
        let joined = if current.is_empty() { "--disable-gpu".to_string() } else { format!("{current} --disable-gpu") };
        std::env::set_var(key, joined);
    }
}

/// Asks WebView2 to keep a page's memory low (hidden or minimized) or normal again.
pub fn set_memory_low(win: &tauri::WebviewWindow, low: bool) {
    let _ = win.with_webview(move |wv| unsafe {
        use webview2_com::Microsoft::Web::WebView2::Win32::*;
        use windows_core::Interface;
        if let Ok(core) = wv.controller().CoreWebView2() {
            if let Ok(c19) = core.cast::<ICoreWebView2_19>() {
                let level = if low { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL };
                let _ = c19.SetMemoryUsageTargetLevel(level);
            }
        }
    });
}

#[tauri::command]
pub fn perf_settings() -> Value {
    json!({ "hardwareAcceleration": hardware_acceleration() })
}

/// Saves the setting and restarts the launcher so the WebView picks it up.
#[tauri::command]
pub fn set_hardware_acceleration(app: AppHandle, on: bool) -> Result<(), String> {
    let file = settings_file().ok_or("Settings folder not found")?;
    std::fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
    let mut v = load();
    v["hardwareAcceleration"] = json!(on);
    std::fs::write(&file, v.to_string()).map_err(|e| e.to_string())?;
    // A private server / tunnel must not outlive this process.
    app.state::<crate::vu::Vu>().stop_all();
    app.restart();
}
