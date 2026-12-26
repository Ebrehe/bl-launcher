//! "Open from Steam" with the Linux Steam client, while BL Launcher runs under Proton in
//! Battlefield 3's prefix (docs/linux.md).
//!
//! Linux Steam runs a game's launch options on the host, before Proton, so the option can't
//! start this Windows exe the way it does on Windows. It runs a small script instead, which
//! BL Launcher writes next to its settings (see bl-launcher-steam.sh):
//!     sh "<…/com.bl.launcher.native/bl-launcher-steam.sh>" "<bl-native.exe>" %command%
//! Play then opens BL Launcher with BF3's Proton, inside Steam's game session. Game starts that
//! come through Steam keep their command. The script goes right before %command%: other
//! wrappers and options in the launch option keep their place.
//! Linux Steam keeps the same userdata/<account>/config/localconfig.vdf, and also rewrites it on
//! exit: the client is closed and started again with `steam` commands, as on Windows.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::wine;

const SCRIPT: &str = include_str!("bl-launcher-steam.sh");
const SCRIPT_NAME: &str = "bl-launcher-steam.sh";
/// The end of the script's path in a launch option: finds BL Launcher's part of it.
const MARK: &str = "bl-launcher-steam.sh\"";

/// Steam's folder (as a Windows path): the one Proton names for its games, else the usual
/// places in the home folder (~/.steam/root links to the real one; Flatpak's Steam has its own).
fn find() -> Option<PathBuf> {
    let mut candidates: Vec<String> = std::env::var("STEAM_COMPAT_CLIENT_INSTALL_PATH").into_iter().collect();
    if let Some(home) = wine::home() {
        for rel in ["/.steam/root", "/.steam/steam", "/.local/share/Steam", "/.var/app/com.valvesoftware.Steam/.local/share/Steam"] {
            candidates.push(format!("{home}{rel}"));
        }
    }
    candidates.iter().filter(|c| c.starts_with('/')).find_map(|unix| {
        let dos = wine::dos_path(unix.trim_end_matches('/'))?;
        dos.join(r"config\loginusers.vdf").is_file().then_some(dos)
    })
}

/// ~/.steam/steam.pid names the running client (Steam's own check, in steam.sh); a stale file
/// names a process that is gone or is something else now.
fn running() -> bool {
    let Some(home) = wine::home() else { return false };
    ["/.steam/steam.pid", "/.var/app/com.valvesoftware.Steam/.steam/steam.pid"].iter().any(|rel| {
        let Some(pid) = wine::read(&format!("{home}{rel}")).and_then(|t| t.trim().parse::<u32>().ok()) else { return false };
        wine::read(&format!("/proc/{pid}/comm")).is_some_and(|c| c.trim() == "steam")
    })
}

/// True when Steam's game session owns this prefix's Wine: closing Steam would then close every
/// Windows program in it, BL Launcher included. Wine opens files in wineserver, so /proc/self is
/// the prefix's wineserver; Steam runs games under `reaper SteamLaunch AppId=…`.
fn in_steam_session() -> bool {
    let mut pid = "self".to_string();
    for _ in 0..64 {
        if wine::read(&format!("/proc/{pid}/cmdline")).is_some_and(|c| c.split('\0').any(|a| a == "SteamLaunch")) {
            return true;
        }
        // "pid (comm) state ppid …"; comm may hold spaces and parentheses.
        let Some(stat) = wine::read(&format!("/proc/{pid}/stat")) else { return false };
        match stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(1)) {
            Some(ppid) if ppid != "0" && ppid != "1" => pid = ppid.to_string(),
            _ => return false,
        }
    }
    false
}

fn script() -> PathBuf {
    crate::session::data_dir().join(SCRIPT_NAME)
}

/// A host path that goes between double quotes in the launch option: nothing Steam or the
/// shell would read as quoting or expansion.
fn quotable(path: String) -> Result<String, String> {
    if path.starts_with('/') && !path.contains(['"', '$', '`', '\\']) {
        Ok(path)
    } else {
        Err(format!("This path can't go in a Steam launch option: {path}"))
    }
}

/// This copy's part of the launch option, `sh "<script>" "<exe>" ` (right before %command%).
fn wrapper() -> Result<String, String> {
    // Wine converts a path only when its folder exists.
    let _ = std::fs::create_dir_all(crate::session::data_dir());
    let script = wine::unix_path(&script()).ok_or("Couldn't find BL Launcher's settings folder on the Linux side")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = wine::unix_path(&exe).ok_or("Couldn't find this exe on the Linux side")?;
    Ok(format!("sh \"{}\" \"{}\" ", quotable(script)?, quotable(exe)?))
}

/// Writes the script, with LF line endings (a Windows checkout may have made them CRLF).
fn write_script() -> Result<(), String> {
    let text = SCRIPT.replace("\r\n", "\n");
    let path = script();
    if std::fs::read_to_string(&path).is_ok_and(|t| t == text) {
        return Ok(());
    }
    std::fs::create_dir_all(crate::session::data_dir()).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("Couldn't write {}: {e}", path.display()))
}

/// A new version may change the script: write it again when "Open from Steam" wrote it before.
pub fn refresh() {
    if script().is_file() {
        let _ = write_script();
    }
}

/// The launch option without BL Launcher's part (`sh "…/bl-launcher-steam.sh" "…" `).
fn without_ours(option: &str) -> String {
    let mut s = option.to_string();
    while let Some(mark) = s.find(MARK) {
        let start = s[..mark].rfind("sh \"").unwrap_or(mark);
        let end = s[mark..].find("%command%").map_or(s.len(), |i| mark + i);
        s.replace_range(start..end, "");
    }
    s.trim().to_string()
}

/// Steam's launch option with `wrapper` right before %command% (other wrappers, environment
/// variables and game options keep their place), or without BL Launcher's part.
fn compose(existing: &str, wrapper: Option<&str>) -> String {
    let own = without_ours(existing);
    match (wrapper, own.find("%command%")) {
        (Some(w), Some(i)) => format!("{}{w}{}", &own[..i], &own[i..]),
        (Some(w), None) if own.is_empty() => format!("{w}%command%"),
        (Some(w), None) => format!("{w}%command% {own}"),
        // "%command% -x" means the same as "-x".
        (None, _) => match own.strip_prefix("%command%") {
            Some(rest) if !rest.contains("%command%") && (rest.is_empty() || rest.starts_with(char::is_whitespace)) => rest.trim().to_string(),
            _ => own,
        },
    }
}

/// True when `option` starts this copy of BL Launcher: through its managed script, or
/// through `bl-launcher-steam.sh` shipped next to the exe (docs/linux.md, Steam setup).
fn starts_this_copy(option: &str, managed: Option<&str>, exe: Option<&str>) -> bool {
    managed.is_some_and(|w| option.contains(w.trim_end()))
        || (option.contains(MARK) && exe.is_some_and(|e| option.contains(&format!("\"{e}\""))))
}

/// See super::steam_launch_status. `session`: Steam started this prefix's Wine (Play), so
/// closing Steam would close BL Launcher too.
pub fn status() -> Value {
    let Some(steam) = find() else { return json!({ "steam": false, "linux": true }) };
    let Some(file) = super::localconfig(&steam) else { return json!({ "steam": true, "account": false, "linux": true }) };
    let option = super::read_option(&file).unwrap_or_default();
    let managed = wrapper().ok();
    let exe = std::env::current_exe().ok().and_then(|p| wine::unix_path(&p));
    let on = starts_this_copy(&option, managed.as_deref(), exe.as_deref());
    if on {
        let _ = write_script();
    }
    json!({
        "steam": true, "account": true, "linux": true, "enabled": on,
        "otherPath": !on && option.contains(MARK),
        "option": option, "own": compose(&option, None),
        "running": running(), "session": in_steam_session(),
    })
}

/// See super::steam_launch_setup.
pub fn setup(enable: bool) -> Result<String, String> {
    let steam = find().ok_or("Steam for Linux not found")?;
    let file = super::localconfig(&steam).ok_or("No signed-in Steam account found")?;
    let wrapper = wrapper()?;
    let was_running = running();
    if was_running && in_steam_session() {
        return Err("Steam started BL Launcher, so closing Steam would close it too. Exit Steam, start BL Launcher outside Steam (docs/linux.md) and try again.".into());
    }
    if enable {
        write_script()?;
    }
    if was_running {
        if !stop_steam() {
            return Err("Steam didn't close; close it yourself and try again".into());
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    super::set_option(&file, |existing| compose(existing, enable.then_some(wrapper.as_str())))?;
    let done = super::done_message(enable);
    if was_running && !start_steam() {
        return Ok(format!("{done}. Steam didn't start again by itself: open it yourself."));
    }
    Ok(done.into())
}

fn wait_until(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The desktop session's variables, from wineserver's environment (/proc/self, see
/// in_steam_session). Wine's, Proton's and the game session's own (WINE*, LD_*,
/// STEAM_COMPAT_*, SteamAppId…) stay out: a Steam client started with them would pass them on
/// to every game it starts.
fn desktop_env() -> Vec<String> {
    const KEEP: [&str; 19] = [
        "HOME", "USER", "LOGNAME", "SHELL", "PATH", "LANG", "LANGUAGE", "DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY",
        "XDG_RUNTIME_DIR", "XDG_SESSION_TYPE", "XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP", "XDG_DATA_HOME",
        "XDG_CONFIG_HOME", "XDG_DATA_DIRS", "XDG_CONFIG_DIRS", "DBUS_SESSION_BUS_ADDRESS",
    ];
    wine::read("/proc/self/environ")
        .unwrap_or_default()
        .split('\0')
        .filter(|kv| kv.split_once('=').is_some_and(|(k, _)| KEEP.contains(&k) || k.starts_with("LC_")))
        .map(String::from)
        .collect()
}

/// Runs a host program with desktop_env only. `env` always starts, so success says nothing
/// about the program itself: callers check what it did.
fn host(argv: &[&str]) {
    let env = desktop_env();
    let mut full = vec!["env", "-i"];
    full.extend(env.iter().map(String::as_str));
    full.extend_from_slice(argv);
    let _ = wine::spawn(&full);
}

/// Asks the client to exit, like `steam.exe -shutdown` on Windows: with the host's `steam`
/// (inside Steam's runtime container, a stand-in that passes commands to the running client),
/// else with the desktop's steam:// handler.
fn stop_steam() -> bool {
    host(&["steam", "steam://exit"]);
    if wait_until(Duration::from_secs(15), || !running()) {
        return true;
    }
    host(&["xdg-open", "steam://exit"]);
    wait_until(Duration::from_secs(30), || !running())
}

/// The desktop portal's xdg-open, in Steam's runtime container (protontricks, Play). There
/// `steam` and the runtime's own `xdg-open` only pass steam:// commands to a running client.
const PORTAL_OPEN: &str = "/usr/libexec/flatpak-xdg-utils/xdg-open";

/// Starts the client again, like `steam.exe -silent` on Windows: from Steam's runtime container
/// through the desktop portal (the host's steam:// handler), else with the host's `steam`.
fn start_steam() -> bool {
    let attempts: &[&[&str]] = if wine::dos_path(PORTAL_OPEN).is_some_and(|p| p.is_file()) {
        &[&[PORTAL_OPEN, "steam://open/main"]]
    } else {
        &[&["steam", "-silent"], &["xdg-open", "steam://open/main"]]
    };
    attempts.iter().any(|argv| {
        host(argv);
        wait_until(Duration::from_secs(30), running)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OURS: &str = "sh \"/pfx/drive_c/users/steamuser/AppData/Local/com.bl.launcher.native/bl-launcher-steam.sh\" \"/games/bl-native.exe\" ";

    #[test]
    fn wrapper_goes_right_before_command() {
        assert_eq!(compose("", Some(OURS)), format!("{OURS}%command%"));
        assert_eq!(compose("-noBorder", Some(OURS)), format!("{OURS}%command% -noBorder"));
        let other = "/home/me/.local/bin/bf3-ea-app --steam-command %command%";
        assert_eq!(compose(other, Some(OURS)), format!("/home/me/.local/bin/bf3-ea-app --steam-command {OURS}%command%"));
        let env = "PROTON_LOG=1 %command% -noBorder";
        assert_eq!(compose(env, Some(OURS)), format!("PROTON_LOG=1 {OURS}%command% -noBorder"));
    }

    #[test]
    fn turning_it_off_restores_the_users_option() {
        for original in ["", "-noBorder", "/home/me/.local/bin/bf3-ea-app --steam-command %command%", "PROTON_LOG=1 %command% -noBorder"] {
            let on = compose(original, Some(OURS));
            assert_eq!(compose(&on, Some(OURS)), on, "applying twice changes nothing");
            assert_eq!(compose(&on, None), original, "{on}");
        }
    }

    #[test]
    fn another_copy_is_replaced() {
        let old = "sh \"/old/prefix/com.bl.launcher.native/bl-launcher-steam.sh\" \"/old/bl-native.exe\" %command% -noBorder";
        assert_eq!(compose(old, Some(OURS)), format!("{OURS}%command% -noBorder"));
        assert_eq!(compose(old, None), "-noBorder");
    }

    #[test]
    fn a_shipped_script_for_this_exe_counts_as_ours() {
        let exe = "/games/bl-launcher/bl-native.exe";
        let managed = format!("sh \"/pfx/bl-launcher-steam.sh\" \"{exe}\" ");
        let shipped = format!("sh \"/games/bl-launcher/bl-launcher-steam.sh\" \"{exe}\" ");
        assert!(starts_this_copy(&format!("{shipped}%command%"), None, Some(exe)));
        assert!(starts_this_copy(&format!("{managed}%command%"), Some(&managed), Some(exe)));
        assert!(!starts_this_copy(&format!("{shipped}%command%"), None, Some("/other/bl-native.exe")));
        assert!(!starts_this_copy("sh \"/x/bl-launcher-steam.sh\" \"/x/bl-native.exe\" %command%", None, None));
    }

    #[test]
    fn host_paths_must_be_quotable() {
        assert!(quotable("/games/BL Launcher/bl-native.exe".into()).is_ok());
        for bad in ["/a\"b", "/a$HOME", "/a`b`", "C:\\games", "relative/path"] {
            assert!(quotable(bad.into()).is_err(), "{bad}");
        }
    }
}
