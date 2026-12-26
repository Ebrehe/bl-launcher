//! Joining a server without Battlelog's JavaScript: the same requests its gamemanager /
//! launcher / originlaunch code makes (see CLAUDE.md, "Tarayıcısız Battlelog").
//!
//! 1. password check (`launcher/verifypassword`), 2. reserve a slot (`reserveslotbygameid`),
//! 3. full server: poll `fetchQueueStatus` every 10 s until `JOINING`, 4. token + command line,
//! 5. EA app `/game/launch`, 6. follow the game's state through the EA helper on 127.0.0.1:4219
//! (game.rs). Errors and recoveries follow Battlelog's own handling (see CLAUDE.md).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::game;
use crate::session::{Session, BASE};

const EA: &str = "http://127.0.0.1:3215";
/// The EA app's local API only answers requests that look like they come from Battlelog.
const EA_ORIGIN: &str = "https://battlelog.battlefield.com";

pub enum Progress {
    Step(String),
    /// Shown, the join goes on (e.g. "already on this server", "trying again").
    Warning(String),
    /// Waiting in the server's queue (1-based position, 0 = unknown).
    Queue(u32),
    Launched,
    /// A game state from the running game (already in words).
    State(String),
    InGame,
    GameClosed,
    Failed(String),
}

/// Lets the UI stop a join that waits in a queue ("Leave queue").
#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    fn is_set(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

fn guid() -> String {
    // Battlelog only needs a per-window unique id here.
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let n = t ^ ((std::process::id() as u128) << 64);
    let h = format!("{:032x}", n);
    format!(
        "{}-{}-4{}-a{}-{}",
        &h[0..8],
        &h[8..12],
        &h[13..16],
        &h[17..20],
        &h[20..32]
    )
}

/// Unwraps a JSONP answer (`(...)` or `callback(...)`).
fn unjsonp(text: &str) -> Option<Value> {
    let a = text.find('{')?;
    let b = text.rfind('}')?;
    serde_json::from_str(&text[a..=b]).ok()
}

/// Like JavaScript's encodeURIComponent (space → %20).
fn pct(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn xml_attr(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn id_str(v: &Value) -> Option<String> {
    v.as_u64()
        .map(|n| n.to_string())
        .or_else(|| v.as_str().map(String::from))
}

/// Battlelog's game states (StateChanged events) in words; unknown ones are shown as they are.
pub fn state_text(state: &str) -> Option<&'static str> {
    Some(match state {
        "State_ClaimReservation" | "State_ConnectToGameId" | "State_Starting" | "State_Init" => {
            "Launching game…"
        }
        "State_Connecting" => "Connecting to server…",
        "State_WaitForLevel" => "Waiting for level…",
        "State_GameLoading" => "Loading level…",
        "State_InQueue" => "Server is full, waiting in queue…",
        "State_Game" => "In game",
        "State_GameLeaving" => "Leaving server…",
        "State_Menu" | "State_NotLoggedIn" => "In the game menu",
        _ => return None,
    })
}

/// Raw log of one join (Battlelog replies, EA app answers, every game event) in
/// <data>\join-log.txt, for diagnosing failed joins.
pub fn jlog(line: &str) {
    use std::io::Write;
    let path = crate::session::data_dir().join("join-log.txt");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let _ = writeln!(f, "{t} {}", line.chars().take(2000).collect::<String>());
    }
}

/// Joins a server and launches the game. \`report\` gets every step until the game closes.
pub fn join(
    http: &reqwest::blocking::Client,
    s: &Session,
    server_guid: &str,
    password: Option<&str>,
    friend: Option<&str>,
    cancel: Cancel,
    mut report: impl FnMut(Progress),
) {
    let _ = std::fs::remove_file(crate::session::data_dir().join("join-log.txt"));
    jlog(&format!("join {server_guid}"));
    if let Err(e) = run(http, s, server_guid, password, friend, &cancel, &mut report) {
        jlog(&format!("failed: {e}"));
        report(Progress::Failed(e));
    }
}

fn run(
    http: &reqwest::blocking::Client,
    s: &Session,
    server_guid: &str,
    password: Option<&str>,
    friend: Option<&str>,
    cancel: &Cancel,
    report: &mut impl FnMut(Progress),
) -> Result<(), String> {
    if server_guid.is_empty() || !server_guid.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Err("Invalid server id".into());
    }
    let password = password.filter(|p| !p.is_empty());
    let friend = friend.filter(|f| !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()));

    report(Progress::Step("Getting server info…".into()));
    let info: Value = http
        .get(format!("{BASE}/bf3/servers/show/pc/{server_guid}/?json=1&join=true"))
        .header("Cookie", &s.cookie)
        .header("X-Requested-With", "XMLHttpRequest")
        .send()
        .and_then(|r| r.json())
        .map_err(|e| format!("Couldn't get the server info: {e}"))?;
    let game_id = id_str(&info["data"]["gameId"]).ok_or("The server is offline")?;

    if let Some(p) = password {
        report(Progress::Step("Checking password…".into()));
        let body = serde_json::json!({ "post-check-sum": s.checksum, "password": p });
        let ok = http
            .post(format!("{BASE}/bf3/launcher/verifypassword/{server_guid}"))
            .header("Cookie", &s.cookie)
            .header("X-Requested-With", "XMLHttpRequest")
            .header("Content-Type", "application/json;charset=utf-8")
            .body(body.to_string())
            .send()
            .map(|r| r.status().is_success())
            .unwrap_or(false);
        if !ok {
            return Err("Wrong password".into());
        }
    }
    ensure_ea(report)?;

    let mut retried = false;
    loop {
        let game_id = match reserve(http, s, &game_id, friend, cancel, report)? {
            Reserved::Slot(id) => id,
            Reserved::AlreadyPlaying => {
                // Battlelog: "You have already joined this server." while the game is on it.
                report(Progress::Warning("You are already on this server; the game is brought to the front.".into()));
                game::focus();
                report(Progress::InGame);
                return follow(report, cancel).result();
            }
        };
        // Battlelog closes a running game before starting it on another server.
        if game::playing() || process_running("bf3.exe") {
            report(Progress::Step("Closing the running game…".into()));
            game::kill();
        }
        wait_for_ea_steam_launcher();
        report(Progress::Step("Launching game…".into()));
        let cmd = command_line(http, s, &game_id, password)?;
        launch_with_recovery(&cmd, report)?;
        report(Progress::Launched);
        match follow(report, cancel) {
            Outcome::Failed { message, retry: true } if !retried => {
                // "Could not join server" and other failures while connecting: the reservation is
                // usually gone by then, so a fresh one is made (once).
                retried = true;
                jlog(&format!("retrying after: {message}"));
                report(Progress::Warning(format!("{message} Trying again with a new reservation…")));
                game::kill();
                leave_server(http, s, &game_id);
                std::thread::sleep(Duration::from_secs(2));
            }
            other => return other.result(),
        }
    }
}

enum Reserved {
    Slot(String),
    /// The game already plays on this server.
    AlreadyPlaying,
}

/// reserveslotbygameid, with Battlelog's errors; a stale membership or reservation (left over
/// after the game crashed or was closed while joining) is released and the reservation tried
/// once more.
fn reserve(http: &reqwest::blocking::Client, s: &Session, game_id: &str, friend: Option<&str>, cancel: &Cancel, report: &mut impl FnMut(Progress)) -> Result<Reserved, String> {
    let mut last = String::new();
    for attempt in 0..2 {
        report(Progress::Step("Reserving slot…".into()));
        let resp = http
            .post(format!("{BASE}/bf3/launcher/reserveslotbygameid/1/{}/{game_id}/1/{}/{}", s.persona_id, guid(), friend.unwrap_or("0")))
            .header("Cookie", &s.cookie)
            .header("X-Requested-With", "XMLHttpRequest")
            .form(&[("post-check-sum", s.checksum.as_str())])
            .send()
            .map_err(|e| format!("Couldn't reserve a slot: {e}"))?;
        let status = resp.status();
        let text = resp.text().unwrap_or_default();
        jlog(&format!("reserve {status}: {text}"));
        let body: Value = serde_json::from_str(&text).map_err(|_| format!("Battlelog refused the reservation ({status})"))?;
        let id = id_str(&body["data"]["gameId"]).unwrap_or_else(|| game_id.to_string());
        match body["data"]["joinState"].as_str() {
            Some("JOINED_GAME") | Some("GROUP_PARTIALLY_JOINED") => return Ok(Reserved::Slot(id)),
            Some("IN_QUEUE") => {
                wait_in_queue(http, s, &id, cancel, report)?;
                return Ok(Reserved::Slot(id));
            }
            _ => {}
        }
        last = body["message"].as_str().unwrap_or("UNKNOWN").to_string();
        match last.as_str() {
            "ALREADY_GAME_MEMBER" if game::playing() => return Ok(Reserved::AlreadyPlaying),
            "ALREADY_GAME_MEMBER" | "RESERVATION_ALREADY_EXIST" | "ALREADY_IN_QUEUE" if attempt == 0 => {
                report(Progress::Step(if last == "ALREADY_GAME_MEMBER" { "Battlelog still lists you on this server; leaving it first…" } else { "Clearing your earlier reservation…" }.into()));
                leave_server(http, s, game_id);
                std::thread::sleep(Duration::from_secs(2));
            }
            _ => break,
        }
    }
    Err(reserve_error(&last))
}

/// Battlelog's texts for reserveslotbygameid errors (launcher.js).
fn reserve_error(message: &str) -> String {
    match message {
        "GAME_FULL" => "Couldn't connect: the server is full.".into(),
        "QUEUE_FULL" => "The server and its queue are full.".into(),
        "INVALID_GAME_ID" => "The server is offline (invalid game id).".into(),
        "TOKEN_NOT_FOUND" | "INVALID_TOKEN" => "Your Battlelog session expired; sign in again.".into(),
        "TOO_MANY_ATTEMPTS" | "RATE_LIMIT_EXCEEDED" => "Too many join attempts; wait a minute and try again.".into(),
        "ALREADY_IN_QUEUE" => "You are already in a queue to this server.".into(),
        "RESERVATION_ALREADY_EXIST" => "You have already reserved a slot on this server.".into(),
        "ALREADY_GAME_MEMBER" => "You have already joined this server.".into(),
        "PLAYER_BANNED" | "PLAYER_NOT_FOUND" => "This soldier can't join this server (banned or not found).".into(),
        "GAME_PROTOCOL_MISSMATCH" => "Configuration mismatch on the web server, come back later.".into(),
        "LAUNCH_DISABLED" => "Battlelog has disabled game launching right now.".into(),
        "WRONG_USER" => "The soldier doesn't belong to the signed-in account; sign in again.".into(),
        "INVALID_GAME_STATE_ACTION" => "The server is changing state; try again in a moment.".into(),
        other => format!("Battlelog refused the reservation ({other})."),
    }
}

/// Battlelog's leaveQueue / leave server (mpleavegameserver): releases a reservation, a queue
/// place or a membership the server still holds.
fn leave_server(http: &reqwest::blocking::Client, s: &Session, game_id: &str) {
    let r = http
        .post(format!("{BASE}/bf3/launcher/mpleavegameserver/1/{}/{game_id}", s.persona_id))
        .header("Cookie", &s.cookie)
        .header("X-Requested-With", "XMLHttpRequest")
        .header("Content-Type", "application/json;charset=utf-8")
        .body(serde_json::json!({ "post-check-sum": s.checksum }).to_string())
        .send()
        .and_then(|r| r.text());
    jlog(&format!("leave: {}", r.unwrap_or_else(|e| e.to_string())));
}

pub const COOP_MISSIONS: &[(&str, &str, &str)] = &[
    ("COOP_002", "Hit and Run", "Paris"),
    ("COOP_003", "Drop 'em Like Liquid", "Paris"),
    ("COOP_006", "Fire from the Sky", "Iran"),
    ("COOP_007", "Operation Exodus", "Iran"),
    ("COOP_009", "Exfiltration", "Baghdad"),
    ("COOP_010", "The Eleventh Hour", "Paris"),
];
pub const DIFFICULTIES: &[(&str, &str)] = &[("EASY", "Easy"), ("NORMAL", "Normal"), ("HARD", "Hard")];

/// A public co-op match (no server reservation). The campaign starts offline, without
/// Battlelog: start_offline_campaign.
#[derive(Clone, Debug)]
pub enum Solo {
    /// level: "any" or COOP_00x; difficulty: EASY / NORMAL / HARD
    Coop { level: String, difficulty: String },
}

/// Battlelog's launcher._doChangeGameToState: command line for game type "2" (SP) or "4"
/// (co-op) and the requested state with its parameters, lower-case keys in Battlelog's order.
fn state_cmd(http: &reqwest::blocking::Client, s: &Session, game_type: &str, state: &str, mut params: Vec<(String, String)>) -> Result<String, String> {
    let get = |path: &str| http.get(format!("{BASE}{path}")).header("Cookie", &s.cookie).header("X-Requested-With", "XMLHttpRequest");
    let token = get(&format!("/bf3/launcher/token/1/{}", s.persona_id)).send().and_then(|r| r.text()).ok().and_then(|t| unjsonp(&t)).ok_or("Couldn't get the game token")?;
    if token["message"] == "MISSING_TFA_AUTH" {
        return Err("EA asks for two-step verification; sign in again".into());
    }
    let settings: Value = get("/bf3/launcher/settings/").send().and_then(|r| r.json()).map_err(|e| format!("Couldn't get the game settings: {e}"))?;
    let mut cmd = settings["data"]["commandLine"][game_type].as_str().ok_or("Battlelog has no command line for this game mode")?.to_string();
    cmd.push_str(" --activate-webhelper");
    if let Some(code) = token["data"]["authCode"].as_str() {
        cmd.push_str(&format!(" -AuthCode {code}"));
    }
    params.push(("personaref".into(), s.persona_id.clone()));
    params.push(("levelmode".into(), if game_type == "4" { "coop" } else { "sp" }.into()));
    if let Some(t) = token["data"]["encryptedToken"].as_str() {
        params.push(("logintoken".into(), t.to_string()));
    }
    let xml = format!("<data {}></data>", params.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k}=\"{}\"", xml_attr(v))).collect::<Vec<_>>().join(" "));
    cmd.push_str(&format!(" -requestState {state}"));
    cmd.push_str(&format!(" -requestStateParams \"{}\"", xml.replace('"', "\\\"")));
    Ok(cmd)
}

pub fn start_solo(http: &reqwest::blocking::Client, s: &Session, mode: Solo, mut report: impl FnMut(Progress)) {
    if let Err(e) = run_solo(http, s, mode, &mut report) {
        report(Progress::Failed(e));
    }
}

fn run_solo(http: &reqwest::blocking::Client, s: &Session, mode: Solo, report: &mut impl FnMut(Progress)) -> Result<(), String> {
    let cmd = match &mode {
        Solo::Coop { level, difficulty } => {
            let ok_level = level == "any" || COOP_MISSIONS.iter().any(|m| m.0 == level);
            if !ok_level || !DIFFICULTIES.iter().any(|d| d.0 == difficulty) {
                return Err("Invalid co-op mission".into());
            }
            report(Progress::Step("Starting co-op matchmaking…".into()));
            let r: Value = http
                .post(format!("{BASE}/bf3/coop/startPublic/{level}/{difficulty}/"))
                .header("Cookie", &s.cookie)
                .header("X-Requested-With", "XMLHttpRequest")
                .header("Content-Type", "application/json;charset=utf-8")
                .body(serde_json::json!({ "post-check-sum": s.checksum }).to_string())
                .send()
                .and_then(|r| r.json())
                .map_err(|e| format!("Couldn't start co-op: {e}"))?;
            if r["message"] != "OK" {
                return Err(format!("Battlelog refused co-op ({})", r["message"].as_str().unwrap_or("unknown")));
            }
            let level = r["data"]["level"].as_str().unwrap_or(level).to_string();
            let difficulty = r["data"]["difficulty"].as_str().unwrap_or(difficulty).to_string();
            let unlocked: Value = http
                .get(format!("{BASE}/bf3/coop/unlockedmissions/{}", s.persona_id))
                .header("Cookie", &s.cookie)
                .header("X-Requested-With", "XMLHttpRequest")
                .send()
                .and_then(|r| r.json())
                .unwrap_or(Value::Null);
            let missions = unlocked["data"]["unlockedMissions"].as_str().unwrap_or("").to_string();
            state_cmd(http, s, "4", "State_MatchmakeCoOp", vec![("mission".into(), level), ("difficulty".into(), difficulty), ("unlockedmissions".into(), missions)])?
        }
    };
    ensure_ea(report)?;
    if game::playing() || process_running("bf3.exe") {
        report(Progress::Step("Closing the running game…".into()));
        game::kill();
    }
    wait_for_ea_steam_launcher();
    report(Progress::Step("Launching game…".into()));
    launch_with_recovery(&cmd, report)?;
    report(Progress::Launched);
    follow(report, &Cancel::default()).result()
}

/// The campaign without Battlelog or a sign-in (works offline): the EA app starts the game with
/// `singleplayer` as its only argument (PCGamingWiki, "Play Campaign Offline"). The Steam copy
/// is started through Steam, so Steam is started first when it isn't running.
pub fn start_offline_campaign(mut report: impl FnMut(Progress)) {
    if let Err(e) = run_offline_campaign(&mut report) {
        report(Progress::Failed(e));
    }
}

fn run_offline_campaign(report: &mut impl FnMut(Progress)) -> Result<(), String> {
    let steam_copy = !crate::wine::active() && crate::instance::current_source() == Some(crate::instance::Source::Steam);
    if steam_copy && !process_running("steam.exe") {
        report(Progress::Step("Starting Steam…".into()));
        let steam = crate::steam::steam_exe().ok_or("Steam isn't installed, and this Battlefield 3 is the Steam copy")?;
        std::process::Command::new(steam).arg("-silent").spawn().map_err(|e| format!("Couldn't start Steam: {e}"))?;
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline && !process_running("steam.exe") {
            std::thread::sleep(Duration::from_secs(1));
        }
        // Give Steam a moment to come up before the EA app asks it to start the game.
        std::thread::sleep(Duration::from_secs(5));
    }
    ensure_ea(report)?;
    if game::playing() || process_running("bf3.exe") {
        report(Progress::Step("Closing the running game…".into()));
        game::kill();
    }
    wait_for_ea_steam_launcher();
    report(Progress::Step("Launching the campaign…".into()));
    launch_with_recovery("singleplayer", report)?;
    report(Progress::Launched);
    follow(report, &Cancel::default()).result()
}

/// Co-op progress: unlocked missions with their difficulties, and per mission the
/// difficulties finished. Needs the session.
#[derive(Clone, Debug, Default)]
pub struct CoopInfo {
    /// mission → difficulties unlocked
    pub unlocked: std::collections::BTreeMap<String, Vec<String>>,
    /// mission → difficulties completed
    pub completed: std::collections::BTreeMap<String, Vec<String>>,
    /// mission → friends leaderboard: (clan tag, name, score)
    pub board: std::collections::BTreeMap<String, Vec<(String, String, f64)>>,
}

pub fn coop_info(http: &reqwest::blocking::Client, s: &Session) -> CoopInfo {
    let get = |path: String| -> Value {
        http.get(format!("{BASE}{path}")).header("Cookie", &s.cookie).header("X-Requested-With", "XMLHttpRequest").send().and_then(|r| r.json()).unwrap_or(Value::Null)
    };
    let mut info = CoopInfo::default();
    // "COOP_006:HARD,EASY,NORMAL;COOP_007:…"
    let u = get(format!("/bf3/coop/unlockedmissions/{}", s.persona_id));
    for part in u["data"]["unlockedMissions"].as_str().unwrap_or("").split(';') {
        if let Some((m, d)) = part.split_once(':') {
            info.unlocked.insert(m.to_string(), d.split(',').map(String::from).collect());
        }
    }
    for (id, _, _) in COOP_MISSIONS {
        let d = get(format!("/bf3/coop/getMissionData/{}/{id}/", s.persona_id));
        let c = &d["data"]["completedDifficulties"];
        let list: Vec<String> = match c {
            Value::Object(o) => o.iter().filter(|(_, v)| v.as_bool().unwrap_or(false) || v.as_u64().is_some_and(|n| n > 0) || v.is_object()).map(|(k, _)| k.to_uppercase()).collect(),
            Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(|s| s.to_uppercase())).collect(),
            Value::String(t) => t.split(',').map(|x| x.trim().to_uppercase()).filter(|x| !x.is_empty()).collect(),
            _ => vec![],
        };
        info.completed.insert(id.to_string(), list);
        let board = d["data"]["friendsLeaderboard"]
            .as_array()
            .map(|l| {
                l.iter()
                    .take(10)
                    .map(|e| {
                        let p = &e["persona"];
                        (p["clanTag"].as_str().unwrap_or("").to_string(), p["personaName"].as_str().unwrap_or("—").to_string(), e["score"].as_f64().or_else(|| e["score"].as_str().and_then(|x| x.parse().ok())).unwrap_or(0.0))
                    })
                    .collect()
            })
            .unwrap_or_default();
        info.board.insert(id.to_string(), board);
    }
    info
}

/// Full server: Battlelog keeps the reservation in a queue; its page polls every 10 s.
fn wait_in_queue(
    http: &reqwest::blocking::Client,
    s: &Session,
    game_id: &str,
    cancel: &Cancel,
    report: &mut impl FnMut(Progress),
) -> Result<(), String> {
    report(Progress::Queue(0));
    let started = Instant::now();
    loop {
        // Sleep in small steps so "Leave queue" reacts at once.
        for _ in 0..20 {
            if cancel.is_set() {
                let _ = http
                    .post(format!(
                        "{BASE}/bf3/launcher/mpleavegameserver/1/{}/{game_id}",
                        s.persona_id
                    ))
                    .header("Cookie", &s.cookie)
                    .header("X-Requested-With", "XMLHttpRequest")
                    .header("Content-Type", "application/json;charset=utf-8")
                    .body(serde_json::json!({ "post-check-sum": s.checksum }).to_string())
                    .send();
                return Err("Left the queue".into());
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        if started.elapsed() > Duration::from_secs(30 * 60) {
            return Err("Waited 30 minutes in the queue; giving up".into());
        }
        let r: Value = http
            .post(format!(
                "{BASE}/bf3/launcher/fetchQueueStatus/1/{}/{game_id}",
                s.persona_id
            ))
            .header("Cookie", &s.cookie)
            .header("X-Requested-With", "XMLHttpRequest")
            .form(&[("post-check-sum", s.checksum.as_str())])
            .send()
            .and_then(|r| r.json())
            .unwrap_or(Value::Null);
        match r["message"].as_str() {
            Some("POSITION") => report(Progress::Queue(
                r["data"]["queuePosition"]
                    .as_u64()
                    .map(|n| n as u32 + 1)
                    .unwrap_or(0),
            )),
            Some("JOINING") => return Ok(()),
            Some("NO_MATCH") | Some("NOT_FOUND") => {
                return Err("The queue reservation expired".into())
            }
            _ => {}
        }
    }
}

fn command_line(
    http: &reqwest::blocking::Client,
    s: &Session,
    game_id: &str,
    password: Option<&str>,
) -> Result<String, String> {
    let get = |path: &str| {
        http.get(format!("{BASE}{path}"))
            .header("Cookie", &s.cookie)
            .header("X-Requested-With", "XMLHttpRequest")
    };
    let token = get(&format!("/bf3/launcher/token/1/{}", s.persona_id))
        .send()
        .and_then(|r| r.text())
        .ok()
        .and_then(|t| unjsonp(&t))
        .ok_or("Couldn't get the game token")?;
    if token["message"] == "MISSING_TFA_AUTH" {
        return Err("EA asks for two-step verification; sign in again".into());
    }
    let settings: Value = get("/bf3/launcher/settings/")
        .send()
        .and_then(|r| r.json())
        .map_err(|e| format!("Couldn't get the game settings: {e}"))?;
    let mut cmd = settings["data"]["commandLine"]["1"]
        .as_str()
        .unwrap_or("-webMode MP -Origin_NoAppFocus")
        .to_string();
    cmd.push_str(" --activate-webhelper");
    if let Some(code) = token["data"]["authCode"].as_str() {
        cmd.push_str(&format!(" -AuthCode {code}"));
    }
    let mut params: Vec<(&str, String)> = Vec::new();
    if let Some(p) = password {
        params.push(("password", p.to_string()));
    }
    params.extend([
        ("putinsquad", "true".to_string()),
        ("gameid", game_id.to_string()),
        ("role", "soldier".into()),
        ("personaref", s.persona_id.clone()),
        ("levelmode", "mp".into()),
    ]);
    if let Some(t) = token["data"]["encryptedToken"].as_str() {
        params.push(("logintoken", t.to_string()));
    }
    let xml = format!(
        "<data {}></data>",
        params
            .iter()
            .map(|(k, v)| format!("{k}=\"{}\"", xml_attr(v)))
            .collect::<Vec<_>>()
            .join(" ")
    );
    cmd.push_str(" -requestState State_ClaimReservation");
    cmd.push_str(&format!(
        " -requestStateParams \"{}\"",
        xml.replace('"', "\\\"")
    ));
    Ok(cmd)
}

const BUSY: &str = "The EA app is busy with another game start (close the game and try again)";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(crate) fn process_running(exe: &str) -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("IMAGENAME eq {exe}"), "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains(&exe.to_ascii_lowercase()))
}

pub(crate) fn kill_process(exe: &str) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("taskkill").args(["/F", "/T", "/IM", exe]).creation_flags(CREATE_NO_WINDOW).status();
}

/// After the game exits, the EA app's EASteamLauncher.exe lingers a few seconds and swallows
/// a launch sent meanwhile (the join then hangs at "Initializing").
fn wait_for_ea_steam_launcher() {
    // EASteamLauncher only exists for the Steam copy; EA Play launches go straight to bf3.exe.
    if crate::instance::current_source().is_some_and(|s| s != crate::instance::Source::Steam) {
        return;
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline && ["EASteamLauncher.exe", "bf3.exe", "BF3WebHelper.exe"].iter().any(|e| process_running(e)) {
        std::thread::sleep(Duration::from_millis(500));
    }
}

enum EaState {
    Ready,
    Down,
    NotSignedIn,
}

fn ea_state() -> EaState {
    let Some(ea) = game::client(Duration::from_secs(3)) else { return EaState::Down };
    match ea.get(format!("{EA}/game/status?masterTitleId=000000")).header("Origin", EA_ORIGIN).send() {
        Err(_) => EaState::Down,
        Ok(r) => {
            let forbidden = r.status() == reqwest::StatusCode::FORBIDDEN;
            if !forbidden && r.text().unwrap_or_default().contains("OFFERS_NOT_FOUND") { EaState::Ready } else { EaState::NotSignedIn }
        }
    }
}

/// Starts the EA app when it isn't running and waits until its local API answers.
fn ensure_ea(report: &mut impl FnMut(Progress)) -> Result<(), String> {
    match ea_state() {
        EaState::Ready => return Ok(()),
        EaState::Down => {
            let path = crate::wine::active()
                .then(crate::tools::ea_desktop_path)
                .flatten()
                .or_else(crate::tools::ea_launcher_path)
                .ok_or("EA app not found; make sure it is installed.")?;
            std::process::Command::new(path).spawn().map_err(|e| format!("Couldn't start the EA app: {e}"))?;
        }
        EaState::NotSignedIn => {}
    }
    report(Progress::Step("Starting the EA app…".into()));
    let started = Instant::now();
    let mut up_since: Option<Instant> = None;
    while started.elapsed() < Duration::from_secs(90) {
        std::thread::sleep(Duration::from_secs(1));
        match ea_state() {
            EaState::Ready => return Ok(()),
            EaState::NotSignedIn => {
                if up_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(20) {
                    return Err("Sign in to the EA app, then join again.".into());
                }
            }
            EaState::Down => {}
        }
    }
    Err("The EA app didn't start in time; open it yourself and try again.".into())
}

/// The EA app refuses a launch with ANOTHER_REQUEST_IS_ACTIVE while an earlier one hangs
/// (Battlelog: "You are already running another Battlelog game"): close what is left of the
/// game and try again, then once more after restarting the EA app.
fn launch_with_recovery(cmd: &str, report: &mut impl FnMut(Progress)) -> Result<(), String> {
    for attempt in 0..3 {
        match launch(cmd) {
            Ok(()) => return Ok(()),
            Err(e) if e == BUSY && attempt == 0 => {
                report(Progress::Step("The EA app is stuck on an earlier start; closing it…".into()));
                game::kill();
                for exe in ["bf3.exe", "bf4.exe", "bfh.exe", "BF3WebHelper.exe"] {
                    kill_process(exe);
                }
                wait_for_ea_steam_launcher();
            }
            Err(e) if e == BUSY && attempt == 1 => {
                report(Progress::Step("Restarting the EA app…".into()));
                kill_process("EADesktop.exe");
                std::thread::sleep(Duration::from_secs(3));
                ensure_ea(report)?;
            }
            Err(e) => return Err(e),
        }
        report(Progress::Step("Launching game…".into()));
    }
    Err(BUSY.into())
}

fn launch(cmd: &str) -> Result<(), String> {
    let ea = game::client(Duration::from_secs(30)).ok_or("Couldn't reach the EA app")?;
    let instance = crate::instance::current();
    let (offer, _) = game::offer_for(instance.as_ref(), Duration::from_secs(5)).ok_or("The EA app isn't running or Battlefield 3 isn't installed in it")?;
    // Percent-encoded by hand: \`.query()\` writes spaces as '+', which the EA app passes to
    // the game literally ("-webMode+MP…"), and the game then stays in its menu.
    let resp = ea
        .post(format!("{EA}/game/launch?offerIds={}&cmdParams={}", pct(&offer), pct(cmd)))
        .header("Origin", EA_ORIGIN)
        .send()
        .map_err(|e| format!("Couldn't reach the EA app: {e}"))?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    jlog(&format!("launch {status}: {text}"));
    let parsed = serde_json::from_str::<Value>(&text).ok();
    let Some(link) = parsed.as_ref().and_then(|v| v["statuslink"].as_str()).map(String::from) else {
        let err = parsed.and_then(|v| v["error"].as_str().map(String::from)).unwrap_or(format!("HTTP {status}"));
        return Err(match err.as_str() {
            // 409 Conflict: a launch the EA app still thinks is running (restarting it helps).
            _ if status == reqwest::StatusCode::CONFLICT => BUSY.into(),
            "ANOTHER_REQUEST_IS_ACTIVE" => BUSY.into(),
            other => format!("The EA app didn't start the game ({other})"),
        });
    };
    if !link.starts_with(EA) {
        return Err("Unexpected answer from the EA app".into());
    }
    let st: Value = ea.get(&link).header("Origin", EA_ORIGIN).send().and_then(|r| r.json()).unwrap_or(Value::Null);
    jlog(&format!("launch status: {st}"));
    if st["status"] == "GAME_LAUNCH_FAILED" {
        return Err("The EA app couldn't start the game".into());
    }
    Ok(())
}

/// The game went away: closed by the player, or crashed (Windows logs that; the game doesn't).
fn closed(report: &mut impl FnMut(Progress), in_game: bool, started: Instant) -> Outcome {
    // Windows writes the crash record a moment after the process ends.
    std::thread::sleep(Duration::from_secs(3));
    if let Some(crash) = game::recent_crash(started.elapsed() + Duration::from_secs(5)) {
        jlog(&format!("crash: {crash}"));
        let when = if in_game { "while playing" } else { "while connecting to the server" };
        return Outcome::Failed {
            message: format!("Battlefield 3 crashed {when}: {crash}. The launcher can't fix a game crash; if it happens on every join to this server, the server is probably the cause (try another one)."),
            retry: false,
        };
    }
    report(Progress::GameClosed);
    Outcome::Closed
}

/// How following the game ended.
enum Outcome {
    Closed,
    Cancelled,
    /// The game never showed up.
    NoGame,
    /// The game reported an error; \`retry\` only for failures before the player was in game.
    Failed { message: String, retry: bool },
}

impl Outcome {
    fn result(self) -> Result<(), String> {
        match self {
            Outcome::Closed | Outcome::Cancelled => Ok(()),
            Outcome::NoGame => Err("The game didn't start; check the EA app and try again.".into()),
            Outcome::Failed { message, .. } => Err(message),
        }
    }
}

/// Follows the launched game until it closes or fails (Battlelog's originlaunch.runEventPoller
/// + _handleErrorSource). Whether it runs comes from the EA app (playState), so the campaign,
/// which sends few events, is followed too.
fn follow(report: &mut impl FnMut(Progress), cancel: &Cancel) -> Outcome {
    let Some(http) = game::client(Duration::from_millis(1500)) else { return Outcome::NoGame };
    let started = Instant::now();
    let mut in_game = false;
    let mut seen = false;
    loop {
        if cancel.is_set() {
            return Outcome::Cancelled;
        }
        match game::poll(&http) {
            Ok(Some(ev)) => {
                seen = true;
                jlog(&format!("event: {ev:?}"));
                match ev {
                    game::Event::State(cur, _) if cur == "State_Game" => {
                        in_game = true;
                        report(Progress::InGame);
                    }
                    game::Event::State(cur, _) => {
                        if let Some(t) = state_text(&cur) {
                            report(Progress::State(t.into()));
                        }
                    }
                    game::Event::Queue(n) => report(Progress::Queue(n + 1)),
                    game::Event::Alert(a) => {
                        let m = game::meaning(&a);
                        jlog(&format!("alert {}/{}/{} \"{}\" → {:?} {}", a.source, a.reason, a.extra, a.text, m.severity, m.message));
                        match m.severity {
                            game::Severity::Info => {}
                            game::Severity::Warning => report(Progress::Warning(m.message)),
                            game::Severity::Error { retry } => return Outcome::Failed { message: m.message, retry: retry && !in_game },
                        }
                    }
                    game::Event::Gone => return closed(report, in_game, started),
                    game::Event::Waiting | game::Event::Other(_) => {}
                }
            }
            Ok(None) => {
                seen = true;
                std::thread::sleep(Duration::from_millis(300));
            }
            Err(()) => {
                // No helper: the game is still starting, or it is gone.
                let playing = game::playing();
                if playing {
                    if !seen {
                        report(Progress::State("Game is running".into()));
                    }
                    seen = true;
                } else if seen {
                    return closed(report, in_game, started);
                } else if started.elapsed() > Duration::from_secs(180) {
                    return Outcome::NoGame;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn jsonp_and_guid() {
        assert_eq!(
            super::unjsonp("({\"type\":\"success\",\"data\":{\"authCode\":\"x\"}})").unwrap()
                ["data"]["authCode"],
            "x"
        );
        assert_eq!(
            super::pct("-webMode MP -x \"<a b=\\\"1\\\">\""),
            "-webMode%20MP%20-x%20%22%3Ca%20b%3D%5C%221%5C%22%3E%22"
        );
        assert_eq!(super::pct("DR:224766400"), "DR%3A224766400");
        let g = super::guid();
        assert_eq!(g.len(), 36);
        assert_eq!(g.matches('-').count(), 4);
    }

}
