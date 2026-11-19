//! bl-tunnel: carries a Venice Unleashed server's UDP traffic over Steam's relay network
//! (Steam Datagram Relay), so the host needs no port forwarding.
//!
//! The launcher runs this as a child process and reads one JSON object per line on stdout.
//! It exits when its stdin is closed (the launcher quit) or on a fatal error.
//!
//!   bl-tunnel host --guid <vu server guid> --name <server name> [--ports 25200,7948] [--anyone]
//!       Accepts Steam peers (friends only unless --anyone) and forwards each one to the local
//!       VU server through its own UDP sockets, so the server sees one address per player.
//!       Friends see the server through Steam rich presence (bl_host / bl_name).
//!   bl-tunnel join --host <steamid64> [--ports 25200,7948]
//!       Listens on 127.0.0.1:<ports>; the VU client connects there (the server advertises
//!       127.0.0.1 with -joinaddr) and everything goes to the host over Steam.
//!   bl-tunnel friends
//!       Prints the Steam friends who are hosting right now, then exits.
//!   bl-tunnel servers
//!       Prints the public servers (host --public) of everyone using the launcher, then exits.
//!
//! host --public [--max N] [--map <text>] [--password]: also accepts players who aren't friends and
//! lists the server in a public Steam lobby (key bl_launcher=1) that Steam removes when the
//! tunnel exits. The launcher can send "players <n>" on stdin to update the listed count.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use steamworks::networking_types::{NetworkingIdentity, SendFlags};
use steamworks::{Client, FriendFlags, SteamId};

/// Valve's public test app until the launcher has its own AppID; change only here.
const APP_ID: u32 = 480;
const DEFAULT_PORTS: [u16; 2] = [25200, 7948];
/// A peer that sent nothing for this long is dropped (its sockets are closed).
const PEER_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_PACKET: usize = 65_536;

fn emit(v: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn fail(msg: impl std::fmt::Display) -> ! {
    emit(json!({ "event": "error", "message": msg.to_string() }));
    std::process::exit(1);
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn ports(args: &[String]) -> Vec<u16> {
    match arg(args, "--ports") {
        Some(p) => {
            let list: Vec<u16> = p.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if list.is_empty() || list.len() > 4 {
                fail("Invalid --ports");
            }
            list
        }
        None => DEFAULT_PORTS.to_vec(),
    }
}

/// Exits when the launcher closes our stdin (so the tunnel never outlives it). Other lines
/// ("players 3") are handed to the main loop.
fn watch_stdin(stop: Arc<AtomicBool>) -> std::sync::mpsc::Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            match line {
                Ok(l) if l.trim() == "stop" => break,
                Ok(l) => {
                    let _ = tx.send(l.trim().to_string());
                }
                Err(_) => break,
            }
        }
        stop.store(true, Ordering::SeqCst);
    });
    rx
}

/// Lobby key that marks this launcher's servers among all lobbies of the AppID.
const LOBBY_TAG: &str = "bl_launcher";

fn matchmaking_api() -> *mut steamworks::sys::ISteamMatchmaking {
    unsafe { steamworks::sys::SteamAPI_SteamMatchmaking_v009() }
}

fn init_steam() -> Client {
    let client = Client::init_app(APP_ID).unwrap_or_else(|e| fail(format!("Steam isn't available (is Steam running and signed in?): {e}")));
    client.networking_utils().init_relay_network_access();
    // Steam's defaults (256 KB/s, 512 KB send buffer) are made for chat-sized traffic; a
    // Frostbite server sends a burst when a player joins, and anything over the buffer is
    // dropped, which breaks the join handshake.
    unsafe {
        use steamworks::sys::{ESteamNetworkingConfigValue as C, SteamAPI_ISteamNetworkingUtils_SetGlobalConfigValueInt32 as set, SteamAPI_SteamNetworkingUtils_SteamAPI_v004 as utils};
        let u = utils();
        set(u, C::k_ESteamNetworkingConfig_SendRateMin, 1_000_000);
        set(u, C::k_ESteamNetworkingConfig_SendRateMax, 20_000_000);
        set(u, C::k_ESteamNetworkingConfig_SendBufferSize, 16 * 1024 * 1024);
    }
    client
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("host") => host(&args),
        Some("join") => join(&args),
        Some("friends") => friends(),
        Some("servers") => servers(),
        _ => fail("usage: bl-tunnel host|join|friends|servers …"),
    }
}

/// Packet counters per tunneled port, reported every few seconds so a failed connection
/// shows where packets stop (VU -> tunnel -> Steam -> tunnel -> VU).
#[derive(Default, Clone, PartialEq)]
struct Count {
    from_local: u64,
    to_steam: u64,
    send_errors: u64,
    from_steam: u64,
    to_local: u64,
    dropped: u64,
}

fn report(ports: &[u16], counts: &[Count], extra: Value) {
    let per: Vec<Value> = ports
        .iter()
        .zip(counts)
        .map(|(p, c)| json!({ "port": p, "fromLocal": c.from_local, "toSteam": c.to_steam, "sendErrors": c.send_errors, "fromSteam": c.from_steam, "toLocal": c.to_local, "dropped": c.dropped }))
        .collect();
    emit(json!({ "event": "stats", "ports": per, "extra": extra }));
}

/* ---------- host ---------- */

struct Peer {
    /// One socket per tunneled port, connected to the local VU server.
    sockets: Vec<UdpSocket>,
    last_seen: Instant,
}

fn host(args: &[String]) {
    let guid = arg(args, "--guid").unwrap_or_default();
    if !guid.chars().all(|c| c.is_ascii_hexdigit() || c == '-') || guid.len() > 40 {
        fail("Invalid --guid");
    }
    let name: String = arg(args, "--name").unwrap_or_default().chars().take(64).collect();
    let public = args.iter().any(|a| a == "--public");
    let anyone = public || args.iter().any(|a| a == "--anyone");
    let max: u32 = arg(args, "--max").and_then(|m| m.parse().ok()).unwrap_or(0).min(128);
    let map: String = arg(args, "--map").unwrap_or_default().chars().take(120).collect();
    let has_password = args.iter().any(|a| a == "--password");
    let ports = ports(args);

    let client = init_steam();
    let me = client.user().steam_id();
    let friends = client.friends();
    let messages = client.networking_messages();

    // Accept friends (or anyone with --anyone); everyone else is rejected. The crate's Friends
    // handle isn't Send, so the callback asks Steam directly.
    messages.session_request_callback(move |req| {
        let is_friend = |id: SteamId| unsafe {
            steamworks::sys::SteamAPI_ISteamFriends_HasFriend(
                steamworks::sys::SteamAPI_SteamFriends_v018(),
                id.raw(),
                FriendFlags::IMMEDIATE.bits() as i32,
            )
        };
        let allowed = anyone || req.remote().steam_id().is_some_and(is_friend);
        if allowed {
            req.accept();
        } else {
            req.reject();
        }
    });
    friends.set_rich_presence("bl_host", Some(&guid));
    friends.set_rich_presence("bl_name", Some(&name));
    friends.set_rich_presence("status", Some(&format!("Hosting {name}")));
    emit(json!({ "event": "ready", "mode": "host", "steamId": me.raw().to_string(), "ports": ports }));

    // Public: a Steam lobby carries the listing; only the data matters, nobody joins it.
    let lobby: Arc<std::sync::Mutex<Option<steamworks::LobbyId>>> = Arc::new(std::sync::Mutex::new(None));
    if public {
        let slot = lobby.clone();
        let info = (guid.clone(), name.clone(), map.clone(), max, has_password, me.raw());
        client.matchmaking().create_lobby(steamworks::LobbyType::Public, 250, move |r| match r { // full lobbies are hidden from searches
            Ok(id) => {
                let mm = unsafe { steamworks::sys::SteamAPI_SteamMatchmaking_v009() };
                let set = |k: &str, v: &str| unsafe {
                    let (k, v) = (std::ffi::CString::new(k).unwrap(), std::ffi::CString::new(v.replace('\0', "")).unwrap());
                    steamworks::sys::SteamAPI_ISteamMatchmaking_SetLobbyData(mm, id.raw(), k.as_ptr(), v.as_ptr());
                };
                set(LOBBY_TAG, "1");
                set("guid", &info.0);
                set("name", &info.1);
                set("map", &info.2);
                set("max", &info.3.to_string());
                set("players", "0");
                set("password", if info.4 { "1" } else { "0" });
                set("host", &info.5.to_string());
                *slot.lock().unwrap() = Some(id);
                emit(json!({ "event": "listed", "lobby": id.raw().to_string() }));
            }
            Err(e) => emit(json!({ "event": "error", "message": format!("Couldn't list the server publicly: {e}") })),
        });
    }

    let stop = Arc::new(AtomicBool::new(false));
    let commands = watch_stdin(stop.clone());
    let mut peers: HashMap<u64, Peer> = HashMap::new();
    let mut buf = vec![0u8; MAX_PACKET];
    let mut counts = vec![Count::default(); ports.len()];
    let (mut last_report, mut reported) = (Instant::now(), counts.clone());

    while !stop.load(Ordering::SeqCst) {
        client.run_callbacks();
        let mut busy = false;

        // Steam -> local server
        for (ch, port) in ports.iter().enumerate() {
            for msg in messages.receive_messages_on_channel(ch as u32, 64) {
                busy = true;
                let Some(id) = msg.identity_peer().steam_id() else { continue };
                let peer = match peers.get_mut(&id.raw()) {
                    Some(p) => p,
                    None => {
                        let sockets: Option<Vec<UdpSocket>> = ports
                            .iter()
                            .map(|p| {
                                let s = UdpSocket::bind("127.0.0.1:0").ok()?;
                                s.connect(("127.0.0.1", *p)).ok()?;
                                s.set_nonblocking(true).ok()?;
                                Some(s)
                            })
                            .collect();
                        let Some(sockets) = sockets else { continue };
                        let who = friends.get_friend(id).name();
                        emit(json!({ "event": "peer", "steamId": id.raw().to_string(), "name": who }));
                        peers.entry(id.raw()).or_insert(Peer { sockets, last_seen: Instant::now() })
                    }
                };
                peer.last_seen = Instant::now();
                counts[ch].from_steam += 1;
                match peer.sockets[ch].send(msg.data()) {
                    Ok(_) => counts[ch].to_local += 1,
                    Err(_) => counts[ch].dropped += 1,
                }
                let _ = port;
            }
        }

        // local server -> Steam
        for (id, peer) in peers.iter() {
            for (ch, sock) in peer.sockets.iter().enumerate() {
                // On Windows a UDP recv can fail with "connection reset" after an ICMP error;
                // that isn't fatal, so keep reading until the socket is really empty.
                loop {
                    let n = match sock.recv(&mut buf) {
                        Ok(n) => n,
                        Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => continue,
                        Err(_) => break,
                    };
                    busy = true;
                    counts[ch].from_local += 1;
                    let to = NetworkingIdentity::new_steam_id(SteamId::from_raw(*id));
                    match messages.send_message_to_user(to, SendFlags::UNRELIABLE_NO_NAGLE | SendFlags::AUTO_RESTART_BROKEN_SESSION, &buf[..n], ch as u32) {
                        Ok(()) => counts[ch].to_steam += 1,
                        Err(_) => counts[ch].send_errors += 1,
                    }
                }
            }
        }

        if last_report.elapsed() > Duration::from_secs(5) {
            last_report = Instant::now();
            if counts != reported {
                reported = counts.clone();
                report(&ports, &counts, json!({ "peers": peers.len() }));
            }
        }

        // Launcher commands: "players <n>" updates the public listing.
        while let Ok(cmd) = commands.try_recv() {
            if let (Some(n), Some(id)) = (cmd.strip_prefix("players ").and_then(|n| n.trim().parse::<u32>().ok()), *lobby.lock().unwrap()) {
                client.matchmaking().set_lobby_data(id, "players", &n.to_string());
            }
        }

        // Drop quiet peers.
        let gone: Vec<u64> = peers.iter().filter(|(_, p)| p.last_seen.elapsed() > PEER_TIMEOUT).map(|(id, _)| *id).collect();
        for id in gone {
            peers.remove(&id);
            emit(json!({ "event": "peer_left", "steamId": id.to_string() }));
        }

        if !busy {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    if let Some(id) = *lobby.lock().unwrap() {
        client.matchmaking().leave_lobby(id);
    }
    friends.clear_rich_presence();
    emit(json!({ "event": "stopped" }));
}

/* ---------- join ---------- */

fn join(args: &[String]) {
    let host_id: u64 = arg(args, "--host").and_then(|h| h.parse().ok()).unwrap_or_else(|| fail("Invalid --host"));
    let ports = ports(args);

    // Bind the local ports first: if VU (or another server) already uses them, say so clearly.
    let sockets: Vec<UdpSocket> = ports
        .iter()
        .map(|p| {
            let s = UdpSocket::bind(("127.0.0.1", *p)).unwrap_or_else(|e| fail(format!("Port {p} is already in use on this PC: {e}")));
            s.set_nonblocking(true).unwrap_or_else(|e| fail(e));
            s
        })
        .collect();

    let client = init_steam();
    let messages = client.networking_messages();
    let host = NetworkingIdentity::new_steam_id(SteamId::from_raw(host_id));
    // The host may answer before we have sent anything on a channel.
    messages.session_request_callback(move |req| {
        if req.remote().steam_id().is_some_and(|id| id.raw() == host_id) {
            req.accept();
        } else {
            req.reject();
        }
    });
    client.friends().set_rich_presence("status", Some("Playing on a friend's server"));
    emit(json!({ "event": "ready", "mode": "join", "ports": ports }));

    let stop = Arc::new(AtomicBool::new(false));
    let _commands = watch_stdin(stop.clone());
    // Where the local VU client sends from, per port (replies go back there).
    let mut local: Vec<Option<SocketAddr>> = vec![None; ports.len()];
    let mut connected = false;
    let mut buf = vec![0u8; MAX_PACKET];
    let mut counts = vec![Count::default(); ports.len()];
    let (mut last_report, mut reported) = (Instant::now(), counts.clone());
    let (started, mut idle_warned) = (Instant::now(), false);

    while !stop.load(Ordering::SeqCst) {
        client.run_callbacks();
        let mut busy = false;

        for (ch, sock) in sockets.iter().enumerate() {
            loop {
                let (n, from) = match sock.recv_from(&mut buf) {
                    Ok(r) => r,
                    Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => continue,
                    Err(_) => break,
                };
                busy = true;
                counts[ch].from_local += 1;
                if local[ch] != Some(from) {
                    local[ch] = Some(from);
                    emit(json!({ "event": "local", "port": ports[ch], "from": from.to_string() }));
                }
                match messages.send_message_to_user(host.clone(), SendFlags::UNRELIABLE_NO_NAGLE | SendFlags::AUTO_RESTART_BROKEN_SESSION, &buf[..n], ch as u32) {
                    Ok(()) => counts[ch].to_steam += 1,
                    Err(_) => counts[ch].send_errors += 1,
                }
            }
        }
        for (ch, sock) in sockets.iter().enumerate() {
            for msg in messages.receive_messages_on_channel(ch as u32, 64) {
                busy = true;
                if msg.identity_peer().steam_id().map(|i| i.raw()) != Some(host_id) {
                    continue;
                }
                if !connected {
                    connected = true;
                    emit(json!({ "event": "connected" }));
                }
                counts[ch].from_steam += 1;
                match local[ch].map(|to| sock.send_to(msg.data(), to)) {
                    Some(Ok(_)) => counts[ch].to_local += 1,
                    _ => counts[ch].dropped += 1,
                }
            }
        }
        if !idle_warned && started.elapsed() > Duration::from_secs(20) && counts.iter().all(|c| c.from_local == 0) {
            idle_warned = true;
            emit(json!({ "event": "idle", "message": "Venice Unleashed hasn't sent anything to the tunnel (127.0.0.1). It is connecting to the server some other way." }));
        }
        if last_report.elapsed() > Duration::from_secs(5) {
            last_report = Instant::now();
            if counts != reported {
                reported = counts.clone();
                report(&ports, &counts, json!({}));
            }
        }
        if !busy {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    client.friends().clear_rich_presence();
    emit(json!({ "event": "stopped" }));
}

/* ---------- friends ---------- */

fn friends() {
    let client = init_steam();
    let friends = client.friends();
    let list = friends.get_friends(FriendFlags::IMMEDIATE);
    for f in &list {
        // Not wrapped by the steamworks crate; fetches the friend's rich presence for this app.
        unsafe {
            let api = steamworks::sys::SteamAPI_SteamFriends_v018();
            steamworks::sys::SteamAPI_ISteamFriends_RequestFriendRichPresence(api, f.id().raw());
        }
    }
    // Rich presence arrives through callbacks.
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until {
        client.run_callbacks();
        std::thread::sleep(Duration::from_millis(50));
    }
    let hosting: Vec<Value> = list
        .iter()
        .filter_map(|f| {
            let guid = f.rich_presence("bl_host")?;
            Some(json!({
                "steamId": f.id().raw().to_string(),
                "player": f.name(),
                "guid": guid,
                "name": f.rich_presence("bl_name").unwrap_or_default(),
            }))
        })
        .collect();
    emit(json!({ "event": "friends", "hosting": hosting }));
}

/* ---------- servers ---------- */

fn servers() {
    let client = init_steam();
    let mm = client.matchmaking();
    unsafe {
        let key = std::ffi::CString::new(LOBBY_TAG).unwrap();
        let one = std::ffi::CString::new("1").unwrap();
        steamworks::sys::SteamAPI_ISteamMatchmaking_AddRequestLobbyListStringFilter(matchmaking_api(), key.as_ptr(), one.as_ptr(), steamworks::sys::ELobbyComparison::k_ELobbyComparisonEqual);
        steamworks::sys::SteamAPI_ISteamMatchmaking_AddRequestLobbyListDistanceFilter(matchmaking_api(), steamworks::sys::ELobbyDistanceFilter::k_ELobbyDistanceFilterWorldwide);
        steamworks::sys::SteamAPI_ISteamMatchmaking_AddRequestLobbyListResultCountFilter(matchmaking_api(), 100);
    }
    let result: Arc<std::sync::Mutex<Option<Result<Vec<steamworks::LobbyId>, String>>>> = Arc::new(std::sync::Mutex::new(None));
    let slot = result.clone();
    mm.request_lobby_list(move |r| {
        *slot.lock().unwrap() = Some(r.map_err(|e| e.to_string()));
    });
    let until = Instant::now() + Duration::from_secs(8);
    while result.lock().unwrap().is_none() && Instant::now() < until {
        client.run_callbacks();
        std::thread::sleep(Duration::from_millis(50));
    }
    let lobbies = match result.lock().unwrap().take() {
        Some(Ok(l)) => l,
        Some(Err(e)) => fail(format!("Steam lobby list failed: {e}")),
        None => fail("Steam didn't answer the server list request"),
    };
    let me = client.user().steam_id().raw().to_string();
    let list: Vec<Value> = lobbies
        .iter()
        .filter_map(|&id| {
            let get = |k: &str| mm.lobby_data(id, k).unwrap_or_default();
            let host = get("host");
            let guid = get("guid");
            if host.is_empty() || guid.is_empty() {
                return None;
            }
            let player = client.friends().get_friend(SteamId::from_raw(host.parse().ok()?)).name();
            Some(json!({
                "steamId": host, "guid": guid, "name": get("name"), "map": get("map"),
                "players": get("players").parse::<u32>().unwrap_or(0), "max": get("max").parse::<u32>().unwrap_or(0),
                "password": get("password") == "1", "player": player, "mine": host == me,
            }))
        })
        .collect();
    emit(json!({ "event": "servers", "servers": list }));
}
