//! Settings page game tools (blocking port of the Tauri launcher's tools.rs): Battlefield 3 folder, the hudfix mod
//! (github.com/Bartis1313/bf3-hudfix) and PunkBuster Services.
//!
//! hudfix replaces the game's `Engine.BuildInfo_Win32_Retail_dll.dll`; the original is kept
//! as `Engine_BuildInfo_orig.dll` (hudfix forwards to it). Uninstalling restores it.
//! Writing to a protected folder (Program Files) falls back to one elevated PowerShell run.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};
type Http = reqwest::blocking::Client;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BF3_KEY: &str = r"SOFTWARE\EA Games\Battlefield 3";
const HUDFIX_REPO: &str = "Bartis1313/bf3-hudfix";
/// hudfix replaces this dll. Until the game update of 10 December 2026 the game shipped its own
/// (~17 KB), kept as HUDFIX_ORIG while the mod is in (hudfix "final" loads it from there).
/// Since that update the game ships none and only looks for one: the mod ("2026" release) is
/// just this file, and removing it means deleting it.
const HUDFIX_DLL: &str = "Engine.BuildInfo_Win32_Retail_dll.dll";
const HUDFIX_ORIG: &str = "Engine_BuildInfo_orig.dll";
/// Where hudfix waits while it is turned off for a PunkBuster server.
const HUDFIX_OFF: &str = "Engine.BuildInfo_hudfix.dll.off";
/// The game's own BuildInfo dll is ~17 KB; hudfix is far bigger.
const ORIGINAL_MAX: u64 = 100 * 1024;
const SUPPORTED_VERSION: &str = "1.6.0.0";
const PBSVC_URL: &str = "https://www.evenbalance.com/downloads/pbsvc/pbsvc.exe";
const PB_SIGNER: &str = "O=\"Even Balance, Inc.\"";
const PBSETUP_URL: &str = "https://www.evenbalance.com/downloads/W/gui/pbsetup.zip";
/// SHA-256 of pbsetup.exe 3.8 (May 2014), the only file in pbsetup.zip. It is unsigned.
const PBSETUP_SHA256: &str = "0312DEFA0CB061AF2C1A141734D405FF8EBDCD6B4419D31DD7C7D9CC4DBE8E2A";

/* ---------- helpers ---------- */

/// All install folders the Battlefield 3 registry keys point at (HKLM/HKCU, 32/64-bit).
pub fn registry_candidates() -> Vec<PathBuf> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};
    let mut out = Vec::new();
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let hive = winreg::RegKey::predef(root);
        for flag in [KEY_WOW64_32KEY, KEY_WOW64_64KEY] {
            if let Ok(key) = hive.open_subkey_with_flags(BF3_KEY, KEY_READ | flag) {
                if let Ok(dir) = key.get_value::<String, _>("Install Dir") {
                    let p = PathBuf::from(dir.trim_end_matches(['\\', '/']));
                    if p.join("bf3.exe").is_file() && !out.iter().any(|q: &PathBuf| crate::instance::path_key(&q.to_string_lossy()) == crate::instance::path_key(&p.to_string_lossy())) {
                        out.push(p);
                    }
                }
            }
        }
    }
    out
}

fn unvdf(s: &str) -> String {
    s.replace("\\\\", "\\")
}

/// Steam library candidates: Proton's env vars, the usual Steam roots (Windows and Wine),
/// and every library listed in `libraryfolders.vdf`.
pub fn steam_candidates() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut add = |p: PathBuf| {
        if p.join("bf3.exe").is_file() && !out.iter().any(|q| crate::instance::path_key(&q.to_string_lossy()) == crate::instance::path_key(&p.to_string_lossy())) {
            out.push(p);
        }
    };
    for name in ["STEAM_COMPAT_INSTALL_PATH", "STEAM_APP_PATH"] {
        if let Ok(path) = std::env::var(name) {
            let path = path.trim();
            if path.starts_with('/') {
                if let Some(dos) = crate::wine::dos_path(path) {
                    add(dos);
                }
            } else if !path.is_empty() {
                add(PathBuf::from(path));
            }
        }
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    for var in ["STEAM_PATH", "ProgramFiles(x86)", "ProgramFiles"] {
        let Ok(base) = std::env::var(var) else { continue };
        let base = PathBuf::from(base);
        if var == "STEAM_PATH" {
            roots.push(base);
        } else {
            roots.push(base.join("Steam"));
        }
    }
    if crate::wine::active() {
        if let Some(home) = crate::wine::home() {
            for rel in ["/.steam/steam", "/.steam/root", "/.local/share/Steam", "/.var/app/com.valvesoftware.Steam/.local/share/Steam"] {
                if let Some(dos) = crate::wine::dos_path(&format!("{home}{rel}")) {
                    roots.push(dos);
                }
            }
        }
    }
    for root in &roots {
        add(root.join(r"steamapps\common\Battlefield 3"));
        let vdf = root.join(r"steamapps\libraryfolders.vdf");
        let Ok(text) = std::fs::read_to_string(vdf) else { continue };
        for line in text.lines() {
            let t = line.trim();
            let Some(rest) = t.strip_prefix("\"path\"") else { continue };
            let rest = rest.trim_start().trim_start_matches('"');
            let Some(end) = rest.find('"') else { continue };
            let value = unvdf(&rest[..end]);
            let path = if value.starts_with('/') {
                crate::wine::dos_path(&value)
            } else {
                Some(PathBuf::from(value))
            };
            if let Some(path) = path {
                add(path.join(r"steamapps\common\Battlefield 3"));
            }
        }
    }
    out
}

/// Conventional EA App / Origin install folders in the current Windows/Wine prefix.
pub fn conventional_candidates() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Ok(p) = std::env::var(var) {
            if !p.trim().is_empty() {
                roots.push(PathBuf::from(p));
            }
        }
    }
    if crate::wine::active() {
        if let Some(prefix) = crate::instance::current_prefix() {
            let dos = if prefix.starts_with('/') { crate::wine::dos_path(&prefix) } else { Some(PathBuf::from(prefix)) };
            if let Some(dos) = dos {
                roots.push(dos.join(r"drive_c\Program Files (x86)"));
                roots.push(dos.join(r"drive_c\Program Files"));
            }
        }
    }
    let mut out = Vec::new();
    for root in roots {
        for rel in [r"EA Games\Battlefield 3", r"Origin Games\Battlefield 3", r"Electronic Arts\Battlefield 3"] {
            let p = root.join(rel);
            if p.join("bf3.exe").is_file() && !out.iter().any(|q: &PathBuf| crate::instance::path_key(&q.to_string_lossy()) == crate::instance::path_key(&p.to_string_lossy())) {
                out.push(p);
            }
        }
    }
    out
}

fn detected_dir() -> Option<PathBuf> {
    crate::instance::current_dir().map(PathBuf::from).filter(|p| p.join("bf3.exe").is_file())
}

/// The game folder: the one the user picked (must contain bf3.exe), else the registry's.
fn game_dir(custom: &Option<String>) -> Result<PathBuf, String> {
    if let Some(c) = custom.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        let p = PathBuf::from(c.trim_end_matches(['\\', '/']));
        return if p.join("bf3.exe").is_file() { Ok(p) } else { Err("bf3.exe not found in that folder".into()) };
    }
    detected_dir().ok_or_else(|| "Battlefield 3 folder not found; choose it in Settings.".into())
}

/// Literal for a PowerShell single-quoted string. Rejects characters PowerShell also
/// treats as quotes so a path can never end the string early.
fn ps_quote(s: &str) -> Result<String, String> {
    if s.chars().any(|c| matches!(c, '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\0' | '\r' | '\n')) {
        return Err("Unsupported character in path".into());
    }
    Ok(format!("'{}'", s.replace('\'', "''")))
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn encoded(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64(&bytes)
}

/// Runs a PowerShell script without a window; returns (exit code, stdout).
fn powershell(script: String) -> Result<(i32, String), String> {
    {
        Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &encoded(&script)])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|o| (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).trim().to_string()))
            .map_err(|e| format!("Couldn't run PowerShell: {e}"))
    }
}

/// Starts `file` as administrator through the normal Windows permission (UAC) prompt and
/// waits for it to finish; returns its exit code. The prompt is owned by the launcher
/// window so it comes up in front of it.
fn run_elevated(file: PathBuf, params: String, dir: Option<PathBuf>, show: bool) -> Result<u32, String> {
    // The user just clicked in the launcher, so it is the foreground window: the UAC prompt
    // is owned by it and comes up in front.
    let owner = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } as isize;
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    unsafe {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_CANCELLED};
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
        use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
        use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

        let wide = |s: &std::ffi::OsStr| -> Vec<u16> { s.encode_wide().chain(Some(0)).collect() };
        let verb = wide("runas".as_ref());
        let file_w = wide(file.as_os_str());
        let params_w = wide(params.as_ref());
        let dir_w = dir.as_ref().map(|d| wide(d.as_os_str()));

        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        info.hwnd = owner as _;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file_w.as_ptr();
        info.lpParameters = params_w.as_ptr();
        info.lpDirectory = dir_w.as_ref().map_or(std::ptr::null(), |d| d.as_ptr());
        info.nShow = if show { SW_SHOWNORMAL } else { SW_HIDE };
        if ShellExecuteExW(&mut info) == 0 {
            let err = GetLastError();
            return Err(if err == ERROR_CANCELLED {
                "You declined the Windows administrator prompt.".to_string()
            } else {
                format!("Windows couldn't start {name} (error {err}).")
            });
        }
        if info.hProcess.is_null() {
            return Ok(0);
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 0u32;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        Ok(code)
    }
}

/// Runs a PowerShell script as administrator (one UAC prompt).
fn powershell_admin(script: &str) -> Result<(), String> {
    let ps = std::env::var_os("SystemRoot")
        .map(|r| PathBuf::from(r).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .unwrap_or_else(|| PathBuf::from("powershell.exe"));
    let params = format!("-NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -EncodedCommand {}", encoded(script));
    match run_elevated(ps, params, None, false)? {
        0 => Ok(()),
        code => Err(format!("The administrator step failed (code {code}).")),
    }
}

fn game_running() -> bool {
    Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq bf3.exe", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains("bf3.exe"))
}

fn file_version(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
    };

    // Read the executable's fixed version directly. Wine/Proton may provide only
    // a PowerShell stub, and localized FileVersion strings are not canonical.
    let filename: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let size = GetFileVersionInfoSizeW(filename.as_ptr(), std::ptr::null_mut());
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(filename.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let mut info = std::ptr::null_mut();
        let mut len = 0;
        if VerQueryValueW(data.as_ptr().cast(), [b'\\' as u16, 0].as_ptr(), &mut info, &mut len) == 0
            || info.is_null()
            || len < std::mem::size_of::<VS_FIXEDFILEINFO>() as u32
        {
            return None;
        }
        // The resource buffer is byte-aligned; avoid assuming struct alignment.
        let version = std::ptr::read_unaligned(info.cast::<VS_FIXEDFILEINFO>());
        if version.dwSignature != 0xFEEF04BD {
            return None;
        }
        Some(format!("{}.{}.{}.{}",
            version.dwFileVersionMS >> 16, version.dwFileVersionMS & 0xffff,
            version.dwFileVersionLS >> 16, version.dwFileVersionLS & 0xffff))
    }
}

/// "running" / "stopped" / "missing" for a Windows service.
fn service_state(name: &str) -> &'static str {
    match Command::new("sc").args(["query", name]).creation_flags(CREATE_NO_WINDOW).output() {
        Ok(o) if o.status.success() => {
            if String::from_utf8_lossy(&o.stdout).contains("RUNNING") { "running" } else { "stopped" }
        }
        _ => "missing",
    }
}

fn size_of(p: &Path) -> Option<u64> {
    std::fs::metadata(p).ok().map(|m| m.len())
}

fn marker_path() -> Option<PathBuf> {
    Some(crate::session::data_dir().join("hudfix.json"))
}

fn cache_dir() -> PathBuf {
    crate::session::data_dir().join("cache")
}

fn run_hidden(program: &str, args: &[&str]) -> bool {
    Command::new(program).args(args).creation_flags(CREATE_NO_WINDOW).status().is_ok_and(|s| s.success())
}

/// The mod is in place (with the game's original kept beside it, or, since the December 2026
/// update, on its own).
fn hudfix_installed(dir: &Path) -> bool {
    size_of(&dir.join(HUDFIX_DLL)).is_some_and(|s| s > ORIGINAL_MAX)
}

/// hudfix set aside for a PunkBuster server: hudfix waits under HUDFIX_OFF until the next
/// server without PunkBuster; the game's original dll is back in place, or there is none.
fn hudfix_suspended(dir: &Path) -> bool {
    size_of(&dir.join(HUDFIX_OFF)).is_some_and(|s| s > ORIGINAL_MAX)
        && size_of(&dir.join(HUDFIX_DLL)).is_none_or(|s| s <= ORIGINAL_MAX)
}

/// Renames files in the game folder in order; falls back to one elevated PowerShell run
/// when the folder is protected.
fn rename_all(moves: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    let direct = (|| -> std::io::Result<()> {
        for (from, to) in moves {
            std::fs::rename(from, to)?;
        }
        Ok(())
    })();
    match direct {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            let mut script = String::from("$ErrorActionPreference = 'Stop'\n");
            for (from, to) in moves {
                if from.is_file() {
                    script += &format!(
                        "Move-Item -LiteralPath {} -Destination {} -Force\n",
                        ps_quote(&from.to_string_lossy())?,
                        ps_quote(&to.to_string_lossy())?
                    );
                }
            }
            powershell_admin(&script)
        }
        Err(e) => Err(format!("Couldn't change the game folder: {e}")),
    }
}

/// Before joining a server: hudfix keeps the game from starting on PunkBuster servers, so it
/// is set aside for those and put back for servers without PunkBuster. Returns a note for
/// the status bar when something changed. Nothing happens while the game is running (the
/// files are in use and the running game keeps what it loaded).
/// With `pb_off` false (Settings) the mod is never set aside, and put back if it was.
pub fn hudfix_for_server(http: &Http, guid: &str, dir: &Option<String>, pb_off: bool) -> Result<Option<String>, String> {
    if guid.is_empty() || guid.len() > 64 || !guid.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Ok(None);
    }
    let Ok(game) = game_dir(dir) else { return Ok(None) };
    if !hudfix_installed(&game) && !hudfix_suspended(&game) || game_running() {
        return Ok(None);
    }
    // If Battlelog can't tell, assume PunkBuster: the game then starts, just without the mod.
    let punkbuster = pb_off && http
        .get(format!("{}/bf3/servers/show/pc/{guid}/", crate::session::BASE))
        .header("X-Requested-With", "XMLHttpRequest")
        .header("X-AjaxNavigation", "1")
        .send()
        .and_then(|r| r.json::<Value>())
        .ok()
        .and_then(|b| {
            let v = &b["context"]["server"]["punkbuster"];   // Battlelog sends 1 / 0
            v.as_bool().or_else(|| v.as_i64().map(|n| n != 0))
        })
        .unwrap_or(true);
    let Some((moves, note)) = hudfix_moves(&game, punkbuster) else { return Ok(None) };
    rename_all(&moves).map_err(|e| {
        if punkbuster { format!("Couldn't turn off HUD fix for this PunkBuster server: {e}") } else { e }
    })?;
    Ok(Some(note.into()))
}

/// Puts a mod set aside for PunkBuster back (the user turned that switch off).
pub fn hudfix_resume(dir: Option<String>) -> Result<(), String> {
    let game = game_dir(&dir)?;
    if game_running() {
        return Ok(());
    }
    match hudfix_moves(&game, false) {
        Some((moves, _)) => rename_all(&moves),
        None => Ok(()),
    }
}

/// The renames that turn hudfix off (PunkBuster server) or back on, if any are needed.
fn hudfix_moves(game: &Path, punkbuster: bool) -> Option<(Vec<(PathBuf, PathBuf)>, &'static str)> {
    let (main, orig, parked) = (game.join(HUDFIX_DLL), game.join(HUDFIX_ORIG), game.join(HUDFIX_OFF));
    if punkbuster && hudfix_installed(game) {
        // The game's original goes back in place; since the December 2026 update there is none.
        let mut moves = vec![(main.clone(), parked)];
        if orig.is_file() {
            moves.push((orig, main));
        }
        Some((moves, "HUD fix turned off for this PunkBuster server"))
    } else if !punkbuster && hudfix_suspended(game) {
        let mut moves = vec![];
        if main.is_file() {
            moves.push((main.clone(), orig));
        }
        moves.push((parked, main));
        Some((moves, "HUD fix turned back on"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hudfix_release_page_resolves_official_assets_without_api_metadata() {
        let release = hudfix_from_release_page("https://github.com/Bartis1313/bf3-hudfix/releases/tag/final").unwrap();
        assert_eq!(release["tag"], "final");
        assert_eq!(release["url"], "https://github.com/Bartis1313/bf3-hudfix/releases/download/final/Engine.BuildInfo_Win32_Retail_dll.dll");
        assert_eq!(release["origUrl"], "https://github.com/Bartis1313/bf3-hudfix/releases/download/final/Engine_BuildInfo_orig.dll");
        assert!(release["updated"].is_null());
    }

    #[test]
    fn hudfix_release_page_rejects_unresolved_or_unrelated_urls() {
        for page in [
            "https://github.com/Bartis1313/bf3-hudfix/releases/latest",
            "https://github.com/Bartis1313/bf3-hudfix/releases/tag/",
            "https://example.com/Bartis1313/bf3-hudfix/releases/tag/final",
            "https://github.com/another/project/releases/tag/final",
            "https://github.com/Bartis1313/bf3-hudfix/releases/tag/final?other=1",
        ] {
            assert!(hudfix_from_release_page(page).is_err(), "{page}");
        }
        assert_eq!(github_release_tag("Ebrehe/bl-launcher", "https://github.com/Ebrehe/bl-launcher/releases/tag/v0.1.3").unwrap(), "v0.1.3");
        assert!(github_release_tag("Ebrehe/bl-launcher", "https://github.com/Ebrehe/bl-launcher/releases").is_err());
    }

    #[test]
    fn reads_fixed_version_without_powershell() {
        let system = std::env::var_os("WINDIR").expect("Windows directory");
        let version = file_version(&PathBuf::from(system).join("System32").join("kernel32.dll"))
            .expect("kernel32.dll has a fixed version resource");
        let parts: Vec<_> = version.split('.').collect();
        assert_eq!(parts.len(), 4);
        assert!(parts.iter().all(|part| part.parse::<u16>().is_ok()));
    }

    #[test]
    fn missing_executable_has_no_version() {
        let path = std::env::temp_dir().join(format!("bl-version-missing-{}.exe", std::process::id()));
        assert_eq!(file_version(&path), None);
    }

    fn apply(game: &Path, pb: bool) -> Option<&'static str> {
        let (moves, note) = hudfix_moves(game, pb)?;
        for (a, b) in moves {
            std::fs::rename(a, b).unwrap();
        }
        Some(note)
    }

    #[test]
    fn hudfix_off_for_punkbuster_and_back() {
        let game = std::env::temp_dir().join(format!("bl-hudfix-test-{}", std::process::id()));
        std::fs::create_dir_all(&game).unwrap();
        let hud = vec![1u8; 667_648];
        let orig = vec![2u8; 17_408];
        std::fs::write(game.join(HUDFIX_DLL), &hud).unwrap();
        std::fs::write(game.join(HUDFIX_ORIG), &orig).unwrap();

        assert!(apply(&game, false).is_none(), "non-PB server with hudfix on: nothing to do");
        assert_eq!(apply(&game, true), Some("HUD fix turned off for this PunkBuster server"));
        assert_eq!(std::fs::read(game.join(HUDFIX_DLL)).unwrap(), orig, "original back in place");
        assert!(!game.join(HUDFIX_ORIG).exists());
        assert!(hudfix_suspended(&game) && !hudfix_installed(&game));
        assert!(apply(&game, true).is_none(), "second PB server: already off");
        assert_eq!(apply(&game, false), Some("HUD fix turned back on"));
        assert_eq!(std::fs::read(game.join(HUDFIX_DLL)).unwrap(), hud);
        assert_eq!(std::fs::read(game.join(HUDFIX_ORIG)).unwrap(), orig);
        assert!(!game.join(HUDFIX_OFF).exists());
        assert!(hudfix_installed(&game));
        assert!(is_bf3_license("71067.dlf") && is_bf3_license("70619_cached.dlf") && is_bf3_license("71069.DLF"));
        assert!(!is_bf3_license("1026023.dlf") && !is_bf3_license("710670.dlf") && !is_bf3_license("71067.txt"));

        for f in [HUDFIX_DLL, HUDFIX_ORIG] {
            std::fs::remove_file(game.join(f)).unwrap();
        }
        std::fs::remove_dir(&game).unwrap();
    }

    /// Since the game update of December 2026 the game has no BuildInfo dll of its own.
    #[test]
    fn hudfix_without_an_original_dll() {
        let game = std::env::temp_dir().join(format!("bl-hudfix-test-new-{}", std::process::id()));
        std::fs::create_dir_all(&game).unwrap();
        let hud = vec![1u8; 667_648];
        std::fs::write(game.join(HUDFIX_DLL), &hud).unwrap();
        assert!(hudfix_installed(&game) && !hudfix_suspended(&game));

        assert_eq!(apply(&game, true), Some("HUD fix turned off for this PunkBuster server"));
        assert!(!game.join(HUDFIX_DLL).exists() && !game.join(HUDFIX_ORIG).exists(), "no dll at all, as shipped");
        assert!(hudfix_suspended(&game) && !hudfix_installed(&game));
        assert!(apply(&game, true).is_none());
        assert_eq!(apply(&game, false), Some("HUD fix turned back on"));
        assert_eq!(std::fs::read(game.join(HUDFIX_DLL)).unwrap(), hud);
        assert!(!game.join(HUDFIX_ORIG).exists() && !game.join(HUDFIX_OFF).exists());
        assert!(hudfix_installed(&game));

        std::fs::remove_file(game.join(HUDFIX_DLL)).unwrap();
        std::fs::remove_dir(&game).unwrap();
    }
}

fn download(http: &Http, url: &str, max: usize) -> Result<Vec<u8>, String> {
    let r = http.get(url).send().map_err(|e| format!("Download failed: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("Download failed: {}", r.status()));
    }
    let bytes = r.bytes().map_err(|e| format!("Download failed: {e}"))?;
    if bytes.len() > max || !bytes.starts_with(b"MZ") {
        return Err("The downloaded file isn't a valid Windows binary".into());
    }
    Ok(bytes.to_vec())
}

/* ---------- commands ---------- */

/// Game folder, version and the state of hudfix and PunkBuster.
pub fn game_tools_status(dir: Option<String>) -> Result<Value, String> {
    let detected = detected_dir().map(|p| p.to_string_lossy().into_owned());
    let game = match game_dir(&dir) {
        Ok(g) => g,
        Err(e) => return Ok(json!({ "found": false, "error": e, "detected": detected })),
    };
    let version = file_version(&game.join("bf3.exe"));
    // The Tauri launcher keeps its own record of the installed release.
    let tauri_marker = std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("com.bl.launcher").join("hudfix.json"));
    let marker: Value = [marker_path(), tauri_marker]
        .into_iter()
        .flatten()
        .find_map(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    let active = hudfix_installed(&game);
    let suspended = !active && hudfix_suspended(&game);
    let installed = active || suspended;
    Ok(json!({
        "found": true,
        "dir": game.to_string_lossy(),
        "detected": detected,
        "version": version,
        "supported": version.as_deref() == Some(SUPPORTED_VERSION),
        "running": game_running(),
        "hudfix": {
            "installed": installed,
            "suspended": suspended,
            "release": if installed { marker } else { Value::Null },
        },
        "punkbuster": {
            "serviceA": service_state("PnkBstrA"),
            "serviceB": service_state("PnkBstrB"),
            "files": game.join("pb").join("pbcl.dll").is_file(),
        },
    }))
}

/// Latest hudfix release on GitHub: {tag, updated, url, origUrl, page}.
pub fn hudfix_latest(http: &Http) -> Result<Value, String> {
    let url = format!("https://api.github.com/repos/{HUDFIX_REPO}/releases/latest");
    let r = http.get(&url).header("Accept", "application/vnd.github+json").send()
        .map_err(|e| format!("Couldn't reach GitHub: {e}"))?;
    if matches!(r.status().as_u16(), 403 | 429) {
        let status = r.status();
        let limited = r.headers().get("x-ratelimit-remaining").is_some_and(|v| v == "0");
        let reason = format!("GitHub API returned {status}{}", if limited { " (rate limit reached)" } else { "" });
        // Public release downloads do not require the REST API. Resolve the
        // current tag via GitHub's redirect instead of retrying a limited API.
        let page = http.get(format!("https://github.com/{HUDFIX_REPO}/releases/latest"))
            .send().map_err(|e| format!("{reason}; couldn't reach the release page: {e}"))?;
        if !page.status().is_success() {
            return Err(format!("{reason}; release page returned {}", page.status()));
        }
        return hudfix_from_release_page(page.url().as_str())
            .map_err(|e| format!("{reason}; {e}"));
    }
    if !r.status().is_success() {
        return Err(format!("GitHub API returned {}", r.status()));
    }
    let rel: Value = r.json().map_err(|e| format!("Couldn't read GitHub's reply: {e}"))?;
    let prefix = format!("https://github.com/{HUDFIX_REPO}/releases/download/");
    let asset = |name: &str| {
        rel["assets"].as_array().into_iter().flatten().find(|a| a["name"] == name).and_then(|a| {
            let u = a["browser_download_url"].as_str()?;
            u.starts_with(&prefix).then(|| (u.to_string(), a["updated_at"].as_str().unwrap_or("").to_string()))
        })
    };
    let (dll, updated) = asset(HUDFIX_DLL).ok_or("The latest hudfix release has no DLL")?;
    Ok(json!({
        "tag": rel["tag_name"],
        "published": rel["published_at"],
        "updated": updated,
        "url": dll,
        "origUrl": asset(HUDFIX_ORIG).map(|a| a.0),
        "page": rel["html_url"],
    }))
}

/// Build the known asset URLs only after GitHub resolved the latest release.
/// The website doesn't supply asset timestamps; keep them unknown rather than
/// recording a made-up publication date. Update checks can still compare tags.
fn hudfix_from_release_page(page: &str) -> Result<Value, String> {
    let tag = github_release_tag(HUDFIX_REPO, page)?;
    let asset = |name: &str| format!("https://github.com/{HUDFIX_REPO}/releases/download/{tag}/{name}");
    Ok(json!({
        "tag": tag,
        "published": null,
        "updated": null,
        "url": asset(HUDFIX_DLL),
        "origUrl": asset(HUDFIX_ORIG),
        "page": page,
    }))
}

/// The tag of a resolved release page, `https://github.com/<repo>/releases/tag/<tag>` (where
/// `/releases/latest` redirects). Public releases can be found this way without the REST API.
pub fn github_release_tag(repo: &str, page: &str) -> Result<String, String> {
    let url = reqwest::Url::parse(page).map_err(|e| format!("Invalid release page: {e}"))?;
    let prefix = format!("/{repo}/releases/tag/");
    let tag = url.path().strip_prefix(&prefix).filter(|s| !s.is_empty())
        .ok_or("GitHub didn't resolve the latest release")?;
    if url.origin().ascii_serialization() != "https://github.com" || url.query().is_some() || url.fragment().is_some() {
        return Err("Unexpected release page".into());
    }
    Ok(tag.to_string())
}

/// Installs or updates hudfix from the latest GitHub release.
pub fn hudfix_install(http: &Http, dir: Option<String>) -> Result<Value, String> {
    let game = game_dir(&dir)?;
    if game_running() {
        return Err("Close Battlefield 3 first.".into());
    }
    let latest = hudfix_latest(http)?;
    let dll = download(http, latest["url"].as_str().unwrap_or_default(), 20 << 20)?;

    let main = game.join(HUDFIX_DLL);
    let orig = game.join(HUDFIX_ORIG);
    // The game's own dll (only before its December 2026 update) is kept as HUDFIX_ORIG. Without
    // one, as the game ships now, the mod is just put in.
    let keep_current = !orig.is_file() && size_of(&main).is_some_and(|s| s <= ORIGINAL_MAX);
    // The release says which game it is for: "final" came with the original dll for games before
    // the update, "2026" (the update's) without. Only the API lists assets.
    if keep_current && latest["origUrl"].is_null() && latest["published"].is_string() {
        return Err("This HUD fix release is for Battlefield 3's update of 10 December 2026, and your game is older. Update the game in Steam or the EA app, then install again.".into());
    }
    // An update while set aside for PunkBuster: drop the old copy.
    let _ = std::fs::remove_file(game.join(HUDFIX_OFF));

    let direct = (|| -> std::io::Result<()> {
        if keep_current {
            std::fs::rename(&main, &orig)?;
        }
        std::fs::write(&main, &dll)
    })();

    if let Err(e) = direct {
        if e.kind() != std::io::ErrorKind::PermissionDenied {
            return Err(format!("Couldn't write to the game folder: {e}"));
        }
        // Protected folder: stage the files and copy them as administrator.
        let stage = cache_dir().join("hudfix");
        std::fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
        std::fs::write(stage.join(HUDFIX_DLL), &dll).map_err(|e| e.to_string())?;
        let mut script = String::from("$ErrorActionPreference = 'Stop'\n");
        let q = |p: &Path| ps_quote(&p.to_string_lossy());
        if keep_current && !orig.is_file() {
            script += &format!("Move-Item -LiteralPath {} -Destination {} -Force\n", q(&main)?, q(&orig)?);
        }
        script += &format!("Copy-Item -LiteralPath {} -Destination {} -Force\n", q(&stage.join(HUDFIX_DLL))?, q(&main)?);
        powershell_admin(&script)?;
    }

    if !hudfix_installed(&game) {
        return Err("hudfix couldn't be installed".into());
    }
    let marker = json!({ "tag": latest["tag"], "updated": latest["updated"] });
    if let Some(p) = marker_path() {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, marker.to_string());
    }
    Ok(marker)
}

/// Removes hudfix and puts the game's original dll back.
pub fn hudfix_uninstall(dir: Option<String>) -> Result<(), String> {
    let game = game_dir(&dir)?;
    if game_running() {
        return Err("Close Battlefield 3 first.".into());
    }
    let main = game.join(HUDFIX_DLL);
    let orig = game.join(HUDFIX_ORIG);
    if hudfix_suspended(&game) {
        // Set aside for PunkBuster: the original is already in place.
        let _ = std::fs::remove_file(game.join(HUDFIX_OFF));
        if let Some(p) = marker_path() {
            let _ = std::fs::remove_file(p);
        }
        return Ok(());
    }
    // Without a kept original (the game since its December 2026 update ships no BuildInfo
    // dll), removing the mod is deleting it.
    let has_orig = orig.is_file();
    let direct = (|| -> std::io::Result<()> {
        if main.is_file() {
            std::fs::remove_file(&main)?;
        }
        if has_orig {
            std::fs::rename(&orig, &main)?;
        }
        Ok(())
    })();
    if let Err(e) = direct {
        if e.kind() != std::io::ErrorKind::PermissionDenied {
            return Err(format!("Couldn't change the game folder: {e}"));
        }
        let q = |p: &Path| ps_quote(&p.to_string_lossy());
        let mut script = format!("$ErrorActionPreference = 'Stop'\nRemove-Item -LiteralPath {} -Force -ErrorAction SilentlyContinue\n", q(&main)?);
        if has_orig {
            script += &format!("Move-Item -LiteralPath {} -Destination {} -Force\n", q(&orig)?, q(&main)?);
        }
        powershell_admin(&script)?;
    }
    if let Some(p) = marker_path() {
        let _ = std::fs::remove_file(p);
    }
    Ok(())
}

/// Installs / repairs PunkBuster Services with Even Balance's installer (the current one
/// from evenbalance.com, or the copy shipped with the game). The file must carry a valid
/// Even Balance signature; it asks for administrator rights itself.
pub fn pb_install(http: &Http, dir: Option<String>) -> Result<(), String> {
    let cache = cache_dir();
    std::fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let fresh = cache.join("pbsvc.exe");
    let installer = match download(http, PBSVC_URL, 20 << 20) {
        Ok(bytes) if std::fs::write(&fresh, &bytes).is_ok() => fresh,
        _ => {
            let bundled = game_dir(&dir)?.join(r"__Installer\punkbuster\redist\pbsvc.exe");
            if !bundled.is_file() {
                return Err("Couldn't download the PunkBuster installer and the game has no copy of it".into());
            }
            bundled
        }
    };
    let f = ps_quote(&installer.to_string_lossy())?;
    let script = format!(
        "$s = Get-AuthenticodeSignature -LiteralPath {f}\n\
         if ($s.Status -ne 'Valid' -or $s.SignerCertificate.Subject -notlike '*{PB_SIGNER}*') {{ exit 5 }}\n\
         exit 0"
    );
    if powershell(script)?.0 != 0 {
        return Err("The PunkBuster installer's signature couldn't be verified; it was not run.".into());
    }
    run_elevated(installer, "/i --no-prompts --i-accept-the-pb-eula".into(), None, true)?;
    Ok(())
}

/// Opens Even Balance's PBSetup to update the game's `pb\` files (pbcl.dll …) when
/// PunkBuster's own auto-update fails. PBSetup has no command line and isn't signed, so
/// the exe is pinned by hash and the user adds the game and presses "Update" in it.
pub fn pb_setup(http: &Http) -> Result<(), String> {
    let dir = cache_dir().join("pbsetup");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let zip = dir.join("pbsetup.zip");
    let exe = dir.join("pbsetup.exe");
    if !exe.is_file() {
        let r = http.get(PBSETUP_URL).send().map_err(|e| format!("Download failed: {e}"))?;
        if !r.status().is_success() {
            return Err(format!("Download failed: {}", r.status()));
        }
        let bytes = r.bytes().map_err(|e| format!("Download failed: {e}"))?;
        if bytes.len() > 10 << 20 || !bytes.starts_with(b"PK") {
            return Err("The downloaded PBSetup isn't a zip file".into());
        }
        std::fs::write(&zip, &bytes).map_err(|e| e.to_string())?;
    }
    let (z, d, x) = (ps_quote(&zip.to_string_lossy())?, ps_quote(&dir.to_string_lossy())?, ps_quote(&exe.to_string_lossy())?);
    let script = format!(
        "$ErrorActionPreference = 'Stop'\n\
         if (-not (Test-Path -LiteralPath {x})) {{ Expand-Archive -LiteralPath {z} -DestinationPath {d} -Force }}\n\
         if ((Get-FileHash -LiteralPath {x} -Algorithm SHA256).Hash -ne '{PBSETUP_SHA256}') {{ Remove-Item -LiteralPath {x},{z} -Force -ErrorAction SilentlyContinue; exit 5 }}\n\
         exit 0"
    );
    match powershell(script)?.0 {
        0 => {}
        5 => return Err("Even Balance published a different PBSetup than the one this launcher knows, so it wasn't run. Get it from evenbalance.com/pbsetup.php.".into()),
        code => return Err(format!("PBSetup couldn't be prepared (code {code}).")),
    }
    run_elevated(exe, String::new(), Some(dir), true)?;
    Ok(())
}

/* ---------- "keeps asking for a product key" ---------- */

/// EA's license cache. A broken Battlefield 3 license file here makes the game ask for a
/// product key even though it is owned (Steam / EA app); moving it away and restarting the
/// EA app makes the EA app write a fresh one.
const LICENSE_DIR: &str = r"C:\ProgramData\Electronic Arts\EA Services\License";
/// Battlefield 3 content ids seen in that folder.
const BF3_LICENSE_IDS: [&str; 3] = ["70619", "71067", "71069"];
fn license_dir() -> PathBuf {
    std::env::var_os("ProgramData")
        .map(|p| PathBuf::from(p).join(r"Electronic Arts\EA Services\License"))
        .unwrap_or_else(|| PathBuf::from(LICENSE_DIR))
}

fn is_bf3_license(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some(stem) = lower.strip_suffix(".dlf") else { return false };
    let id = stem.strip_suffix("_cached").unwrap_or(stem);
    BF3_LICENSE_IDS.contains(&id)
}

/// The product key fix: closes the game, moves Battlefield 3's license files out of EA's
/// license folder (into a backup folder next to them, nothing is deleted) and restarts the
/// EA app so it writes fresh ones. Returns the moved file names.
pub fn fix_ea_license() -> Result<Vec<String>, String> {
    for exe in ["bf3.exe", "BF3WebHelper.exe", "Activation.exe", "Activation64.exe"] {
        run_hidden("taskkill", &["/F", "/T", "/IM", exe]);
    }
    let dir = license_dir();
    let files: Vec<String> = std::fs::read_dir(&dir)
        .map_err(|e| format!("Couldn't open EA's license folder: {e}"))?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_bf3_license(n))
        .collect();
    if files.is_empty() {
        return Err("No Battlefield 3 license file found in EA's license folder.".into());
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let backup = dir.join(format!("bl-launcher-backup-{stamp}"));
    if let Err(e) = std::fs::create_dir_all(&backup) {
        if e.kind() != std::io::ErrorKind::PermissionDenied {
            return Err(format!("Couldn't create the backup folder: {e}"));
        }
    }
    let moves: Vec<(PathBuf, PathBuf)> = files.iter().map(|f| (dir.join(f), backup.join(f))).collect();
    if backup.is_dir() {
        rename_all(&moves)?;
    } else {
        // Protected folder: create the backup folder and move as administrator.
        let mut script = format!("$ErrorActionPreference = 'Stop'\nNew-Item -ItemType Directory -Force -Path {} | Out-Null\n", ps_quote(&backup.to_string_lossy())?);
        for (a, b) in &moves {
            script += &format!("Move-Item -LiteralPath {} -Destination {} -Force\n", ps_quote(&a.to_string_lossy())?, ps_quote(&b.to_string_lossy())?);
        }
        powershell_admin(&script)?;
    }
    // Restart the EA app so it rebuilds the license.
    run_hidden("taskkill", &["/F", "/T", "/IM", "EADesktop.exe"]);
    std::thread::sleep(std::time::Duration::from_secs(3));
    let ea = ea_launcher_path().ok_or("The license was repaired but the EA app wasn't found; start it yourself.")?;
    Command::new(ea).spawn().map_err(|e| format!("Couldn't start the EA app: {e}"))?;
    Ok(files)
}

/// Opens the game folder in Explorer.
pub fn open_game_folder(dir: Option<String>) -> Result<(), String> {
    let game = game_dir(&dir)?;
    Command::new("explorer.exe").arg(&game).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// At launcher start: the EA app, and Steam first for the Steam copy (the EA app starts that
/// one through Steam), both in the background so the first join doesn't wait for them.
/// Under Wine, Steam is the Linux client (the prefix's steam.exe is Proton's helper), so only
/// the EA app is started, with EADesktop.exe directly (as join.rs does there).
pub fn start_clients(dir: Option<String>) {
    use crate::join::process_running;
    let wine = crate::wine::active();
    let steam_copy = !wine && crate::instance::source_for_dir(dir.as_deref()) == crate::instance::Source::Steam;
    if steam_copy && !process_running("steam.exe") {
        if let Some(steam) = crate::steam::steam_exe() {
            let _ = Command::new(steam).arg("-silent").spawn();
        }
    }
    if !process_running("EADesktop.exe") {
        let ea = if wine { ea_desktop_path().or_else(ea_launcher_path) } else { ea_launcher_path() };
        if let Some(ea) = ea {
            let _ = Command::new(ea).arg("--silent").spawn();
        }
    }
}

/// EADesktop.exe next to the EASteamLauncher.exe that Steam's BF3 starts (a versioned folder).
/// Under Wine, EALauncher.exe's chain can fail to bring the client up; the Linux helpers start
/// EADesktop.exe directly (docs/linux.md).
pub fn ea_desktop_path() -> Option<PathBuf> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};
    let hklm = winreg::RegKey::predef(HKEY_LOCAL_MACHINE);
    for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        let Ok(key) = hklm.open_subkey_with_flags(r"SOFTWARE\Electronic Arts\EA Desktop", KEY_READ | view) else { continue };
        for name in ["EaSteam2EAAppPath", "ClientPath"] {
            let Ok(path) = key.get_value::<String, _>(name) else { continue };
            let path = PathBuf::from(path);
            let desktop = if name == "ClientPath" { path } else { path.with_file_name("EADesktop.exe") };
            if desktop.is_file() {
                return Some(desktop);
            }
        }
    }
    None
}

pub fn ea_launcher_path() -> Option<PathBuf> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};
    let hklm = winreg::RegKey::predef(HKEY_LOCAL_MACHINE);
    for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        let Ok(key) = hklm.open_subkey_with_flags(r"SOFTWARE\Electronic Arts\EA Desktop", KEY_READ | view) else { continue };
        for name in ["LauncherAppPath", "ClientPath"] {
            if let Ok(path) = key.get_value::<String, _>(name) {
                let path = PathBuf::from(path);
                if path.is_file() {
                    return Some(path);
                }
            }
        }
    }
    None
}
