//! fun-bots (github.com/Joe91/fun-bots): a Venice Unleashed mod that adds bots to the server.
//! The launcher installs the latest release into `<instance>\Admin\Mods\fun-bots`, turns it on
//! or off through `Admin\ModList.txt`, and writes the host's bot settings into the mod's
//! `ext\Shared\Config.lua` before the server starts.
//! Settings saved in-game (F12 menu) live in the mod's `mod.db` and take precedence; an update
//! keeps that file.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

const REPO: &str = "Joe91/fun-bots";
const MOD_DIR: &str = "fun-bots";

fn mods_dir(app: &AppHandle) -> Option<PathBuf> {
    app.path().document_dir().ok().map(|d| d.join(r"Battlefield 3\Server\Admin\Mods"))
}

fn installed_version(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("mod.json")).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    v["Version"].as_str().map(String::from)
}

/* ---------- ModList.txt ---------- */

fn modlist(app: &AppHandle) -> Option<PathBuf> {
    mods_dir(app).map(|m| m.parent().unwrap().join("ModList.txt"))
}

/// Adds or removes the fun-bots line, keeping the user's other mods.
pub fn set_enabled(app: &AppHandle, on: bool) -> Result<(), String> {
    let path = modlist(app).ok_or("Documents folder not found")?;
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> = text.lines().map(String::from).filter(|l| !l.trim().eq_ignore_ascii_case(MOD_DIR)).collect();
    if on {
        lines.push(MOD_DIR.into());
    }
    let body = lines.iter().filter(|l| !l.trim().is_empty()).cloned().collect::<Vec<_>>().join("\r\n");
    std::fs::write(&path, if body.is_empty() { String::new() } else { body + "\r\n" }).map_err(|e| e.to_string())
}

fn enabled(app: &AppHandle) -> bool {
    modlist(app)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_some_and(|t| t.lines().any(|l| l.trim().eq_ignore_ascii_case(MOD_DIR)))
}

/* ---------- Config.lua ---------- */

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct BotOptions {
    pub count: u32,
    /// fill | fixed | balanced
    pub mode: String,
    /// easy | normal | hard | expert
    pub difficulty: String,
    /// VU player names allowed to use the in-game fun-bots menu (F12).
    #[serde(default)]
    pub admins: Vec<String>,
}

fn valid_player_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 32 && n.chars().all(|c| c.is_ascii_alphanumeric() || "_-. ".contains(c))
}

/// fun-bots checks permissions by player name against its own database (mod.db, table
/// FB_Permissions, read once when the server starts); '*' allows everything, including the
/// F12 menu. Existing entries are kept.
pub fn grant_admins(app: &AppHandle, names: &[String]) -> Result<(), String> {
    let names: Vec<&String> = names.iter().filter(|n| valid_player_name(n.trim())).collect();
    if names.is_empty() {
        return Ok(());
    }
    let db = mods_dir(app).ok_or("Documents folder not found")?.join(MOD_DIR).join("mod.db");
    let conn = rusqlite::Connection::open(&db).map_err(|e| format!("Couldn't open fun-bots' database: {e}"))?;
    conn.execute_batch("CREATE TABLE IF NOT EXISTS FB_Permissions (GUID TEXT, PlayerName TEXT, Value TEXT, Time DATETIME)")
        .map_err(|e| e.to_string())?;
    for n in names {
        let n = n.trim();
        let exists: bool = conn
            .query_row("SELECT 1 FROM FB_Permissions WHERE PlayerName = ?1 AND Value = '*' LIMIT 1", [n], |_| Ok(true))
            .unwrap_or(false);
        if !exists {
            conn.execute(
                "INSERT INTO FB_Permissions (GUID, PlayerName, Value, Time) VALUES ('0', ?1, '*', datetime('now', 'localtime'))",
                [n],
            )
            .map_err(|e| format!("Couldn't save fun-bots permissions: {e}"))?;
        }
    }
    Ok(())
}

/// Sets `Key = value,` in Config.lua (the value runs up to the first comma; values in this
/// file never contain one). Returns false when the key isn't there.
fn set_key(lines: &mut [String], key: &str, value: &str) -> bool {
    for l in lines.iter_mut() {
        let trimmed = l.trim_start();
        let Some(rest) = trimmed.strip_prefix(key) else { continue };
        let rest = rest.trim_start();
        if !rest.starts_with('=') {
            continue;
        }
        let indent = &l[..l.len() - trimmed.len()];
        let Some(comma) = rest.find(',') else { continue };
        *l = format!("{indent}{key} = {value}{}", &rest[comma..]);
        return true;
    }
    false
}

pub fn apply(app: &AppHandle, opts: &BotOptions) -> Result<(), String> {
    let dir = mods_dir(app).ok_or("Documents folder not found")?.join(MOD_DIR);
    let path = dir.join(r"ext\Shared\Config.lua");
    let text = std::fs::read_to_string(&path).map_err(|_| "fun-bots isn't installed; install it in the Bots section first".to_string())?;
    let mode = match opts.mode.as_str() {
        "fixed" => "SpawnModes.fixed_number",
        "balanced" => "SpawnModes.balanced_teams",
        _ => "SpawnModes.keep_playercount",
    };
    let (aim, sniper, support) = match opts.difficulty.as_str() {
        "easy" => ("10.0", "5.0", "12.0"),
        "hard" => ("3.0", "1.5", "4.0"),
        "expert" => ("1.0", "0.5", "2.0"),
        _ => ("6.0", "3.0", "8.0"),
    };
    let count = opts.count.min(64).to_string();
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    for (k, v) in [
        ("SpawnMode", mode),
        ("InitNumberOfBots", count.as_str()),
        ("SpawnInBothTeams", "true"),
        ("BotAimError", aim),
        ("BotSniperAimError", sniper),
        ("BotSupportAimError", support),
    ] {
        if !set_key(&mut lines, k, v) {
            return Err(format!("fun-bots' Config.lua has no {k}; this version isn't supported"));
        }
    }
    std::fs::write(&path, lines.join("\n") + "\n").map_err(|e| e.to_string())?;
    grant_admins(app, &opts.admins)
}

/* ---------- commands ---------- */

#[tauri::command]
pub fn vu_bots_status(app: AppHandle) -> Value {
    let dir = mods_dir(&app).map(|m| m.join(MOD_DIR));
    let version = dir.as_deref().and_then(installed_version);
    json!({ "installed": version.is_some(), "version": version, "enabled": enabled(&app) })
}

/// Downloads the latest fun-bots release (about 120 MB) and installs or updates it.
/// Progress goes to the window as `bots` events.
#[tauri::command]
pub async fn vu_bots_install(app: AppHandle) -> Result<String, String> {
    let emit = |stage: &str, extra: Value| {
        let mut v = json!({ "stage": stage });
        if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        let _ = app.emit("bots", v);
    };
    let mods = mods_dir(&app).ok_or("Documents folder not found")?;
    std::fs::create_dir_all(&mods).map_err(|e| e.to_string())?;
    // A big download: no overall timeout, only for connecting.
    let http = reqwest::Client::builder()
        .user_agent("BLLauncher")
        .connect_timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;

    emit("checking", json!({}));
    let rel: Value = http
        .get(format!("https://api.github.com/repos/{REPO}/releases/latest"))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Couldn't reach GitHub: {e}"))?
        .json()
        .await
        .map_err(|e| format!("Couldn't read GitHub's reply: {e}"))?;
    let tag = rel["tag_name"].as_str().ok_or("GitHub returned no fun-bots release")?.to_string();
    if !tag.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        return Err("Unexpected release name".into());
    }
    let url = format!("https://codeload.github.com/{REPO}/legacy.zip/refs/tags/{tag}");

    let work = app.path().app_cache_dir().map_err(|e| e.to_string())?.join("fun-bots");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let zip = work.join("fun-bots.zip");
    let mut resp = http.get(&url).send().await.map_err(|e| format!("Download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Download failed: {}", resp.status()));
    }
    let total = resp.content_length().unwrap_or(0);
    let mut file = std::fs::File::create(&zip).map_err(|e| e.to_string())?;
    let (mut done, mut last) = (0u64, 0u64);
    while let Some(chunk) = resp.chunk().await.map_err(|e| format!("Download failed: {e}"))? {
        use std::io::Write;
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        done += chunk.len() as u64;
        if done - last > 2_000_000 {
            last = done;
            emit("download", json!({ "done": done, "total": total }));
        }
        if done > 600_000_000 {
            return Err("The download is unexpectedly large".into());
        }
    }
    drop(file);

    // Windows' own tar extracts zip files, much faster than PowerShell's Expand-Archive.
    emit("extract", json!({}));
    let out = work.join("x");
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let tar = std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join(r"System32\tar.exe")).unwrap_or_else(|| "tar.exe".into());
    let (zip2, out2) = (zip.clone(), out.clone());
    let status = tauri::async_runtime::spawn_blocking(move || {
        use std::os::windows::process::CommandExt;
        std::process::Command::new(tar).arg("-xf").arg(&zip2).arg("-C").arg(&out2).creation_flags(0x0800_0000).status()
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("Couldn't extract fun-bots: {e}"))?;
    if !status.success() {
        return Err("Couldn't extract fun-bots".into());
    }
    let top = std::fs::read_dir(&out)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| p.join("mod.json").is_file())
        .ok_or("The download doesn't look like fun-bots (no mod.json)")?;

    // Replace the installed copy; keep in-game saved settings (mod.db).
    let dest = mods.join(MOD_DIR);
    let saved_db = dest.join("mod.db");
    if saved_db.is_file() {
        let _ = std::fs::copy(&saved_db, top.join("mod.db"));
    }
    if dest.exists() {
        std::fs::remove_dir_all(&dest).map_err(|e| format!("Couldn't replace the old fun-bots folder (is the server running?): {e}"))?;
    }
    std::fs::rename(&top, &dest).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&work);
    let version = installed_version(&dest).unwrap_or(tag);
    emit("done", json!({ "version": version }));
    Ok(version)
}

#[cfg(test)]
mod tests {
    use super::set_key;

    #[test]
    fn config_keys_keep_comments() {
        let mut l = vec![
            "\tSpawnMode = SpawnModes.balanced_teams,\t-- Mode the bots spawn with ".to_string(),
            "\tInitNumberOfBots = 20,\t\t\t\t-- Bots for spawnmode ".to_string(),
            "\tSpawnModeX = 1,".to_string(),
        ];
        assert!(set_key(&mut l, "SpawnMode", "SpawnModes.keep_playercount"));
        assert!(set_key(&mut l, "InitNumberOfBots", "12"));
        assert_eq!(l[0], "\tSpawnMode = SpawnModes.keep_playercount,\t-- Mode the bots spawn with ");
        assert_eq!(l[1], "\tInitNumberOfBots = 12,\t\t\t\t-- Bots for spawnmode ");
        assert!(!set_key(&mut l, "Missing", "1"));
    }

    #[test]
    fn player_names() {
        assert!(super::valid_player_name("player_one") && super::valid_player_name("PlayerTwo") && super::valid_player_name("Bree_Arnold"));
        assert!(!super::valid_player_name("") && !super::valid_player_name("a'; DROP TABLE x;--"));
    }
}
