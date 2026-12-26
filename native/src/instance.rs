//! Game instances: one Battlefield 3 copy (plus its EA App offer / Wine prefix).
//!
//! A launcher can see several copies of Battlefield 3: a Steam copy, one or more EA Play /
//! EA App installs, a folder the user picked, or a copy inside the current Lutris/Proton
//! prefix. The selected instance is the source of truth for the game folder, the Steam-only
//! integration and the EA App offer used to launch the game.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::session;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Steam,
    EaPlay,
    Manual,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Steam => "Steam",
            Source::EaPlay => "EA Play",
            Source::Manual => "Manual",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Host {
    Windows,
    SteamProton,
    LutrisWine,
    GenericWine,
}

impl Host {
    pub fn label(self) -> &'static str {
        match self {
            Host::Windows => "Windows",
            Host::SteamProton => "Steam / Proton",
            Host::LutrisWine => "Lutris / Wine",
            Host::GenericWine => "Wine",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instance {
    pub id: String,
    pub name: String,
    pub source: Source,
    pub game_dir: String,
    #[serde(default)]
    pub prefix: Option<String>,
    #[serde(default)]
    pub offer_id: Option<String>,
    #[serde(default)]
    pub account_label: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    selected: Option<String>,
    #[serde(default)]
    instances: Vec<Instance>,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub instances: Vec<Instance>,
    pub selected: Option<String>,
    pub host: Host,
}

impl Snapshot {
    pub fn selected_instance(&self) -> Option<&Instance> {
        let id = self.selected.as_deref()?;
        self.instances.iter().find(|i| i.id == id)
    }
}

/// Serialises store reads/writes and initial discovery across the UI/background threads.
static LOCK: Mutex<()> = Mutex::new(());

fn store_file() -> PathBuf {
    session::data_dir().join("instances.json")
}

fn legacy_settings_file() -> PathBuf {
    session::data_dir().join("settings.json")
}

fn load_store() -> Option<Store> {
    let text = std::fs::read_to_string(store_file()).ok()?;
    let mut s: Store = serde_json::from_str(&text).ok()?;
    if s.version == 0 {
        s.version = 1;
    }
    Some(s)
}

fn save_store(store: &Store) {
    let _ = std::fs::create_dir_all(session::data_dir());
    if let Ok(text) = serde_json::to_string_pretty(store) {
        let _ = std::fs::write(store_file(), text);
    }
}

/// Lower-case path key used to compare folders across Windows/Wine spelling differences.
pub fn path_key(path: &str) -> String {
    let mut s = path.trim().trim_matches('"').replace('/', "\\");
    if s.starts_with('\\') && !s.starts_with("\\\\") {
        s = format!("z:{s}");
    }
    if s.starts_with(r"\\?\") {
        s = s[4..].to_string();
    }
    s.trim_end_matches('\\').to_ascii_lowercase()
}

fn same_dir(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && path_key(a) == path_key(b)
}

fn valid_dir(dir: &str) -> bool {
    !dir.trim().is_empty() && Path::new(dir).join("bf3.exe").is_file()
}

/// Directory spelling stored in the instance list (Windows path, no trailing slash).
fn clean_dir(dir: &str) -> Option<String> {
    let s = dir.trim().trim_matches('"').trim_end_matches(['\\', '/']);
    if s.is_empty() {
        return None;
    }
    let s = if s.starts_with('/') {
        crate::wine::dos_path(s)?.to_string_lossy().into_owned()
    } else {
        s.to_string()
    };
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s).trim_end_matches(['\\', '/']).to_string();
    (!s.is_empty()).then_some(s)
}

/// Host path of the current Wine prefix, when there is one.
pub fn current_prefix() -> Option<String> {
    let v = std::env::var("WINEPREFIX").ok()?;
    let v = v.trim();
    (!v.is_empty()).then(|| v.trim_end_matches('/').to_string())
}

fn prefix_key(p: &str) -> String {
    p.trim().trim_end_matches('/').to_ascii_lowercase()
}

fn same_prefix(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => prefix_key(a) == prefix_key(b),
        (None, None) => true,
        _ => false,
    }
}

pub fn is_steam_path(dir: &str) -> bool {
    dir.replace('/', "\\").to_ascii_lowercase().contains(r"\steamapps\common\")
}

/// Host/runtime classification for display and Steam-only UI gating.
pub fn host() -> Host {
    if !crate::wine::active() {
        return Host::Windows;
    }
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    let steam_env = env("STEAM_COMPAT_DATA_PATH").is_some()
        || env("STEAM_COMPAT_CLIENT_INSTALL_PATH").is_some()
        || env("STEAM_COMPAT_TOOL_PATHS").is_some()
        || env("STEAM_COMPAT_APP_ID").is_some()
        || env("WINEPREFIX").is_some_and(|p| p.to_ascii_lowercase().contains("compatdata"))
        || ancestor_has("SteamLaunch");
    let lutris_env = std::env::vars().any(|(k, v)| {
        k.starts_with("LUTRIS_")
            || (k == "WINE" && v.to_ascii_lowercase().contains("lutris"))
            || (k == "WINEPREFIX" && v.to_ascii_lowercase().contains("lutris"))
    }) || ancestor_has("lutris");
    if lutris_env && !steam_env {
        Host::LutrisWine
    } else if steam_env {
        Host::SteamProton
    } else {
        Host::GenericWine
    }
}

/// Whether the process tree contains `needle` in a cmdline or process name.
fn ancestor_has(needle: &str) -> bool {
    if !crate::wine::active() {
        return false;
    }
    let mut pid = "self".to_string();
    for _ in 0..64 {
        if crate::wine::read(&format!("/proc/{pid}/cmdline")).is_some_and(|c| c.split('\0').any(|a| a == needle))
            || crate::wine::read(&format!("/proc/{pid}/comm")).is_some_and(|c| c.trim() == needle)
        {
            return true;
        }
        let Some(stat) = crate::wine::read(&format!("/proc/{pid}/stat")) else { return false };
        match stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(1)) {
            Some(ppid) if ppid != "0" && ppid != "1" => pid = ppid.to_string(),
            _ => return false,
        }
    }
    false
}

fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn make_id(game_dir: &str, prefix: Option<&str>) -> String {
    let key = format!("{}|{}", path_key(game_dir), prefix.map(prefix_key).unwrap_or_default());
    format!("{:016x}", fnv1a(&key))
}

fn name_for(source: Source, game_dir: &str) -> String {
    let base = match source {
        Source::Steam => "Battlefield 3 (Steam)",
        Source::EaPlay => "Battlefield 3 (EA Play)",
        Source::Manual => "Battlefield 3 (Manual)",
    };
    if source == Source::Manual {
        let folder = Path::new(game_dir).file_name().and_then(|n| n.to_str()).unwrap_or("folder");
        format!("{base} — {folder}")
    } else {
        base.to_string()
    }
}

fn classify(dir: &str) -> Source {
    if is_steam_path(dir) {
        Source::Steam
    } else {
        Source::EaPlay
    }
}

/// EA App offers can expose the install folder the registry doesn't know about. Also keep
/// offers without a path as a fallback hint when only one installed BASE_GAME exists.
fn ea_offer_candidates() -> (Vec<(String, String)>, Option<String>) {
    let Some(offers) = crate::game::offers(Duration::from_millis(900)) else { return (Vec::new(), None) };
    let installed: Vec<_> = offers
        .iter()
        .filter(|o| o.content_type == "BASE_GAME" && o.state == "INSTALLED" && o.play_state != "NOT_PLAYABLE")
        .collect();
    let mut out = Vec::new();
    for o in &installed {
        if let Some(dir) = o.install_dir.as_deref().and_then(clean_dir) {
            if valid_dir(&dir) {
                out.push((dir, o.id.clone()));
            }
        }
    }
    let only = if installed.len() == 1 { Some(installed[0].id.clone()) } else { None };
    (out, only)
}

/// Best-effort Lutris game configs in the current prefix. Lutris stores YAML files under
/// ~/.config/lutris/games; we only read the simple scalar fields we need.
fn lutris_candidates() -> Vec<String> {
    if !crate::wine::active() {
        return Vec::new();
    }
    let Some(home) = crate::wine::home() else { return Vec::new() };
    let Some(dir) = crate::wine::dos_path(&format!("{home}/.config/lutris/games")) else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let current = current_prefix();
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("yml") && path.extension().and_then(|e| e.to_str()) != Some("yaml") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let mut prefix: Option<String> = None;
        let mut exe: Option<String> = None;
        for line in text.lines() {
            let t = line.trim().trim_start_matches('-').trim();
            let Some((k, v)) = t.split_once(':') else { continue };
            let v = v.trim().trim_matches('"').trim_matches('\'').trim();
            if v.is_empty() {
                continue;
            }
            match k.trim() {
                "prefix" | "wineprefix" => prefix = Some(v.to_string()),
                "exe" => exe = Some(v.to_string()),
                _ => {}
            }
        }
        let matches_prefix = match (&current, &prefix) {
            (Some(cur), Some(p)) => prefix_key(cur) == prefix_key(p) || same_dir(cur, p),
            (None, _) => true,
            _ => false,
        };
        if !matches_prefix {
            continue;
        }
        if let Some(exe) = exe {
            let dos = clean_dir(&exe);
            if let Some(dos) = dos {
                if let Some(parent) = Path::new(&dos).parent() {
                    let p = parent.to_string_lossy().into_owned();
                    if valid_dir(&p) {
                        out.push(p);
                    }
                }
            }
        }
    }
    out
}

fn discovered() -> Vec<Instance> {
    let prefix = current_prefix();
    let (offer_dirs, only_offer) = ea_offer_candidates();
    let offer_by_dir: Vec<(String, String)> = offer_dirs.iter().map(|(d, id)| (path_key(d), id.clone())).collect();
    let mut candidates: Vec<(String, Option<String>)> = Vec::new();
    let mut push = |dir: String, offer: Option<String>| {
        let Some(dir) = clean_dir(&dir) else { return };
        if !valid_dir(&dir) {
            return;
        }
        let key = path_key(&dir);
        if let Some((_, existing_offer)) = candidates.iter_mut().find(|(d, _)| path_key(d) == key) {
            if existing_offer.is_none() {
                *existing_offer = offer;
            }
            return;
        }
        candidates.push((dir, offer));
    };

    for p in crate::tools::registry_candidates() {
        push(p.to_string_lossy().into_owned(), None);
    }
    for p in crate::tools::steam_candidates() {
        push(p.to_string_lossy().into_owned(), None);
    }
    for (dir, id) in &offer_dirs {
        push(dir.clone(), Some(id.clone()));
    }
    for p in crate::tools::conventional_candidates() {
        push(p.to_string_lossy().into_owned(), None);
    }
    for dir in lutris_candidates() {
        push(dir, None);
    }

    // Attach an EA offer ID to EA Play candidates whose folder the offer API didn't name.
    let ea_count = candidates.iter().filter(|(dir, _)| classify(dir) == Source::EaPlay).count();
    let mut out = Vec::new();
    for (dir, offer) in candidates {
        let source = classify(&dir);
        let key = path_key(&dir);
        let offer_id = offer
            .or_else(|| offer_by_dir.iter().find(|(k, _)| *k == key).map(|(_, id)| id.clone()))
            .or_else(|| if source == Source::EaPlay && ea_count == 1 { only_offer.clone() } else { None });
        out.push(Instance {
            id: make_id(&dir, prefix.as_deref()),
            name: name_for(source, &dir),
            source,
            game_dir: dir,
            prefix: prefix.clone(),
            offer_id,
            account_label: None,
        });
    }
    out
}

fn merge(existing: &Store, found: Vec<Instance>) -> Store {
    let mut out: Vec<Instance> = Vec::new();
    for mut inst in found {
        let key = format!("{}|{}", path_key(&inst.game_dir), inst.prefix.as_deref().map(prefix_key).unwrap_or_default());
        if let Some(old) = existing.instances.iter().find(|i| {
            format!("{}|{}", path_key(&i.game_dir), i.prefix.as_deref().map(prefix_key).unwrap_or_default()) == key
        }) {
            inst.id = old.id.clone();
            inst.account_label = old.account_label.clone();
            if inst.offer_id.is_none() {
                inst.offer_id = old.offer_id.clone();
            }
        }
        out.push(inst);
    }
    // Keep manually added instances that discovery doesn't know about (including invalid
    // folders, so the UI can show the error and let the user fix it).
    for old in &existing.instances {
        if old.source != Source::Manual {
            continue;
        }
        let exists = out.iter().any(|i| {
            path_key(&i.game_dir) == path_key(&old.game_dir)
                && i.prefix.as_deref().map(prefix_key) == old.prefix.as_deref().map(prefix_key)
        });
        if !exists {
            out.push(old.clone());
        }
    }
    let selected = existing
        .selected
        .as_ref()
        .filter(|id| out.iter().any(|i| &i.id == *id))
        .cloned()
        .or_else(|| out.first().map(|i| i.id.clone()));
    Store { version: 1, selected, instances: out }
}

/// Migrate the old `settings.json` `gameDir` value the first time instances are created.
fn migrate_legacy() -> Option<Instance> {
    let text = std::fs::read_to_string(legacy_settings_file()).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let dir = v["gameDir"].as_str()?.trim();
    if dir.is_empty() {
        return None;
    }
    let dir = clean_dir(dir)?;
    let prefix = current_prefix();
    let source = classify(&dir);
    Some(Instance {
        id: make_id(&dir, prefix.as_deref()),
        name: name_for(source, &dir),
        source,
        game_dir: dir,
        prefix,
        offer_id: None,
        account_label: None,
    })
}

/// Loads the store, running discovery on first use if there is none yet.
fn load_or_init() -> Store {
    if let Some(mut store) = load_store() {
        if store.selected.as_ref().is_none_or(|id| !store.instances.iter().any(|i| &i.id == id)) {
            store.selected = store.instances.first().map(|i| i.id.clone());
        }
        return store;
    }
    let mut store = Store { version: 1, selected: None, instances: discovered() };
    if let Some(legacy) = migrate_legacy() {
        if !store.instances.iter().any(|i| same_dir(&i.game_dir, &legacy.game_dir)) {
            store.instances.insert(0, legacy.clone());
        }
        store.selected = Some(legacy.id);
    }
    if store.selected.is_none() {
        store.selected = store.instances.first().map(|i| i.id.clone());
    }
    save_store(&store);
    store
}

fn select_id_locked(store: &mut Store, id: &str) -> Result<(), String> {
    if !store.instances.iter().any(|i| i.id == id) {
        return Err(format!("Unknown game instance: {id}"));
    }
    store.selected = Some(id.to_string());
    save_store(store);
    Ok(())
}

/// The selected instance. Loads/discovers the instance list on first use.
pub fn current() -> Option<Instance> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let store = load_or_init();
    let id = store.selected.as_deref()?;
    store.instances.iter().find(|i| i.id == id).cloned()
}

/// The selected instance's game folder, for the tools/join paths that take `Option<String>`.
pub fn current_dir() -> Option<String> {
    current().map(|i| i.game_dir)
}

pub fn current_source() -> Option<Source> {
    current().map(|i| i.source)
}

/// Open from Steam only applies to Steam copies; non-Steam/Lutris instances hide it.
pub fn steam_allowed() -> bool {
    current().map_or(true, |i| i.source == Source::Steam)
}

pub fn source_for_dir(dir: Option<&str>) -> Source {
    match dir {
        Some(d) if is_steam_path(d) => Source::Steam,
        Some(_) => Source::EaPlay,
        None => current_source().unwrap_or(Source::Manual),
    }
}

/// A snapshot for the Settings page (never triggers discovery after first use).
pub fn snapshot() -> Snapshot {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let store = load_or_init();
    Snapshot { instances: store.instances, selected: store.selected, host: host() }
}

/// Rescan all known sources and merge the result with saved manual instances.
pub fn refresh() -> Snapshot {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let existing = load_store().unwrap_or_else(|| {
        let mut s = Store { version: 1, selected: None, instances: Vec::new() };
        if let Some(legacy) = migrate_legacy() {
            s.selected = Some(legacy.id.clone());
            s.instances.push(legacy);
        }
        s
    });
    let store = merge(&existing, discovered());
    save_store(&store);
    Snapshot { instances: store.instances, selected: store.selected, host: host() }
}

pub fn select(id: &str) -> Result<(), String> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = load_or_init();
    select_id_locked(&mut store, id)
}

/// Select the instance belonging to a prefix (CLI `--prefix`).
pub fn select_prefix(prefix: &str) -> Result<(), String> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = load_or_init();
    let key = prefix_key(prefix);
    let id = store
        .instances
        .iter()
        .find(|i| i.prefix.as_deref().is_some_and(|p| prefix_key(p) == key || same_dir(p, prefix)))
        .map(|i| i.id.clone())
        .ok_or_else(|| format!("No game instance is configured for prefix {prefix}"))?;
    select_id_locked(&mut store, &id)
}

/// Save/select a manual folder (Settings "Use" and CLI `--dir`).
pub fn set_manual_dir(dir: &str) -> Result<(), String> {
    let dir = clean_dir(dir).ok_or("Enter a Battlefield 3 folder")?;
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = load_or_init();
    let prefix = current_prefix();
    if let Some(existing) = store
        .instances
        .iter()
        .find(|i| same_dir(&i.game_dir, &dir) && same_prefix(i.prefix.as_deref(), prefix.as_deref()))
        .cloned()
    {
        return select_id_locked(&mut store, &existing.id);
    }
    let source = classify(&dir);
    let inst = Instance {
        id: make_id(&dir, prefix.as_deref()),
        name: name_for(source, &dir),
        source,
        game_dir: dir,
        prefix,
        offer_id: None,
        account_label: None,
    };
    let prefix_after = inst.prefix.clone();
    if !store
        .instances
        .iter()
        .any(|i| same_dir(&i.game_dir, &inst.game_dir) && same_prefix(i.prefix.as_deref(), prefix_after.as_deref()))
    {
        store.instances.push(inst.clone());
    }
    store.selected = Some(inst.id);
    save_store(&store);
    Ok(())
}

/// Drop manual overrides and select the first auto-detected instance again.
pub fn reset_auto() -> Snapshot {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let existing = load_store().unwrap_or_default();
    let mut store = merge(&existing, discovered());
    // Prefer an auto-detected instance over a manual one.
    if let Some(auto) = store.instances.iter().find(|i| i.source != Source::Manual) {
        store.selected = Some(auto.id.clone());
    } else if let Some(first) = store.instances.first() {
        store.selected = Some(first.id.clone());
    }
    save_store(&store);
    Snapshot { instances: store.instances, selected: store.selected, host: host() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_keys_match_windows_and_wine_spellings() {
        assert_eq!(path_key(r"C:\Program Files (x86)\EA Games\Battlefield 3\"), r"c:\program files (x86)\ea games\battlefield 3");
        assert_eq!(path_key("/home/me/.steam/steam/steamapps/common/Battlefield 3"), r"z:\home\me\.steam\steam\steamapps\common\battlefield 3");
        assert_eq!(path_key(r"\\?\C:\Games\Battlefield 3"), r"c:\games\battlefield 3");
    }

    #[test]
    fn steam_paths_are_classified() {
        assert!(is_steam_path(r"D:\SteamLibrary\steamapps\common\Battlefield 3"));
        assert!(is_steam_path("/home/me/.steam/steam/SteamApps/common/Battlefield 3"));
        assert!(!is_steam_path(r"C:\Program Files (x86)\EA Games\Battlefield 3"));
    }

    #[test]
    fn merge_prefers_discovered_source_and_keeps_manual_folders() {
        let existing = Store {
            version: 1,
            selected: Some("old".into()),
            instances: vec![
                Instance { id: "old".into(), name: "Battlefield 3 (Manual)".into(), source: Source::Manual, game_dir: r"C:\Games\BF3".into(), prefix: None, offer_id: None, account_label: None },
                Instance { id: "manual-2".into(), name: "Battlefield 3 (Manual)".into(), source: Source::Manual, game_dir: r"D:\Other\BF3".into(), prefix: None, offer_id: None, account_label: None },
            ],
        };
        let found = vec![
            Instance { id: "new".into(), name: "Battlefield 3 (EA Play)".into(), source: Source::EaPlay, game_dir: r"C:\Games\BF3".into(), prefix: None, offer_id: Some("offer-1".into()), account_label: None },
            Instance { id: "steam".into(), name: "Battlefield 3 (Steam)".into(), source: Source::Steam, game_dir: r"E:\SteamLibrary\steamapps\common\Battlefield 3".into(), prefix: None, offer_id: None, account_label: None },
        ];
        let merged = merge(&existing, found);
        assert_eq!(merged.selected.as_deref(), Some("old"));
        let bf3 = merged.instances.iter().find(|i| i.game_dir == r"C:\Games\BF3").unwrap();
        assert_eq!((bf3.id.as_str(), bf3.source), ("old", Source::EaPlay));
        assert_eq!(bf3.offer_id.as_deref(), Some("offer-1"));
        assert!(merged.instances.iter().any(|i| i.id == "manual-2"));
        assert!(merged.instances.iter().any(|i| i.source == Source::Steam));
    }

    #[test]
    fn ids_are_stable_and_prefix_sensitive() {
        let a = make_id(r"C:\Games\BF3", Some("/home/me/prefix"));
        let b = make_id(r"c:\games\bf3\", Some("/home/me/prefix/"));
        let c = make_id(r"C:\Games\BF3", Some("/home/other/prefix"));
        assert_eq!(a, b);
        assert_ne!(a, c);
    }
}
