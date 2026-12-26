//! "Play" in Steam opens BL Launcher (copy of the Tauri launcher's steam.rs).
//!
//! Steam runs Battlefield 3 (app 1238820) as `EASteamLauncher.exe steam2ea://launchgame/1238820?…`,
//! and every game start from Battlelog goes through the same command, with the game's
//! arguments in `cmdParamsBase64` (`-webMode MP -requestState …`). The Steam launch option
//! `"<bl-launcher.exe>" %command%` makes Steam start the launcher with that command:
//! - with game arguments (a server join, campaign, co-op): the original command is run
//!   unchanged and waited for, so joining works exactly as before;
//! - without (the user pressed Play): the launcher opens (or comes to the front) and this
//!   process exits at once, so Steam doesn't consider the game running.
//! The launch option lives in `<Steam>\userdata\<account>\config\localconfig.vdf`; Steam reads
//! it at start and rewrites it on exit, so it is edited while Steam is closed.
//! Under Wine/Proton the Steam client is the Linux one: see steam/linux.rs.

mod linux;

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

const APP_ID: &str = "1238820";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/* ---------- wrapper (runs before the app starts) ---------- */

/// Handles a start by Steam. Returns an exit code when this process must not open a window.
pub fn handle_args() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    // %command% puts the original executable right after ours.
    let cmd = args.iter().skip(1).position(|a| a.to_ascii_lowercase().ends_with(".exe") && Path::new(a).is_file())? + 1;
    let game_start = args[cmd..].iter().any(|a| {
        let l = a.to_ascii_lowercase();
        l.contains("webmode") || l.contains("requeststate")
    });
    if game_start {
        // A real game start (from Battlelog): pass it through untouched and wait like Steam expects.
        let status = Command::new(&args[cmd]).args(&args[cmd + 1..]).status();
        return Some(status.ok().and_then(|s| s.code()).unwrap_or(1));
    }
    // Play pressed in Steam: start (or focus, see single.rs) the launcher on its own.
    if let Ok(me) = std::env::current_exe() {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        let _ = Command::new(me).creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP).spawn();
    }
    Some(0)
}

/* ---------- VDF (Steam's text key/value format) ---------- */

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Value(String),
    Block(Vec<(String, Node)>),
}

fn parse(text: &str) -> Result<Vec<(String, Node)>, String> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                let mut s = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '\\' => match chars.next() {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some(o) => s.push(o),
                            None => break,
                        },
                        '"' => break,
                        o => s.push(o),
                    }
                }
                tokens.push(Some(s));
            }
            '{' => tokens.push(None),
            '}' => tokens.push(Some("\u{0}}".into())),
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    fn block(tokens: &[Option<String>], i: &mut usize, top: bool) -> Result<Vec<(String, Node)>, String> {
        let mut out = Vec::new();
        while *i < tokens.len() {
            match &tokens[*i] {
                Some(k) if k == "\u{0}}" => {
                    *i += 1;
                    return if top { Err("Unbalanced }".into()) } else { Ok(out) };
                }
                Some(k) => {
                    let key = k.clone();
                    *i += 1;
                    match tokens.get(*i) {
                        Some(None) => {
                            *i += 1;
                            out.push((key, Node::Block(block(tokens, i, false)?)));
                        }
                        Some(Some(v)) if v != "\u{0}}" => {
                            out.push((key, Node::Value(v.clone())));
                            *i += 1;
                        }
                        _ => return Err(format!("No value for {key}")),
                    }
                }
                None => return Err("Unexpected {".into()),
            }
        }
        if top { Ok(out) } else { Err("Missing }".into()) }
    }
    let mut i = 0;
    block(&tokens, &mut i, true)
}

fn write(nodes: &[(String, Node)], depth: usize, out: &mut String) {
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let tabs = "\t".repeat(depth);
    for (k, n) in nodes {
        match n {
            Node::Value(v) => out.push_str(&format!("{tabs}\"{}\"\t\t\"{}\"\n", esc(k), esc(v))),
            Node::Block(b) => {
                out.push_str(&format!("{tabs}\"{}\"\n{tabs}{{\n", esc(k)));
                write(b, depth + 1, out);
                out.push_str(&format!("{tabs}}}\n"));
            }
        }
    }
}

/// The block at `path` (keys compared case-insensitively), created when missing.
fn block_mut<'a>(nodes: &'a mut Vec<(String, Node)>, path: &[&str]) -> &'a mut Vec<(String, Node)> {
    let Some((first, rest)) = path.split_first() else { return nodes };
    let idx = match nodes.iter().position(|(k, n)| k.eq_ignore_ascii_case(first) && matches!(n, Node::Block(_))) {
        Some(i) => i,
        None => {
            nodes.push((first.to_string(), Node::Block(Vec::new())));
            nodes.len() - 1
        }
    };
    match &mut nodes[idx].1 {
        Node::Block(b) => block_mut(b, rest),
        Node::Value(_) => unreachable!(),
    }
}

/* ---------- launch option ---------- */

/// `"<launcher>" %command% <the user's own options>`; without our part when `exe` is None.
fn compose(existing: &str, exe: Option<&Path>) -> String {
    let own = user_options(existing);
    match exe {
        Some(e) => format!("\"{}\" %command%{}", e.display(), if own.is_empty() { String::new() } else { format!(" {own}") }),
        None => own,
    }
}

/// The user's options without our wrapper (`"…bl-launcher.exe" %command%`).
fn user_options(existing: &str) -> String {
    let t = existing.trim();
    if let Some(pos) = t.find("%command%") {
        let before = &t[..pos];
        let b = before.to_ascii_lowercase();
        if b.contains("bl-launcher") || b.contains("bl-native") {
            return t[pos + "%command%".len()..].trim().to_string();
        }
    }
    t.to_string()
}

fn steam_dir() -> Option<PathBuf> {
    use winreg::enums::HKEY_CURRENT_USER;
    let key = winreg::RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Valve\Steam").ok()?;
    let p: String = key.get_value("SteamPath").ok()?;
    let p = PathBuf::from(p.replace('/', "\\"));
    p.join("steam.exe").is_file().then_some(p)
}

pub fn steam_exe() -> Option<PathBuf> {
    steam_dir().map(|d| d.join("steam.exe"))
}

/// The signed-in (most recent) Steam account's localconfig.vdf. Newer clients no longer write
/// `MostRecent`; the latest `Timestamp` (sign-in time) picks the account then.
fn localconfig(steam: &Path) -> Option<PathBuf> {
    let users = std::fs::read_to_string(steam.join(r"config\loginusers.vdf")).ok()?;
    let tree = parse(&users).ok()?;
    let list = tree.iter().find(|(k, _)| k.eq_ignore_ascii_case("users"))?;
    let Node::Block(list) = &list.1 else { return None };
    let field = |n: &Node, name: &str| match n {
        Node::Block(b) => b.iter().find_map(|(k, v)| match v {
            Node::Value(v) if k.eq_ignore_ascii_case(name) => Some(v.clone()),
            _ => None,
        }),
        Node::Value(_) => None,
    };
    let recent = list
        .iter()
        .find(|(_, n)| field(n, "MostRecent").as_deref() == Some("1"))
        .or_else(|| list.iter().max_by_key(|(_, n)| field(n, "Timestamp").and_then(|t| t.parse::<u64>().ok()).unwrap_or(0)))?;
    let id64: u64 = recent.0.parse().ok()?;
    let account = id64.checked_sub(76_561_197_960_265_728)?;
    let f = steam.join(format!(r"userdata\{account}\config\localconfig.vdf"));
    f.is_file().then_some(f)
}

fn read_option(file: &Path) -> Result<String, String> {
    let mut tree = parse(&std::fs::read_to_string(file).map_err(|e| e.to_string())?)?;
    let app = block_mut(&mut tree, &["UserLocalConfigStore", "Software", "Valve", "Steam", "apps", APP_ID]);
    Ok(app
        .iter()
        .find_map(|(k, n)| match n {
            Node::Value(v) if k.eq_ignore_ascii_case("LaunchOptions") => Some(v.clone()),
            _ => None,
        })
        .unwrap_or_default())
}

fn steam_running() -> bool {
    use std::os::windows::process::CommandExt;
    Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq steam.exe", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains("steam.exe"))
}

/// Steam's state for Settings: `steam`, `account`, `enabled`, `otherPath` (Steam starts another
/// copy), `option` (the whole launch option), `own` (the user's part of it), `running`; with the
/// Linux client also `linux` and `session` (see linux::status).
pub fn steam_launch_status() -> Value {
    if !crate::instance::steam_allowed() {
        return json!({ "steam": false, "non_steam": true, "linux": crate::wine::active() });
    }
    if crate::wine::active() {
        return linux::status();
    }
    let exe = std::env::current_exe().ok();
    let Some(steam) = steam_dir() else { return json!({ "steam": false }) };
    let Some(file) = localconfig(&steam) else { return json!({ "steam": true, "account": false }) };
    let option = read_option(&file).unwrap_or_default();
    let on = exe.as_ref().is_some_and(|e| option.to_ascii_lowercase().contains(&e.to_string_lossy().to_ascii_lowercase()));
    json!({
        "steam": true, "account": true, "enabled": on,
        "otherPath": !on && (option.to_ascii_lowercase().contains("bl-launcher") || option.to_ascii_lowercase().contains("bl-native")),
        "option": option, "own": user_options(&option), "running": steam_running(),
    })
}

/// Turns "Play opens BL Launcher" on or off. Closes Steam first (it rewrites the file on exit),
/// keeps a backup, and starts Steam again. Ok: what to tell the user.
pub fn steam_launch_setup(enable: bool) -> Result<String, String> {
    if !crate::instance::steam_allowed() {
        return Err("Open from Steam only applies to the Steam copy of Battlefield 3.".into());
    }
    if crate::wine::active() {
        return linux::setup(enable);
    }
    let steam = steam_dir().ok_or("Steam isn't installed")?;
    let file = localconfig(&steam).ok_or("No signed-in Steam account found")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let was_running = steam_running();
    if was_running {
        let _ = Command::new(steam.join("steam.exe")).arg("-shutdown").spawn();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(40);
        while steam_running() {
            if std::time::Instant::now() > deadline {
                return Err("Steam didn't close; close it yourself and try again".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    set_option(&file, |existing| compose(existing, enable.then_some(exe.as_path())))?;
    if was_running {
        let _ = Command::new(steam.join("steam.exe")).arg("-silent").spawn();
    }
    Ok(done_message(enable).into())
}

/// Under Wine: keeps the Linux "Open from Steam" script current after an update.
pub fn after_start() {
    if crate::wine::active() && crate::instance::steam_allowed() {
        linux::refresh();
    }
}

fn done_message(enable: bool) -> &'static str {
    if enable { "Play in Steam now opens BL Launcher" } else { "Steam opens Battlefield 3 normally again" }
}

/// Replaces BF3's launch option in localconfig.vdf with `f(current option)` (Steam must be
/// closed). The first change keeps a backup next to it.
fn set_option(file: &Path, f: impl FnOnce(&str) -> String) -> Result<(), String> {
    let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    let mut tree = parse(&text)?;
    let backup = file.with_extension("vdf.bl-backup");
    if !backup.is_file() {
        std::fs::copy(file, &backup).map_err(|e| format!("Couldn't back up Steam's settings: {e}"))?;
    }
    {
        let app = block_mut(&mut tree, &["UserLocalConfigStore", "Software", "Valve", "Steam", "apps", APP_ID]);
        let existing = app
            .iter()
            .find_map(|(k, n)| match n {
                Node::Value(v) if k.eq_ignore_ascii_case("LaunchOptions") => Some(v.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let value = f(&existing);
        app.retain(|(k, _)| !k.eq_ignore_ascii_case("LaunchOptions"));
        if !value.is_empty() {
            app.push(("LaunchOptions".into(), Node::Value(value)));
        }
    }
    let mut out = String::new();
    write(&tree, 0, &mut out);
    let tmp = file.with_extension("vdf.bl-tmp");
    std::fs::write(&tmp, out).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, file).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\"UserLocalConfigStore\"\n{\n\t\"Software\"\n\t{\n\t\t\"Valve\"\n\t\t{\n\t\t\t\"Steam\"\n\t\t\t{\n\t\t\t\t\"apps\"\n\t\t\t\t{\n\t\t\t\t\t\"1238820\"\n\t\t\t\t\t{\n\t\t\t\t\t\t\"Playtime\"\t\t\"331\"\n\t\t\t\t\t\t\"LaunchOptions\"\t\t\"-noBorder\"\n\t\t\t\t\t}\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n\t\"x\"\t\t\"a \\\"q\\\" b\"\n}\n";

    #[test]
    fn vdf_round_trip() {
        let tree = parse(SAMPLE).unwrap();
        let mut out = String::new();
        write(&tree, 0, &mut out);
        assert_eq!(parse(&out).unwrap(), tree);
        assert_eq!(out, SAMPLE);
    }

    /// BL_VDF=<path> cargo test real_file_round_trip -- --ignored (reads only).
    #[test]
    #[ignore]
    fn real_file_round_trip() {
        let path = std::env::var("BL_VDF").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let tree = parse(&text).unwrap();
        let mut out = String::new();
        write(&tree, 0, &mut out);
        assert_eq!(parse(&out).unwrap(), tree);
        assert_eq!(out.replace("
", "
"), text.replace("
", "
"), "byte-identical");
        let mut t2 = tree.clone();
        let app = block_mut(&mut t2, &["UserLocalConfigStore", "Software", "Valve", "Steam", "apps", APP_ID]);
        println!("options: {:?}", app.iter().find(|(k, _)| k == "LaunchOptions"));
    }

    #[test]
    fn launch_option_keeps_user_options() {
        let exe = Path::new(r"C:\Games\bl-launcher.exe");
        let on = compose("-noBorder", Some(exe));
        assert_eq!(on, "\"C:\\Games\\bl-launcher.exe\" %command% -noBorder");
        assert_eq!(compose(&on, Some(exe)), on, "applying twice changes nothing");
        assert_eq!(compose(&on, None), "-noBorder", "turning it off restores the user's options");
        assert_eq!(compose("", None), "");
    }
}
