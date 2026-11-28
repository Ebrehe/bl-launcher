//! Private servers with Venice Unleashed, connected over Steam (port of the Tauri launcher's vu.rs).
//!
//! Host: the VU server runs unlisted and advertises 127.0.0.1 (`-joinaddr`), and `bl-tunnel host`
//! carries each Steam friend's packets to it. Join: `bl-tunnel join` listens on 127.0.0.1 and the
//! VU client is started with `vu://join/<guid>`, so it connects to the tunnel. No port forwarding.
//! Progress goes to the window as `vu` events: {source: server|host|join, ...}.

use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

use serde::Deserialize;
use serde_json::{json, Value};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const TUNNEL_EXE: &str = "bl-tunnel.exe";

/// Events for the Private page ({source: server|host|join|bots, event, …}), drained each frame.
static EVENTS: Mutex<Vec<Value>> = Mutex::new(Vec::new());
static CTX: std::sync::OnceLock<egui::Context> = std::sync::OnceLock::new();

pub fn set_context(ctx: &egui::Context) {
    let _ = CTX.set(ctx.clone());
}

pub fn emit(v: Value) {
    EVENTS.lock().unwrap().push(v);
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}

pub fn take_events() -> Vec<Value> {
    std::mem::take(&mut *EVENTS.lock().unwrap())
}

pub fn vu() -> &'static Vu {
    static V: std::sync::OnceLock<Vu> = std::sync::OnceLock::new();
    V.get_or_init(Vu::default)
}

/// The user's Documents folder (where Battlefield 3 keeps its server folder; can be redirected).
pub fn documents_dir() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath};
    unsafe {
        let mut p: windows_sys::core::PWSTR = std::ptr::null_mut();
        if SHGetKnownFolderPath(&FOLDERID_Documents, 0, std::ptr::null_mut(), &mut p) != 0 || p.is_null() {
            return std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join("Documents"));
        }
        let len = (0..).take_while(|&i| *p.add(i) != 0).count();
        let path = std::ffi::OsString::from_wide(std::slice::from_raw_parts(p, len));
        CoTaskMemFree(p as _);
        Some(PathBuf::from(path))
    }
}

#[derive(Default)]
pub struct Vu {
    /// Runs in a pseudo console (see conpty.rs): VU logs only to a real console.
    server: Mutex<Option<crate::conpty::ConProc>>,
    host: Mutex<Option<Child>>,
    join: Mutex<Option<Child>>,
    /// The running server's GUID (from its output, or pasted by the user).
    guid: Mutex<Option<String>>,
    name: Mutex<String>,
    /// Extra host tunnel arguments (public listing: --public --max --map [--password]).
    host_extra: Mutex<Vec<String>>,
    /// Players connected to our server (from its log), for the public listing's count.
    players: Mutex<std::collections::HashSet<String>>,
}

impl Vu {
    /// Stops everything; called when the launcher closes.
    pub fn stop_all(&self) {
        for slot in [&self.join, &self.host] {
            if let Some(mut c) = slot.lock().unwrap().take() {
                kill_tree(&mut c);
            }
        }
        if let Some(mut s) = self.server.lock().unwrap().take() {
            s.kill();
        }
    }
}

fn server_running(vu: &Vu) -> bool {
    let mut g = vu.server.lock().unwrap();
    if g.as_ref().is_some_and(|s| !s.alive()) {
        *g = None;
    }
    g.is_some()
}

fn running(slot: &Mutex<Option<Child>>) -> bool {
    let mut g = slot.lock().unwrap();
    match g.as_mut().map(|c| c.try_wait()) {
        Some(Ok(None)) => true,
        Some(_) => {
            *g = None;
            false
        }
        None => false,
    }
}

fn vu_dir() -> Option<PathBuf> {
    let d = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"VeniceUnleashed\client");
    d.join("vu.exe").is_file().then_some(d)
}

pub fn instance_dir() -> Option<PathBuf> {
    documents_dir().map(|d| d.join(r"Battlefield 3\Server"))
}

/// bl-tunnel.exe and steam_api64.dll are embedded in the launcher (build.rs) so it ships as a
/// single exe; on first use they are written to the launcher's data folder and run from there.
static EMBEDDED_TUNNEL: &[u8] = include_bytes!(env!("BL_TUNNEL_EXE"));
static EMBEDDED_STEAM_DLL: &[u8] = include_bytes!(env!("BL_STEAM_DLL"));

/// Writes `bytes` to `path` unless the file already has exactly that content.
fn write_if_changed(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if std::fs::metadata(path).is_ok_and(|m| m.len() == bytes.len() as u64) && std::fs::read(path).is_ok_and(|b| b == bytes) {
        return Ok(());
    }
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

fn tunnel_exe() -> Option<PathBuf> {
    // A bl-tunnel.exe next to the launcher wins (handy while developing the tunnel).
    let beside = std::env::current_exe().ok()?.parent()?.join(TUNNEL_EXE);
    if beside.is_file() && beside.with_file_name("steam_api64.dll").is_file() {
        return Some(beside);
    }
    if EMBEDDED_TUNNEL.is_empty() || EMBEDDED_STEAM_DLL.is_empty() {
        return None;
    }
    // Several threads ask at once (status, friends, public list): write the files one at a time.
    static WRITING: Mutex<()> = Mutex::new(());
    let _guard = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let dir = crate::session::data_dir().join("tunnel");
    std::fs::create_dir_all(&dir).ok()?;
    let exe = dir.join(TUNNEL_EXE);
    // If the tunnel is running its files are in use; the running copy is then current anyway.
    let ok = write_if_changed(&dir.join("steam_api64.dll"), EMBEDDED_STEAM_DLL).is_ok() && write_if_changed(&exe, EMBEDDED_TUNNEL).is_ok();
    (ok || exe.is_file()).then_some(exe)
}

fn valid_guid(g: &str) -> bool {
    let hex: String = g.chars().filter(|c| *c != '-').collect();
    hex.len() == 32 && hex.chars().all(|c| c.is_ascii_hexdigit()) && g.len() <= 36
}

/// First 32-hex GUID (with or without dashes) on a line that talks about a GUID.
fn find_guid(line: &str) -> Option<String> {
    if !line.to_ascii_lowercase().contains("guid") {
        return None;
    }
    let chars: Vec<char> = line.chars().collect();
    for start in 0..chars.len() {
        let mut hex = String::new();
        let mut i = start;
        while i < chars.len() && hex.len() < 32 && (chars[i].is_ascii_hexdigit() || (chars[i] == '-' && !hex.is_empty())) {
            if chars[i] != '-' {
                hex.push(chars[i]);
            }
            i += 1;
        }
        let before_ok = start == 0 || !chars[start - 1].is_ascii_hexdigit();
        let after_ok = i >= chars.len() || !chars[i].is_ascii_hexdigit();
        if hex.len() == 32 && before_ok && after_ok {
            return Some(hex.to_ascii_lowercase());
        }
    }
    None
}

/// One line of output from the server log or a tunnel.
fn handle_line(source: &str, line: &str) {
    let line = line.trim();
    if line.is_empty() {
        return;
    }
    if source == "server" {
        track_players(line);
        if let Some(g) = find_guid(line) {
            let vu = vu();
            let first = vu.guid.lock().unwrap().is_none();
            if first {
                *vu.guid.lock().unwrap() = Some(g.clone());
                emit(json!({ "source": "server", "event": "guid", "guid": g }));
                if let Err(e) = start_host_tunnel() {
                    emit(json!({ "source": "host", "event": "error", "message": e }));
                }
            }
        }
        emit(json!({ "source": "server", "event": "log", "line": line.chars().take(300).collect::<String>() }));
    } else if line.starts_with('{') {
        // bl-tunnel speaks JSON; Steam's own chatter is skipped.
        if let Ok(mut v) = serde_json::from_str::<Value>(line) {
            v["source"] = json!(source);
            emit(v);
        }
    }
}

/// Reads a child's output line by line and forwards it to the window.
fn pump(source: &'static str, reader: impl std::io::Read + Send + 'static, report_exit: bool) {
    std::thread::spawn(move || {
        for line in BufReader::new(reader).lines().map_while(Result::ok) {
            handle_line(source, &line);
        }
        if report_exit && source != "server" {
            emit(json!({ "source": source, "event": "exited" }));
        }
    });
}

/// Tells the window when the server process ends (crash or exit) and closes the host tunnel.
fn watch_server() {
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(1000));
        let vu = vu();
        if !server_running(vu) {
            if let Some(mut c) = vu.host.lock().unwrap().take() {
                kill_tree(&mut c);
            }
            *vu.guid.lock().unwrap() = None;
            emit(json!({ "source": "server", "event": "exited" }));
            break;
        }
    });
}

/// VU starts a crash-handler child; stop the whole tree.
fn kill_tree(child: &mut Child) {
    use std::os::windows::process::CommandExt;
    let _ = Command::new("taskkill")
        .args(["/F", "/T", "/PID", &child.id().to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    let _ = child.kill();
}

fn spawn(source: &'static str, exe: &Path, args: &[String], cwd: Option<&Path>) -> Result<Child, String> {
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW);
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    let mut child = cmd.spawn().map_err(|e| format!("Couldn't start {}: {e}", exe.display()))?;
    if let Some(out) = child.stdout.take() {
        pump(source, out, true);
    }
    if let Some(err) = child.stderr.take() {
        pump(source, err, false);
    }
    Ok(child)
}

/// "Player 'x' has established a connection" / "Player 'x' has left the server" keep the
/// public listing's player count current (sent to the host tunnel as "players <n>").
fn track_players(line: &str) {
    let name = |marker: &str| -> Option<String> {
        let rest = line.split("Player '").nth(1)?;
        let (n, tail) = rest.split_once('\'')?;
        tail.contains(marker).then(|| n.to_string())
    };
    let vu = vu();
    let changed = if let Some(n) = name("has established a connection") {
        vu.players.lock().unwrap().insert(n)
    } else if let Some(n) = name("has left the server") {
        vu.players.lock().unwrap().remove(&n)
    } else {
        false
    };
    if changed {
        let count = vu.players.lock().unwrap().len();
        if let Some(c) = vu.host.lock().unwrap().as_mut() {
            if let Some(stdin) = c.stdin.as_mut() {
                use std::io::Write;
                let _ = writeln!(stdin, "players {count}");
            }
        }
        emit(json!({ "source": "server", "event": "players", "count": count }));
    }
}

fn start_host_tunnel() -> Result<(), String> {
    let vu = vu();
    if running(&vu.host) {
        return Ok(());
    }
    let guid = vu.guid.lock().unwrap().clone().ok_or("The server's GUID isn't known yet")?;
    let exe = tunnel_exe().ok_or("The Steam tunnel is missing from this build")?;
    let name = vu.name.lock().unwrap().clone();
    let mut args: Vec<String> = vec!["host".into(), "--guid".into(), guid, "--name".into(), name];
    args.extend(vu.host_extra.lock().unwrap().iter().cloned());
    let child = spawn("host", &exe, &args, None)?;
    *vu.host.lock().unwrap() = Some(child);
    Ok(())
}

/* ---------- commands ---------- */

pub fn vu_status() -> Value {
    let vu = vu();
    let inst = instance_dir();
    json!({
        "installed": vu_dir().is_some(),
        "instance": inst.as_ref().map(|p| p.to_string_lossy().into_owned()),
        "hasKey": inst.as_ref().is_some_and(|p| p.join("server.key").is_file()),
        "tunnel": tunnel_exe().is_some(),
        "serverRunning": server_running(vu),
        "hosting": running(&vu.host),
        "joining": running(&vu.join),
        "guid": vu.guid.lock().unwrap().clone(),
    })
}

#[derive(Deserialize, serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct HostOptions {
    pub name: String,
    pub password: String,
    pub max_players: u32,
    /// [map id, game mode id] in rotation order.
    pub maps: Vec<(String, String)>,
    /// List the server publicly (Steam lobby) and accept players who aren't friends.
    #[serde(default)]
    pub public: bool,
    /// fun-bots settings; None = no bots.
    #[serde(default)]
    pub bots: Option<crate::bots::BotOptions>,
}

fn check_text(s: &str, max: usize, what: &str) -> Result<(), String> {
    if s.chars().count() > max || s.chars().any(|c| c == '"' || c.is_control()) {
        return Err(format!("Invalid {what}"));
    }
    Ok(())
}

/// Sets `key value` in Startup.txt, keeping the user's other lines.
fn set_var(lines: &mut Vec<String>, key: &str, value: String) {
    let prefix = format!("{key} ");
    lines.retain(|l| !l.trim_start().to_ascii_lowercase().starts_with(&prefix.to_ascii_lowercase()));
    lines.push(format!("{key} {value}"));
}

pub fn vu_host_start(opts: HostOptions) -> Result<(), String> {
    let vu = vu();
    if server_running(vu) {
        return Err("The server is already running".into());
    }
    let dir = vu_dir().ok_or("Venice Unleashed isn't installed")?;
    let inst = instance_dir().ok_or("Documents folder not found")?;
    if !inst.join("server.key").is_file() {
        return Err("server.key is missing; download it from veniceunleashed.net/keys into the server folder".into());
    }
    tunnel_exe().ok_or("The Steam tunnel is missing from this build")?;
    let name = opts.name.trim().to_string();
    check_text(&name, 64, "server name")?;
    if name.is_empty() {
        return Err("Enter a server name".into());
    }
    check_text(&opts.password, 32, "password")?;
    if !(2..=64).contains(&opts.max_players) {
        return Err("Max players must be 2–64".into());
    }
    let id_ok = |s: &str| !s.is_empty() && s.len() <= 40 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if opts.maps.is_empty() || opts.maps.len() > 50 || !opts.maps.iter().all(|(m, g)| id_ok(m) && id_ok(g)) {
        return Err("Pick at least one map".into());
    }

    // Config: our three vars in Startup.txt (other lines kept), the rotation in MapList.txt.
    let admin = inst.join("Admin");
    std::fs::create_dir_all(&admin).map_err(|e| e.to_string())?;
    let startup = admin.join("Startup.txt");
    let mut lines: Vec<String> = std::fs::read_to_string(&startup).unwrap_or_default().lines().map(String::from).collect();
    set_var(&mut lines, "vars.serverName", format!("\"{name}\""));
    set_var(&mut lines, "vars.gamePassword", format!("\"{}\"", opts.password));
    set_var(&mut lines, "vars.maxPlayers", opts.max_players.to_string());
    std::fs::write(&startup, lines.join("\r\n") + "\r\n").map_err(|e| e.to_string())?;
    let maplist = admin.join("MapList.txt");
    if maplist.is_file() && !admin.join("MapList.txt.bak").is_file() {
        let _ = std::fs::copy(&maplist, admin.join("MapList.txt.bak"));
    }
    let rotation: Vec<String> = opts.maps.iter().map(|(m, g)| format!("{m} {g} 1")).collect();
    std::fs::write(&maplist, rotation.join("\r\n") + "\r\n").map_err(|e| e.to_string())?;

    // Another VU server (or one left over) on this PC would hold the ports, and two servers
    // with the same key knock each other off VU's backend.
    for port in [25200u16, 7948] {
        if std::net::UdpSocket::bind(("0.0.0.0", port)).is_err() {
            return Err(format!("Port {port} is already in use: another Venice Unleashed server seems to be running on this PC. Close it first."));
        }
    }

    // Bots: fun-bots on (with this host's settings) or off for this run.
    match &opts.bots {
        Some(b) => {
            crate::bots::apply(b)?;
            crate::bots::set_enabled(true)?;
        }
        None => crate::bots::set_enabled(false)?,
    }

    *vu.guid.lock().unwrap() = None;
    *vu.name.lock().unwrap() = name;
    vu.players.lock().unwrap().clear();
    *vu.host_extra.lock().unwrap() = if opts.public {
        let first = &opts.maps[0];
        let mut a = vec!["--public".to_string(), "--max".into(), opts.max_players.to_string(), "--map".into(), format!("{} {}", first.0, first.1)];
        if !opts.password.is_empty() {
            a.push("--password".into());
        }
        a
    } else {
        Vec::new()
    };
    let exe = if dir.join("vu.com").is_file() { dir.join("vu.com") } else { dir.join("vu.exe") };
    // -debuglog also keeps a copy of the log in <instance>\logs.
    let args: Vec<String> = [
        "-server", "-dedicated", "-headless", "-unlisted", "-noUpdate", "-debuglog",
        // -joinhost, not -joinaddr: with -joinaddr remote clients never reached the tunnel
        // (VU's docs: -joinaddr still runs NAT detection, -joinhost skips it).
        "-joinhost", "127.0.0.1",
        "-serverInstancePath",
    ]
    .iter()
    .map(|s| s.to_string())
    .chain([inst.to_string_lossy().into_owned()])
    .collect();
    let proc = crate::conpty::ConProc::spawn(&exe, &args, &dir, move |line| handle_line("server", &line))?;
    *vu.server.lock().unwrap() = Some(proc);
    watch_server();
    Ok(())
}

/// Fallback when the GUID didn't show up in the server's output.
pub fn vu_set_guid(guid: String) -> Result<(), String> {
    let vu = vu();
    if !valid_guid(guid.trim()) {
        return Err("That isn't a server GUID (32 hex characters)".into());
    }
    *vu.guid.lock().unwrap() = Some(guid.trim().replace('-', "").to_ascii_lowercase());
    if server_running(vu) {
        start_host_tunnel()?;
    }
    Ok(())
}

pub fn vu_host_stop() {
    let vu = vu();
    if let Some(mut c) = vu.host.lock().unwrap().take() {
        kill_tree(&mut c);
    }
    if let Some(mut s) = vu.server.lock().unwrap().take() {
        s.kill();
    }
    *vu.guid.lock().unwrap() = None;
}

/// Steam friends hosting a server right now.
pub fn vu_friends() -> Result<Value, String> {
    let exe = tunnel_exe().ok_or("The Steam tunnel is missing from this build")?;
    let out = Command::new(exe).arg("friends").creation_flags(CREATE_NO_WINDOW).output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines().filter(|l| l.starts_with('{')) {
        let v: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
        match v["event"].as_str() {
            Some("friends") => return Ok(v["hosting"].clone()),
            Some("error") => return Err(v["message"].as_str().unwrap_or("Steam error").to_string()),
            _ => {}
        }
    }
    Err("No answer from Steam".into())
}

pub fn vu_join(steam_id: String, guid: String, password: Option<String>) -> Result<(), String> {
    let vu = vu();
    if steam_id.len() > 20 || !steam_id.bytes().all(|b| b.is_ascii_digit()) || steam_id.is_empty() {
        return Err("Invalid Steam ID".into());
    }
    if !valid_guid(&guid) {
        return Err("Invalid server GUID".into());
    }
    let password = password.unwrap_or_default();
    if password.len() > 32 || !password.chars().all(|c| c.is_ascii_alphanumeric() || "_-.!@#$%^&*".contains(c)) {
        return Err("Unsupported characters in the password".into());
    }
    let dir = vu_dir().ok_or("Venice Unleashed isn't installed")?;
    if server_running(vu) {
        return Err("Stop your own server first (it uses the same ports)".into());
    }
    if let Some(mut c) = vu.join.lock().unwrap().take() {
        let _ = c.kill();
    }
    let exe = tunnel_exe().ok_or("The Steam tunnel is missing from this build")?;
    let child = spawn("join", &exe, &["join".into(), "--host".into(), steam_id], None)?;
    *vu.join.lock().unwrap() = Some(child);
    // Give the tunnel a moment to bind its ports before the client connects.
    std::thread::sleep(std::time::Duration::from_millis(1500));
    if !running(&vu.join) {
        return Err("The Steam tunnel stopped; see the log".into());
    }
    let guid = guid.replace('-', "");
    let url = if password.is_empty() { format!("vu://join/{guid}") } else { format!("vu://join/{guid}/{password}") };
    Command::new(dir.join("vu.exe")).arg(url).current_dir(&dir).spawn().map_err(|e| format!("Couldn't start Venice Unleashed: {e}"))?;
    Ok(())
}

/// The host joins their own server: it advertises 127.0.0.1, which on the host's PC is the
/// server itself, so no tunnel is involved.
pub fn vu_join_own(password: Option<String>) -> Result<(), String> {
    let vu = vu();
    if !server_running(vu) {
        return Err("Start your server first".into());
    }
    let guid = vu.guid.lock().unwrap().clone().ok_or("The server is still starting; try again in a few seconds")?;
    let dir = vu_dir().ok_or("Venice Unleashed isn't installed")?;
    let password = password.unwrap_or_default();
    if password.len() > 32 || !password.chars().all(|c| c.is_ascii_alphanumeric() || "_-.!@#$%^&*".contains(c)) {
        return Err("Unsupported characters in the password".into());
    }
    let url = if password.is_empty() { format!("vu://join/{guid}") } else { format!("vu://join/{guid}/{password}") };
    Command::new(dir.join("vu.exe")).arg(url).current_dir(&dir).spawn().map_err(|e| format!("Couldn't start Venice Unleashed: {e}"))?;
    Ok(())
}

pub fn vu_join_stop() {
    let vu = vu();
    if let Some(mut c) = vu.join.lock().unwrap().take() {
        let _ = c.kill();
    }
}

/// Opens the server folder (where server.key goes).
pub fn vu_open_instance() -> Result<(), String> {
    let inst = instance_dir().ok_or("Documents folder not found")?;
    std::fs::create_dir_all(&inst).map_err(|e| e.to_string())?;
    Command::new("explorer.exe").arg(&inst).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guid_from_log_lines() {
        // Real VU 20939 log line.
        assert_eq!(
            find_guid("[2026-11-18 19:57:37+03:00] [info] Successfully authenticated server with Zeus (Server GUID: 6e5e3c0da2e0451aaa68815353bfc351).").as_deref(),
            Some("6e5e3c0da2e0451aaa68815353bfc351")
        );
        assert_eq!(find_guid("Server GUID: 0123456789abcdef0123456789ABCDEF").as_deref(), Some("0123456789abcdef0123456789abcdef"));
        assert_eq!(find_guid("guid=01234567-89ab-cdef-0123-456789abcdef ok").as_deref(), Some("0123456789abcdef0123456789abcdef"));
        assert_eq!(find_guid("Loading level MP_001"), None);
        assert_eq!(find_guid("guid 0123456789abcdef"), None);
        assert!(valid_guid("0123456789abcdef0123456789abcdef"));
        assert!(!valid_guid("0123456789abcdef"));
    }

    #[test]
    fn startup_vars_keep_other_lines() {
        let mut l = vec!["vars.friendlyFire true".to_string(), "vars.serverName \"Old\"".to_string()];
        set_var(&mut l, "vars.serverName", "\"New\"".into());
        assert_eq!(l, vec!["vars.friendlyFire true".to_string(), "vars.serverName \"New\"".to_string()]);
    }
}

/// Every Venice Unleashed server, from bflist.io (VU has no public list of its own).
pub fn vu_community_servers() -> Result<Vec<Value>, String> {
    Ok(crate::api::bflist_servers("vu")?.into_iter().filter(|s| s["guid"].as_str().is_some_and(valid_guid)).collect())
}

pub fn vu_installed() -> bool {
    vu_dir().is_some()
}

/// Joins any Venice Unleashed server directly (VU connects through its own backend).
pub fn vu_join_server(guid: String, password: Option<String>) -> Result<(), String> {
    let guid = guid.replace('-', "");
    if !valid_guid(&guid) {
        return Err("Invalid server GUID".into());
    }
    let password = password.unwrap_or_default();
    if password.len() > 32 || !password.chars().all(|c| c.is_ascii_alphanumeric() || "_-.!@#$%^&*".contains(c)) {
        return Err("Unsupported characters in the password".into());
    }
    let dir = vu_dir().ok_or("Venice Unleashed isn't installed")?;
    let url = if password.is_empty() { format!("vu://join/{guid}") } else { format!("vu://join/{guid}/{password}") };
    Command::new(dir.join("vu.exe")).arg(url).current_dir(&dir).spawn().map_err(|e| format!("Couldn't start Venice Unleashed: {e}"))?;
    Ok(())
}

/// Public servers of everyone using the launcher (Steam lobbies).
pub fn vu_public_servers() -> Result<Value, String> {
    let exe = tunnel_exe().ok_or("The Steam tunnel is missing from this build")?;
    let out = Command::new(exe).arg("servers").creation_flags(CREATE_NO_WINDOW).output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines().filter(|l| l.starts_with('{')) {
        let v: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
        match v["event"].as_str() {
            Some("servers") => return Ok(v["servers"].clone()),
            Some("error") => return Err(v["message"].as_str().unwrap_or("Steam error").to_string()),
            _ => {}
        }
    }
    Err("No answer from Steam".into())
}
