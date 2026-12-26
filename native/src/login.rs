//! The only place a WebView is used: signing in. Runs as its own process (`--login`) so its
//! memory is fully released afterwards. Opens EA's sign-in for Battlelog; when the cookies give
//! a signed-in Battlelog session they are saved (DPAPI) and the process exits.
//! `--login --silent`: hidden; succeeds without the user if EA still remembers the sign-in
//! (exit 0), otherwise exits 2 so the launcher can ask the user to sign in.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::{WebContext, WebViewBuilder};

use crate::session;

fn error_path() -> std::path::PathBuf {
    session::data_dir().join("login-error.txt")
}

fn init_failed(code: i32, message: &str, error: impl std::fmt::Display) -> ! {
    let message = format!("{message}: {error}");
    let _ = std::fs::create_dir_all(session::data_dir());
    let _ = std::fs::write(error_path(), &message);
    eprintln!("{message}");
    std::process::exit(code);
}

pub fn failure_message(code: Option<i32>) -> String {
    match code {
        Some(1) => "Sign-in cancelled".into(),
        Some(2) => "Remembered sign-in expired; sign in again.".into(),
        Some(3 | 4) => std::fs::read_to_string(error_path()).unwrap_or_else(|_| {
            "Couldn't open sign-in. Install Microsoft Edge WebView2 Runtime in the same Windows/Wine environment as BL Launcher.".into()
        }),
        _ => format!("The sign-in process exited unexpectedly ({code:?})."),
    }
}

const LOGIN_URL: &str = "https://accounts.ea.com/connect/auth?locale=en_US&state=bf3\
&redirect_uri=https%3A%2F%2Fbattlelog.battlefield.com%2Fsso%2F%3Ftokentype%3Dcode\
&response_type=code&client_id=battlelog&display=web%2Flogin";

const WEBVIEW2_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

/// True when the Evergreen WebView2 Runtime is installed in this Wine/Windows prefix.
fn runtime_installed() -> bool {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};
    const CLIENT: &str = r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let hk = winreg::RegKey::predef(root);
        for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
            if let Ok(key) = hk.open_subkey_with_flags(CLIENT, KEY_READ | view) {
                if let Ok(pv) = key.get_value::<String, _>("pv") {
                    if !pv.is_empty() && pv != "0.0.0.0" {
                        return true;
                    }
                }
            }
        }
    }
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        let Some(root) = std::env::var_os(var) else { continue };
        let dir = PathBuf::from(root).join("Microsoft").join("EdgeWebView").join("Application");
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        if entries.flatten().any(|e| e.path().join("msedgewebview2.exe").is_file()) {
            return true;
        }
    }
    false
}

fn download_installer(path: &Path) -> Result<(), String> {
    let client = reqwest::blocking::Client::builder()
        .user_agent(session::UA)
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|e| format!("Couldn't start the sign-in runtime download: {e}"))?;
    let mut response = client
        .get(WEBVIEW2_URL)
        .send()
        .map_err(|e| format!("Couldn't download the sign-in runtime: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("Couldn't download the sign-in runtime (HTTP {}).", response.status()));
    }
    let mut file = std::fs::File::create(path)
        .map_err(|e| format!("Couldn't save the sign-in runtime: {e}"))?;
    std::io::copy(&mut response, &mut file)
        .map_err(|e| format!("Couldn't download the sign-in runtime: {e}"))?;
    Ok(())
}

/// Provisions Microsoft Edge WebView2 inside the Wine prefix the first time sign-in needs it,
/// reproducing Winetricks' webview2 recipe (exit-code handling, EdgeUpdate service and Windows
/// version overrides). Without this, launching the exe directly under Proton leaves WebView2
/// missing and the sign-in window cannot be created.
pub fn ensure_runtime(progress: &dyn Fn(&str)) -> Result<(), String> {
    if runtime_installed() {
        return Ok(());
    }
    let dir = session::data_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Couldn't create the sign-in data folder: {e}"))?;
    let installer = dir.join("MicrosoftEdgeWebview2Setup.exe");
    progress("Downloading the Microsoft Edge WebView2 runtime…");
    if let Err(e) = download_installer(&installer) {
        let _ = std::fs::remove_file(&installer);
        return Err(e);
    }
    progress("Installing the sign-in runtime (first time only)…");
    let status = Command::new(&installer)
        .args(["/silent", "/install"])
        .status()
        .map_err(|e| format!("Couldn't run the WebView2 installer: {e}"))?;
    let code = status.code().unwrap_or(-1);
    // 105/194/236 mean "installed; restart requested", which is fine here.
    if !matches!(code, 0 | 105 | 194 | 236) {
        let _ = std::fs::remove_file(&installer);
        return Err(format!("The WebView2 installer failed (exit code {code})."));
    }
    // Winetricks webview2 workarounds: keep EdgeUpdate manual and run msedgewebview2 as Win7.
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_SET_VALUE};
    if let Ok(key) = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"System\CurrentControlSet\Services\edgeupdate", KEY_SET_VALUE)
    {
        let _ = key.set_value("Start", &3u32);
    }
    if let Ok((key, _)) = winreg::RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(r"Software\Wine\AppDefaults\msedgewebview2.exe")
    {
        let _ = key.set_value("Version", &"win7");
    }
    std::thread::sleep(Duration::from_secs(5));
    use std::os::windows::process::CommandExt;
    let _ = Command::new("taskkill")
        .args(["/F", "/T", "/IM", "MicrosoftEdgeUpdate.exe"])
        .creation_flags(0x0800_0000)
        .status();
    let _ = std::fs::remove_file(&installer);
    progress("Opening the sign-in window…");
    Ok(())
}

fn profile_dir() -> std::path::PathBuf {
    let tauri = std::env::var_os("LOCALAPPDATA")
        .map(|p| std::path::PathBuf::from(p).join("com.bl.launcher"));
    use std::os::windows::process::CommandExt;
    let tauri_running = std::process::Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq bl-launcher.exe", "/NH"])
        .creation_flags(0x0800_0000)
        .output()
        .is_ok_and(|o| {
            String::from_utf8_lossy(&o.stdout)
                .to_ascii_lowercase()
                .contains("bl-launcher.exe")
        });
    match tauri {
        Some(t) if !tauri_running && t.join("EBWebView").is_dir() => t,
        _ => session::data_dir().join("webview"),
    }
}

pub fn run(silent: bool) -> ! {
    let _ = std::fs::remove_file(error_path());
    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("Sign in to Battlelog")
        .with_window_icon(
            image::load_from_memory(include_bytes!("../assets/128x128.png"))
                .ok()
                .map(|i| i.into_rgba8())
                .and_then(|i| {
                    let (w, h) = i.dimensions();
                    tao::window::Icon::from_rgba(i.into_raw(), w, h).ok()
                }),
        )
        .with_inner_size(tao::dpi::LogicalSize::new(980.0, 760.0))
        // Stay hidden until the WebView exists, so a missing/failed runtime never flashes a
        // blank window before reporting the error.
        .with_visible(false)
        .build(&event_loop)
        .unwrap_or_else(|e| init_failed(3, "Couldn't create the sign-in window", e));
    // EA's "remember me" cookie makes later sign-ins silent. The Tauri launcher's WebView2
    // profile already has it, so it is reused while that launcher isn't running (two apps can't
    // share a profile with different browser settings); otherwise this app's own profile.
    let mut ctx = WebContext::new(Some(profile_dir()));
    let webview = WebViewBuilder::new_with_web_context(&mut ctx)
        .with_url(LOGIN_URL)
        .build(&window)
        .unwrap_or_else(|e| init_failed(4,
            "Couldn't create the sign-in WebView. Install Microsoft Edge WebView2 Runtime in the same Windows/Wine environment as BL Launcher", e));
    if !silent {
        window.set_visible(true);
    }
    let http = session::http();
    let started = Instant::now();
    let mut last_check = Instant::now() - Duration::from_secs(10);

    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(700));
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => std::process::exit(1),
            Event::NewEvents(StartCause::ResumeTimeReached { .. })
            | Event::NewEvents(StartCause::Init) => {
                let on_battlelog = webview
                    .url()
                    .map(|u| u.starts_with(session::BASE))
                    .unwrap_or(false);
                if on_battlelog && last_check.elapsed() > Duration::from_secs(2) {
                    last_check = Instant::now();
                    if let Ok(cookies) = webview.cookies_for_url(session::BASE) {
                        let header = cookies
                            .iter()
                            .map(|c| format!("{}={}", c.name(), c.value()))
                            .collect::<Vec<_>>()
                            .join("; ");
                        if header.contains("beaker.session.id=")
                            && session::check(&http, &header).is_ok()
                            && session::save_cookies(&header).is_ok()
                        {
                            std::process::exit(0);
                        }
                    }
                }
                if silent && started.elapsed() > Duration::from_secs(25) {
                    std::process::exit(2);
                }
            }
            _ => {}
        }
    })
}
