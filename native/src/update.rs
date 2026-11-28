//! Self-update from GitHub Releases (github.com/Ebrehe/bl-launcher).
//!
//! The latest release's `bl-native.exe` asset is downloaded next to the data folder, checked
//! (Windows exe, size, and the SHA-256 digest GitHub publishes for the asset), then swapped in:
//! a running exe can be renamed but not overwritten, so the current one becomes
//! `bl-native.exe.old`, the new one takes its name and is started with `--wait-pid <pid>` (it
//! waits for this process to exit before taking the single-instance lock), and this process
//! exits. The `.old` file is removed on the next start.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;

pub const REPO: &str = "Ebrehe/bl-launcher";
const ASSET: &str = "bl-native.exe";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub url: String,
    pub size: u64,
    /// "sha256:<hex>" when GitHub provides it
    pub digest: Option<String>,
    pub page: String,
}

fn http(timeout: Option<Duration>) -> Result<reqwest::blocking::Client, String> {
    let mut b = reqwest::blocking::Client::builder().user_agent(format!("BL-Launcher/{VERSION}")).connect_timeout(Duration::from_secs(15));
    if let Some(t) = timeout {
        b = b.timeout(t);
    }
    b.build().map_err(|e| e.to_string())
}

/// "v0.2.10" → [0, 2, 10]
fn parse_version(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches(['v', 'V']).split(['.', '-', '+']).take(3).map(|p| p.parse().unwrap_or(0)).collect()
}

pub fn newer(remote: &str, local: &str) -> bool {
    let (mut a, mut b) = (parse_version(remote), parse_version(local));
    a.resize(3, 0);
    b.resize(3, 0);
    a > b
}

/// The latest published release, if it is newer than this build. Without signing in, GitHub's
/// API answers 60 requests an hour per address (shared by everyone behind a VPN or NAT); when it
/// refuses (403/429), the release page still names the latest tag.
pub fn check() -> Result<Option<Release>, String> {
    let http = http(Some(Duration::from_secs(20)))?;
    let r = http
        .get(format!("https://api.github.com/repos/{REPO}/releases/latest"))
        .header("Accept", "application/vnd.github+json")
        .send()
        .map_err(|e| format!("Couldn't reach GitHub: {e}"))?;
    let status = r.status();
    match status.as_u16() {
        403 | 429 => {
            let limited = r.headers().get("x-ratelimit-remaining").is_some_and(|v| v == "0");
            let reason = format!("GitHub API returned {status}{}", if limited { " (rate limit reached)" } else { "" });
            return from_release_page(&http).map_err(|e| format!("{reason}; {e}"));
        }
        404 => return Err("No release published yet".into()),
        _ if !status.is_success() => return Err(format!("GitHub API returned {status}")),
        _ => {}
    }
    let v: Value = r.json().map_err(|e| format!("Couldn't read GitHub's reply: {e}"))?;
    let tag = v["tag_name"].as_str().ok_or("GitHub's reply names no release")?;
    if !newer(tag, VERSION) {
        return Ok(None);
    }
    let asset = v["assets"].as_array().and_then(|l| l.iter().find(|a| a["name"] == ASSET)).ok_or("The latest release has no bl-native.exe")?;
    let url = asset["browser_download_url"].as_str().unwrap_or("").to_string();
    // Only GitHub's own download host.
    if !url.starts_with(&format!("https://github.com/{REPO}/releases/download/")) {
        return Err("Unexpected download address in the release".into());
    }
    Ok(Some(Release {
        version: tag.trim_start_matches('v').to_string(),
        notes: v["body"].as_str().unwrap_or("").to_string(),
        url,
        size: asset["size"].as_u64().unwrap_or(0),
        digest: asset["digest"].as_str().map(String::from),
        page: v["html_url"].as_str().unwrap_or("").to_string(),
    }))
}

/// The latest release from github.com's page instead of the API: `/releases/latest` redirects
/// to the release's tag, and the asset has a fixed address under it. Notes, size and checksum
/// are unknown there: download() checks the exe against the length GitHub sends.
fn from_release_page(http: &reqwest::blocking::Client) -> Result<Option<Release>, String> {
    let page = http
        .get(format!("https://github.com/{REPO}/releases/latest"))
        .send()
        .map_err(|e| format!("couldn't reach the release page: {e}"))?;
    if !page.status().is_success() {
        return Err(format!("release page returned {}", page.status()));
    }
    let tag = crate::tools::github_release_tag(REPO, page.url().as_str())?;
    if !newer(&tag, VERSION) {
        return Ok(None);
    }
    Ok(Some(Release {
        version: tag.trim_start_matches('v').to_string(),
        notes: String::new(),
        url: format!("https://github.com/{REPO}/releases/download/{tag}/{ASSET}"),
        size: 0,
        digest: None,
        page: page.url().to_string(),
    }))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use windows_sys::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    let mut out = [0u8; 32];
    unsafe {
        BCryptHash(BCRYPT_SHA256_ALG_HANDLE, std::ptr::null(), 0, bytes.as_ptr() as _, bytes.len() as u32, out.as_mut_ptr(), 32);
    }
    out.iter().map(|b| format!("{b:02x}")).collect()
}

fn update_dir() -> PathBuf {
    crate::session::data_dir().join("update")
}

/// Downloads and checks the new exe; `progress(done, total)`. Returns the downloaded file.
pub fn download(r: &Release, mut progress: impl FnMut(u64, u64)) -> Result<PathBuf, String> {
    use std::io::{Read, Write};
    let dir = update_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut resp = http(None)?.get(&r.url).send().map_err(|e| format!("Download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Download failed: {}", resp.status()));
    }
    let total = resp.content_length().unwrap_or(r.size);
    // Without the API's size (found through the release page), the length GitHub sends.
    let expected = if r.size > 0 { r.size } else { resp.content_length().unwrap_or(0) };
    let mut data = Vec::with_capacity(total as usize);
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = resp.read(&mut buf).map_err(|e| format!("Download failed: {e}"))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        progress(data.len() as u64, total);
        if data.len() > 200 << 20 {
            return Err("The download is unexpectedly large".into());
        }
    }
    if !data.starts_with(b"MZ") || (expected > 0 && data.len() as u64 != expected) {
        return Err("The downloaded file isn't the launcher (wrong size or not an exe)".into());
    }
    if let Some(d) = &r.digest {
        let want = d.trim_start_matches("sha256:").to_ascii_lowercase();
        if sha256_hex(&data) != want {
            return Err("The download doesn't match the release's checksum; not installed".into());
        }
    }
    let file = dir.join(ASSET);
    let mut f = std::fs::File::create(&file).map_err(|e| e.to_string())?;
    f.write_all(&data).map_err(|e| e.to_string())?;
    Ok(file)
}

/// Puts the downloaded exe in place of the running one and starts it. On success the caller
/// exits right away (the new process waits for that).
pub fn install_and_restart(new_exe: &std::path::Path) -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let old = me.with_extension("exe.old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&me, &old).map_err(|e| format!("Couldn't replace the launcher (is the folder read-only?): {e}"))?;
    if let Err(e) = std::fs::copy(new_exe, &me) {
        // Put the old one back.
        let _ = std::fs::rename(&old, &me);
        return Err(format!("Couldn't write the new launcher: {e}"));
    }
    let _ = std::fs::remove_file(new_exe);
    std::process::Command::new(&me).arg("--wait-pid").arg(std::process::id().to_string()).spawn().map_err(|e| {
        let _ = std::fs::remove_file(&me);
        let _ = std::fs::rename(&old, &me);
        format!("Couldn't start the new launcher: {e}")
    })?;
    Ok(())
}

/// At start: wait for the previous process (after an update), remove its leftover exe.
pub fn after_start(args: &[String]) {
    if let Some(pid) = args.iter().position(|a| a == "--wait-pid").and_then(|i| args.get(i + 1)).and_then(|p| p.parse::<u32>().ok()) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
        unsafe {
            let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if !h.is_null() {
                WaitForSingleObject(h, 15_000);
                CloseHandle(h);
            }
        }
    }
    if let Ok(me) = std::env::current_exe() {
        let _ = std::fs::remove_file(me.with_extension("exe.old"));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions() {
        assert!(super::newer("v0.2.0", "0.1.9"));
        assert!(super::newer("0.1.10", "0.1.9"));
        assert!(!super::newer("v0.1.0", "0.1.0"));
        assert!(!super::newer("0.0.9", "0.1.0"));
        assert_eq!(super::sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}

/* ---------- state shared by the top bar and Settings ---------- */

#[derive(Clone, Debug, Default)]
pub enum Stage {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading(u64, u64),
    Failed(String),
}

static STATE: std::sync::Mutex<Stage> = std::sync::Mutex::new(Stage::Idle);

pub fn stage() -> Stage {
    STATE.lock().unwrap().clone()
}

fn set(s: Stage, ctx: &egui::Context) {
    *STATE.lock().unwrap() = s;
    ctx.request_repaint();
}

/// Checks GitHub in the background (at start and from Settings).
pub fn check_async(ctx: &egui::Context) {
    if matches!(stage(), Stage::Checking | Stage::Downloading(..)) {
        return;
    }
    set(Stage::Checking, ctx);
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let s = match check() {
            Ok(Some(r)) => Stage::Available(r),
            Ok(None) => Stage::UpToDate,
            Err(e) => Stage::Failed(e),
        };
        set(s, &ctx);
    });
}

/// Downloads, swaps the exe and restarts the launcher (stopping a private server first).
pub fn update_async(ctx: &egui::Context, r: Release) {
    set(Stage::Downloading(0, r.size), ctx);
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let c2 = ctx.clone();
        let result = download(&r, |d, t| set(Stage::Downloading(d, t), &c2)).and_then(|f| {
            crate::vu::vu().stop_all();
            install_and_restart(&f)
        });
        match result {
            Ok(()) => std::process::exit(0),
            Err(e) => set(Stage::Failed(e), &ctx),
        }
    });
}
