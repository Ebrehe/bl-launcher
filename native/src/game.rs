//! The running game, as Battlelog's `launcher` / `originlaunch` JavaScript sees it:
//! - events from the EA helper on 127.0.0.1:4219 (`game \t event \t args…`, "null" when idle;
//!   it only exists while the game runs),
//! - whether the game runs: the EA app's `/game/status` offer `playState == "PLAYING"`,
//! - closing it: `GET 4219/killgame`, then waiting until it no longer plays.
//! Alert codes and their texts are Battlelog's own (`launcher.ALERT`, `_handleErrorSource`,
//! `gamemanager.showLoaderError`), for BF3 (the "default" SECURE_REASON table).

use std::time::{Duration, Instant};

use serde_json::Value;

const EA: &str = "http://127.0.0.1:3215";
const HELPER: &str = "http://127.0.0.1:4219";
const ORIGIN: &str = "https://battlelog.battlefield.com";
const BF3_MASTER_TITLE: &str = "50182";

pub fn client(timeout: Duration) -> Option<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(timeout)
        // The helper on 4219 matches the header name "Origin" case-sensitively (403 for
        // hyper's default lower-case "origin"); the EA app accepts both.
        .http1_title_case_headers()
        .build()
        .ok()
}

/// One event from the game, like `launcher.handleSnowrollerEvent` receives it.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// current state, target state (e.g. State_Connecting → State_Game)
    State(String, String),
    /// The level is loaded and the player can spawn.
    Waiting,
    Alert(Alert),
    /// 0-based position in the server's queue
    Queue(u32),
    /// The game has closed (StateChanged GAMEISGONE).
    Gone,
    Other(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub source: i64,
    pub reason: i64,
    pub extra: i64,
    pub text: String,
}

/// "VENICE-GAME\tStateChanged\tState_Game\tState_NA\t1003…" → Event. None for "null" / HELPER.
pub fn parse(line: &str) -> Option<Event> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.trim().is_empty() || line.trim() == "null" {
        return None;
    }
    let parts: Vec<&str> = line.split('\t').collect();
    if parts.first() == Some(&"HELPER") || parts.len() < 2 {
        return None;
    }
    let args = &parts[2..];
    let arg = |i: usize| args.get(i).map(|s| s.to_string()).unwrap_or_default();
    Some(match parts[1] {
        "StateChanged" if arg(0) == "GAMEISGONE" => Event::Gone,
        "StateChanged" => Event::State(arg(0), arg(1)),
        "GameWaiting" => Event::Waiting,
        "ServerQueue" => Event::Queue(arg(0).trim().parse().unwrap_or(0)),
        "Alert" => {
            // Battlelog: numeric first argument → (source, reason, extra, text…), otherwise
            // the first one is skipped.
            let off = if arg(0).trim().parse::<i64>().is_ok() { 0 } else { 1 };
            let n = |i: usize| arg(i + off).trim().parse::<i64>().unwrap_or(-1);
            let text = args.iter().skip(3 + off).map(|s| s.trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
            let text = percent_decode(&text);
            Event::Alert(Alert { source: n(0), reason: n(1), extra: n(2), text })
        }
        other => Event::Other(other.to_string()),
    })
}

/// decodeURIComponent for the alert's reason text.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What an alert means for the join.
#[derive(Debug, Clone, PartialEq)]
pub enum Severity {
    /// Not an error (Battlelog ignores it).
    Info,
    /// Shown, the join goes on (e.g. "You have already joined this server.").
    Warning,
    /// The join failed; `retry` when a new reservation usually works (a transient failure while
    /// connecting), not for kicks, bans, full servers, wrong versions…
    Error { retry: bool },
}

pub struct Meaning {
    pub severity: Severity,
    pub message: String,
}

/// Battlelog's texts for the game's alerts.
pub fn meaning(a: &Alert) -> Meaning {
    let with_reason = |m: &str| m.replace("[reason]", if a.text.is_empty() { "none given" } else { &a.text });
    let err = |retry: bool, m: &str| Meaning { severity: Severity::Error { retry }, message: with_reason(m) };
    let info = || Meaning { severity: Severity::Info, message: String::new() };
    match a.source {
        // NetworkDisconnectedMessage: SECURE_REASON (BF3 uses the "default" table)
        0 => match a.reason {
            0 => info(),
            1 => err(false, "Game disconnected: you need a newer version of the game."),
            2 => err(false, "Game disconnected: the game version doesn't match the server."),
            3 | 24 => err(false, "Game disconnected: server is full."),
            4 => err(false, "Game disconnected: you were kicked out by a game admin."),
            5 => err(false, "Game disconnected: you have been banned from this server. Stated reason: [reason]"),
            6 => err(true, "Connection to the server has been lost. Please check your internet connection or try again later."),
            7 => err(false, "Game disconnected: wrong password."),
            8 => err(false, "Game disconnected: demo over."),
            9 => err(false, "Game disconnected: you do not fulfill the rank restrictions."),
            10 => err(false, "Game disconnected: this configuration is not allowed."),
            11 => err(false, "Game disconnected: server was reclaimed."),
            12 => err(false, "Game disconnected: you are missing content from the game."),
            13 => err(true, "Game disconnected: your connection could not be verified."),
            14 => err(true, "Game disconnected: your connection to the server timed out."),
            15 => err(true, "Connection to the server has been lost. Please check your internet connection or try again later."),
            16 => err(true, "Game disconnected: no reply from the server."),
            17 => err(true, "Game disconnected: game failed to accept server connection."),
            18 => err(false, "Game disconnected: your game has mismatched content."),
            19 => err(false, "Game disconnected: you were idle for too long."),
            20 => err(false, "Game disconnected: you were kicked from the queue."),
            21 => err(false, "Game disconnected: too many team kills."),
            22 => err(false, "Game disconnected: you were kicked by an admin. Stated reason: [reason]"),
            23 => err(false, "Game disconnected: you were kicked by PunkBuster. Stated reason: [reason]"),
            37 => err(false, "Game disconnected: you were kicked by FairFight. Stated reason: [reason]"),
            40 => err(false, "Game disconnected: the server is under maintenance."),
            r => err(false, &format!("Game disconnected ({r})")),
        },
        // PresenceGameMessageDisconnected: PRESENCE_GAME_REASON
        4 => match a.reason {
            1 => err(true, "Game disconnected: client closed down connection. Check your network connection and make sure that port 3659 (UDP) is open."),
            2 => err(false, "Game disconnected: you were kicked from the game."),
            3 => err(true, "Game disconnected: connection lost."),
            4 => err(true, "Game disconnected: arbitration failed."),
            5 => err(true, "Game disconnected: server could not be joined."),
            6 => err(false, "Game disconnected: server is full."),
            7 => err(false, "Game disconnected: server was not found."),
            8 => err(true, "Game disconnected: connection to backend was lost."),
            9 => err(false, "Game disconnected: game session on server was removed."),
            10 => err(false, "Game disconnected: server has ended the game session."),
            11 => err(false, "Game disconnected: you left the server with your play group."),
            12 => err(false, "Game disconnected: you were kicked and banned from this server."),
            13 => err(true, "Game disconnected: you could not join the server from the queue."),
            14 => err(true, "Game disconnected: your reservation timed out."),
            15 => err(false, "Game disconnected: the host was ejected."),
            _ => err(true, "Game disconnected: unknown problem."),
        },
        // PresenceJoinResultMessageNotSuccess: PRESENCE_JOIN_RESULT_RESULT
        5 => match a.reason {
            0 | 7 => info(),
            2 => err(false, "Couldn't connect: the server is not a valid game."),
            3 => err(true, "Couldn't connect: the server is changing state."),
            4 => err(false, "Couldn't connect: the server is full."),
            5 => err(false, "Couldn't connect: the server was not found."),
            6 => err(false, "Couldn't connect: your soldier was not found."),
            8 => err(true, "Couldn't connect: the connection timed out."),
            9 => err(false, "Couldn't connect: wrong game version."),
            10 => err(true, "Couldn't connect: joining through your friend failed."),
            _ => err(true, "Couldn't connect to the server."),
        },
        6 => err(false, "Matchmaking failed."),
        7 => err(false, "Matchmaking failed: too few players."),
        8 => err(false, "Matchmaking timed out."),
        9 | 10 => Meaning { severity: Severity::Warning, message: "The game is missing your soldier; it signs in again.".into() },
        11 => err(false, "Your soldier is not valid for this game."),
        12 | 13 => err(false, "Invalid mission."),
        14 | 15 => err(true, "The server's game id is not valid (the server may have restarted)."),
        16 => err(false, "The player to join was not found."),
        // PresenceGameMessageJoinDenied
        17 => err(false, "Game disconnected: not allowed to join server."),
        // PresenceGameMessageJoinFailed / JoinCancelled: "could not join server". Seen after the
        // game took too long to connect; a fresh reservation usually works.
        18 | 19 => err(true, "Game disconnected: could not join server."),
        // Joined, Left, PlayerJoined, PlayerLeft, GameDataRetrieved
        20 | 21 | 23 | 24 | 25 => info(),
        22 => err(false, "Game disconnected: server game session closed down."),
        26 => err(true, "Game disconnected: could not fetch information about server."),
        27 => err(false, "The EA app couldn't sign the game in."),
        // GameControlJoinServerFailure: GAME_CONTROL_JOIN_SERVER_REASON
        28 => match a.reason {
            1 => Meaning { severity: Severity::Warning, message: "You have already joined this server.".into() },
            2 => err(false, "Game disconnected: could not join password protected server"),
            3 => Meaning { severity: Severity::Info, message: String::new() },
            r => err(false, &format!("The game couldn't join the server ({r})")),
        },
        s => err(false, &format!("Something went wrong ({s} {})", a.reason)),
    }
}

/// Polls the helper once (Battlelog waits 1.5 s). Err when it isn't there (game not running).
pub fn poll(http: &reqwest::blocking::Client) -> Result<Option<Event>, ()> {
    let text = http.get(HELPER).header("Origin", ORIGIN).send().map_err(|_| ())?.text().map_err(|_| ())?;
    if text.starts_with('<') {
        // An HTML error page (403…) instead of an event.
        return Err(());
    }
    Ok(parse(&text))
}

/// The installed BF3 base game offer and whether it is running (Battlelog: last installed
/// BASE_GAME that is playable).
pub fn main_offer() -> Option<(String, bool)> {
    let v: Value = client(Duration::from_secs(5))?
        .get(format!("{EA}/game/status?masterTitleId={BF3_MASTER_TITLE}"))
        .header("Origin", ORIGIN)
        .send()
        .ok()?
        .json()
        .ok()?;
    let offers = v["offers"].as_array()?;
    let playing = offers.iter().any(|o| o["contentType"] == "BASE_GAME" && o["playState"] == "PLAYING");
    let offer = offers.iter().filter(|o| o["contentType"] == "BASE_GAME" && o["state"] == "INSTALLED" && o["playState"] != "NOT_PLAYABLE").last()?;
    Some((offer["offerId"].as_str()?.to_string(), playing))
}

/// True while the EA app reports Battlefield 3 as playing.
pub fn playing() -> bool {
    main_offer().is_some_and(|o| o.1)
}

/// Battlelog's killGame: ask the helper, then wait up to 15 s for the game to stop playing.
/// Falls back to ending the processes when it doesn't.
pub fn kill() {
    if let Some(c) = client(Duration::from_millis(1500)) {
        let _ = c.get(format!("{HELPER}/killgame")).header("Origin", ORIGIN).send();
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && playing() {
        std::thread::sleep(Duration::from_millis(500));
    }
    if playing() || crate::join::process_running("bf3.exe") {
        for exe in ["bf3.exe", "BF3WebHelper.exe"] {
            crate::join::kill_process(exe);
        }
    }
}

/// A crash of bf3.exe in the last `within` (from Windows' Application log: "Application Error",
/// event 1000). The game itself reports nothing when it crashes while connecting.
pub fn recent_crash(within: Duration) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let q = format!(
        "/q:*[System[Provider[@Name='Application Error'] and (EventID=1000) and TimeCreated[timediff(@SystemTime) <= {}]]]",
        within.as_millis()
    );
    let out = std::process::Command::new("wevtutil.exe")
        .args(["qe", "Application", "/c:3", "/rd:true", "/f:text", &q])
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    // One event per "Event[n]" block; the newest bf3.exe one.
    let ev = text.split("Event[").find(|e| e.contains("Faulting application name: bf3.exe"))?;
    let field = |k: &str| ev.lines().find_map(|l| l.trim().strip_prefix(k).map(|v| v.trim().trim_end_matches(',').to_string()));
    let module = field("Faulting module name:").map(|m| m.split(',').next().unwrap_or(&m).to_string()).unwrap_or_else(|| "bf3.exe".into());
    let code = field("Exception code:").unwrap_or_default();
    let offset = field("Fault offset:").unwrap_or_default();
    Some(format!("{module} crashed (exception {code} at {offset})"))
}

/// Brings the game window to the front (Battlelog's restoreWindow).
pub fn focus() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE};
    let title: Vec<u16> = "Battlefield 3™\0".encode_utf16().collect();
    unsafe {
        let mut w = FindWindowW(std::ptr::null(), title.as_ptr());
        if w.is_null() {
            let plain: Vec<u16> = "Battlefield 3\0".encode_utf16().collect();
            w = FindWindowW(std::ptr::null(), plain.as_ptr());
        }
        if !w.is_null() {
            if IsIconic(w) != 0 {
                ShowWindow(w, SW_RESTORE);
            }
            SetForegroundWindow(w);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_from_a_real_join() {
        // Lines captured from the helper during a real join.
        assert_eq!(parse("VENICE-GAME\tStateChanged\tState_Connecting\tState_Game\t1000000000001\t\t\t\t\t\t"), Some(Event::State("State_Connecting".into(), "State_Game".into())));
        assert_eq!(parse("VENICE-GAME\tGameWaiting\t1000000000001\t\t\t"), Some(Event::Waiting));
        assert_eq!(parse("VENICE-GAME\tStateChanged\tGAMEISGONE\t\t\t"), Some(Event::Gone));
        assert_eq!(parse("null"), None);
        assert_eq!(parse("HELPER\tsomething"), None);
        let a = parse("VENICE-GAME\tAlert\t18\t0\t0\t").unwrap();
        let Event::Alert(a) = a else { panic!() };
        assert_eq!((a.source, a.reason), (18, 0));
        assert_eq!(meaning(&a).severity, Severity::Error { retry: true });
        let Some(Event::Alert(k)) = parse("VENICE-GAME\tAlert\tX\t0\t23\t0\tbad%20name") else { panic!() };
        let m = meaning(&k);
        assert_eq!(m.severity, Severity::Error { retry: false });
        assert!(m.message.ends_with("Stated reason: bad name"));
        let Some(Event::Alert(w)) = parse("VENICE-GAME\tAlert\t28\t1\t0") else { panic!() };
        assert_eq!(meaning(&w).severity, Severity::Warning);
    }
}
