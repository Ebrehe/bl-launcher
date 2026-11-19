//! Private servers (Venice Unleashed over the Steam tunnel): host one, list it publicly,
//! join a friend's or a public one. Same flow as the Tauri launcher's Private page.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use egui::{Color32, RichText};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::images::Images;
use crate::{api, data, vu};

const ACCENT: Color32 = Color32::from_rgb(0xf0, 0xa0, 0x30);
const GOOD: Color32 = Color32::from_rgb(0x58, 0xc0, 0x70);
const BAD: Color32 = Color32::from_rgb(0xe0, 0x60, 0x50);
const DIM: Color32 = Color32::from_rgb(0x84, 0x96, 0xa6);
const CARD: Color32 = Color32::from_rgb(0x17, 0x20, 0x29);

/// VU game mode ids (MapList.txt) offered in the rotation editor.
const VU_MODES: &[(&str, &str)] = &[
    ("ConquestLarge0", "Conquest Large"),
    ("ConquestSmall0", "Conquest"),
    ("ConquestAssaultLarge0", "Conquest Assault Large"),
    ("ConquestAssaultSmall0", "Conquest Assault"),
    ("RushLarge0", "Rush"),
    ("SquadRush0", "Squad Rush"),
    ("SquadDeathMatch0", "Squad Deathmatch"),
    ("TeamDeathMatch0", "Team Deathmatch"),
    ("TeamDeathMatchC0", "TDM Close Quarters"),
    ("GunMaster0", "Gun Master"),
    ("Domination0", "Domination"),
    ("TankSuperiority0", "Tank Superiority"),
    ("Scavenger0", "Scavenger"),
    ("CaptureTheFlag0", "Capture the Flag"),
    ("AirSuperiority0", "Air Superiority"),
];
const BOT_MODES: &[(&str, &str)] = &[("fill", "Fill the server (bots leave as players join)"), ("fixed", "Fixed number of bots"), ("balanced", "Balance the teams")];
const BOT_DIFFS: &[(&str, &str)] = &[("easy", "Easy"), ("normal", "Normal"), ("hard", "Hard"), ("expert", "Expert")];

fn mode_name(id: &str) -> &str {
    VU_MODES.iter().find(|m| m.0 == id).map(|m| m.1).unwrap_or(id)
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct BotForm {
    on: bool,
    count: u32,
    mode: String,
    difficulty: String,
    admins: String,
}

impl Default for BotForm {
    fn default() -> Self {
        BotForm { on: false, count: 12, mode: "fill".into(), difficulty: "normal".into(), admins: String::new() }
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Form {
    name: String,
    password: String,
    max_players: u32,
    public: bool,
    maps: Vec<(String, String)>,
    bots: BotForm,
    /// The host's Venice Unleashed name, learned after "Join my server" (VU doesn't store it
    /// anywhere readable); always a fun-bots admin.
    vu_name: String,
}

impl Default for Form {
    fn default() -> Self {
        Form {
            name: "My BF3 server".into(),
            password: String::new(),
            max_players: 16,
            public: false,
            maps: vec![("MP_Subway".into(), "ConquestLarge0".into()), ("MP_001".into(), "ConquestLarge0".into()), ("MP_011".into(), "TeamDeathMatch0".into())],
            bots: BotForm::default(),
            vu_name: String::new(),
        }
    }
}

fn form_file() -> std::path::PathBuf {
    crate::session::data_dir().join("private.json")
}

#[derive(Default)]
struct Shared {
    status: Option<Value>,
    bots: Option<Value>,
    busy: Option<String>,
    error: String,
    notice: Option<(String, bool)>,
    friends: Option<Result<Vec<Value>, String>>,
    friends_loading: bool,
    public: Option<Result<Vec<Value>, String>>,
    public_loading: bool,
}

#[derive(PartialEq, Clone, Copy)]
enum Phase {
    Idle,
    Starting,
    WaitingGuid,
    WaitingTunnel,
    Hosting,
}

pub struct Page {
    form: Form,
    shared: Arc<Mutex<Shared>>,
    phase: Phase,
    log: Vec<String>,
    tlog: Vec<String>,
    show_log: bool,
    peers: BTreeMap<String, String>,
    players: u64,
    joining: Option<(String, bool)>,
    manual: (String, String, String),
    passwords: BTreeMap<String, String>,
    guid_input: String,
    bots_progress: Option<Value>,
    own_join_at: Option<Instant>,
    last_peer_at: Option<Instant>,
    loaded: bool,
}

fn now() -> String {
    // HH:MM:SS local time from the system clock (good enough for a log).
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let offset = local_offset();
    let s = (t as i64 + offset).rem_euclid(86400);
    format!("{:02}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
}

fn local_offset() -> i64 {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    unsafe {
        let mut tz: TIME_ZONE_INFORMATION = std::mem::zeroed();
        let r = GetTimeZoneInformation(&mut tz);
        let bias = tz.Bias + if r == 2 { tz.DaylightBias } else { 0 };
        -(bias as i64) * 60
    }
}

/// One readable line per tunnel event (used to diagnose failed connections).
fn tunnel_line(p: &Value) -> String {
    let source = p["source"].as_str().unwrap_or("");
    let ev = p["event"].as_str().unwrap_or("");
    if ev == "stats" {
        let ports: Vec<String> = p["ports"]
            .as_array()
            .map(|l| {
                l.iter()
                    .map(|x| {
                        let n = |k: &str| x[k].as_u64().unwrap_or(0);
                        format!(
                            "{}: VU→tunnel {}, →Steam {}{}, Steam→ {}, →VU {}{}",
                            n("port"),
                            n("fromLocal"),
                            n("toSteam"),
                            if n("sendErrors") > 0 { format!(" (send errors {})", n("sendErrors")) } else { String::new() },
                            n("fromSteam"),
                            n("toLocal"),
                            if n("dropped") > 0 { format!(" (dropped {})", n("dropped")) } else { String::new() }
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let peers = p["extra"]["peers"].as_u64().map(|n| format!("  |  peers {n}")).unwrap_or_default();
        return format!("[{}] [{source}] packets  {}{peers}", now(), ports.join("  |  "));
    }
    let detail = match ev {
        "local" => format!("VU client uses {} for port {}", p["from"].as_str().unwrap_or("?"), p["port"]),
        "peer" => format!("{} connected through Steam", p["name"].as_str().or(p["steamId"].as_str()).unwrap_or("?")),
        "peer_left" => format!("{} left", p["steamId"].as_str().unwrap_or("?")),
        "error" => format!("error: {}", p["message"].as_str().unwrap_or("")),
        "idle" => p["message"].as_str().unwrap_or("idle").to_string(),
        other => other.to_string(),
    };
    format!("[{}] [{source}] {detail}", now())
}

fn push(list: &mut Vec<String>, line: String, max: usize) {
    list.push(line);
    if list.len() > max {
        list.remove(0);
    }
}

fn card<R>(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let r = egui::Frame::new().fill(CARD).corner_radius(6.0).inner_margin(14.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        body(ui)
    });
    ui.add_space(10.0);
    r.inner
}

fn heading(ui: &mut egui::Ui, t: &str) {
    ui.label(RichText::new(t).strong().size(15.0));
}

impl Page {
    pub fn new() -> Self {
        let form = std::fs::read_to_string(form_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Page {
            form,
            shared: Arc::default(),
            phase: Phase::Idle,
            log: vec![],
            tlog: vec![],
            show_log: false,
            peers: BTreeMap::new(),
            players: 0,
            joining: None,
            manual: Default::default(),
            passwords: BTreeMap::new(),
            guid_input: String::new(),
            bots_progress: None,
            own_join_at: None,
            last_peer_at: None,
            loaded: false,
        }
    }

    fn save(&self) {
        let _ = std::fs::create_dir_all(crate::session::data_dir());
        let _ = std::fs::write(form_file(), serde_json::to_string(&self.form).unwrap_or_default());
    }

    fn refresh_status(&self) {
        let sh = self.shared.clone();
        std::thread::spawn(move || {
            let st = vu::vu_status();
            let b = crate::bots::vu_bots_status();
            let mut s = sh.lock().unwrap();
            s.status = Some(st);
            s.bots = Some(b);
            vu::emit(serde_json::json!({ "source": "ui", "event": "status" }));
        });
    }

    pub fn reload(&mut self) {
        self.refresh_status();
        self.load_friends();
        self.load_public();
    }

    fn load_friends(&self) {
        let sh = self.shared.clone();
        if std::mem::replace(&mut sh.lock().unwrap().friends_loading, true) {
            return;
        }
        std::thread::spawn(move || {
            let r = vu::vu_friends().map(|v| v.as_array().cloned().unwrap_or_default());
            let mut s = sh.lock().unwrap();
            s.friends = Some(r);
            s.friends_loading = false;
            vu::emit(serde_json::json!({ "source": "ui", "event": "friends" }));
        });
    }

    fn load_public(&self) {
        let sh = self.shared.clone();
        if std::mem::replace(&mut sh.lock().unwrap().public_loading, true) {
            return;
        }
        std::thread::spawn(move || {
            let r = vu::vu_public_servers().map(|v| v.as_array().cloned().unwrap_or_default());
            let mut s = sh.lock().unwrap();
            s.public = Some(r);
            s.public_loading = false;
            vu::emit(serde_json::json!({ "source": "ui", "event": "public" }));
        });
    }

    /// Runs one action in the background (one at a time), then refreshes the status.
    fn act(&self, name: &str, ok: Option<&str>, job: impl FnOnce() -> Result<(), String> + Send + 'static) {
        {
            let mut s = self.shared.lock().unwrap();
            if s.busy.is_some() {
                return;
            }
            s.busy = Some(name.to_string());
            s.error.clear();
        }
        let (sh, ok) = (self.shared.clone(), ok.map(String::from));
        std::thread::spawn(move || {
            let r = job();
            {
                let mut s = sh.lock().unwrap();
                s.busy = None;
                match r {
                    Ok(()) => {
                        if let Some(t) = ok {
                            s.notice = Some((t, true));
                        }
                    }
                    Err(e) => s.error = e,
                }
            }
            let st = vu::vu_status();
            let b = crate::bots::vu_bots_status();
            let mut s = sh.lock().unwrap();
            s.status = Some(st);
            s.bots = Some(b);
            vu::emit(serde_json::json!({ "source": "ui", "event": "done" }));
        });
    }

    fn on_event(&mut self, p: Value) {
        let source = p["source"].as_str().unwrap_or("");
        let ev = p["event"].as_str().unwrap_or("");
        match source {
            "host" => push(&mut self.log, tunnel_line(&p), 300),
            "join" => push(&mut self.tlog, tunnel_line(&p), 300),
            _ => {}
        }
        let shared = self.shared.clone();
        let mut sh = shared.lock().unwrap();
        match (source, ev) {
            ("server", "log") => {
                let line = p["line"].as_str().unwrap_or("").to_string();
                self.learn_own_name(&line, &mut sh);
                push(&mut self.log, line, 200);
            }
            ("server", "guid") => {
                self.phase = Phase::WaitingTunnel;
                if let Some(st) = sh.status.as_mut() {
                    st["guid"] = p["guid"].clone();
                }
            }
            ("server", "players") => self.players = p["count"].as_u64().unwrap_or(0),
            ("server", "exited") => {
                self.phase = Phase::Idle;
                self.peers.clear();
                sh.notice = Some(("Your private server stopped.".into(), false));
                if let Some(st) = sh.status.as_mut() {
                    st["serverRunning"] = Value::Bool(false);
                    st["hosting"] = Value::Bool(false);
                    st["guid"] = Value::Null;
                }
            }
            ("host", "ready") => {
                self.phase = Phase::Hosting;
                sh.notice = Some((if self.form.public { "Server is up and listed publicly." } else { "Private server is up; Steam friends can join from their launcher." }.into(), true));
                drop(sh);
                self.refresh_status();
                return;
            }
            ("host", "listed") => sh.notice = Some(("Server is up and listed publicly; anyone using BL Launcher can join.".into(), true)),
            ("host", "peer") => {
                let id = p["steamId"].as_str().unwrap_or("").to_string();
                self.peers.insert(id.clone(), p["name"].as_str().unwrap_or(&id).to_string());
                self.last_peer_at = Some(Instant::now());
            }
            ("host", "peer_left") => {
                self.peers.remove(p["steamId"].as_str().unwrap_or(""));
            }
            ("host", "error") => sh.error = format!("Steam tunnel: {}", p["message"].as_str().unwrap_or("")),
            ("join", "connected") => {
                if let Some(j) = self.joining.as_mut() {
                    j.1 = true;
                }
            }
            ("join", "error") => {
                sh.error = format!("Steam tunnel: {}", p["message"].as_str().unwrap_or(""));
                self.joining = None;
            }
            ("join", "exited") => self.joining = None,
            ("ui", "start_failed") => self.phase = Phase::Idle,
            ("bots", _) => self.bots_progress = if ev.is_empty() && p["stage"] == "done" { None } else { Some(p.clone()) },
            _ => {}
        }
    }

    fn learn_own_name(&mut self, line: &str, sh: &mut Shared) {
        let Some(rest) = line.split("Player '").nth(1) else { return };
        let Some((name, tail)) = rest.split_once('\'') else { return };
        if !tail.contains("has established a connection") {
            return;
        }
        let Some(at) = self.own_join_at else { return };
        if at.elapsed().as_secs() > 180 || self.last_peer_at.is_some_and(|t| t.elapsed().as_secs() < 8) {
            return; // too late, or that one came through the tunnel
        }
        self.own_join_at = None;
        if self.form.vu_name != name {
            self.form.vu_name = name.to_string();
            self.save();
            if self.form.bots.on {
                sh.notice = Some((format!("Your VU name is {name}; it is now a bot admin. Restart the server once so F12 (bot menu) works."), true));
            }
        }
    }

    fn admins(&self) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for n in std::iter::once(self.form.vu_name.as_str()).chain(self.form.bots.admins.split(',')) {
            let n = n.trim();
            if !n.is_empty() && !out.iter().any(|x| x == n) {
                out.push(n.to_string());
            }
        }
        out
    }

    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, images: &Images, prefix: &str) {
        if !self.loaded {
            self.loaded = true;
            self.reload();
        }
        for e in vu::take_events() {
            self.on_event(e);
        }
        let (status, bots, busy, error, notice, friends, friends_loading, public, public_loading) = {
            let s = self.shared.lock().unwrap();
            (s.status.clone(), s.bots.clone(), s.busy.clone(), s.error.clone(), s.notice.clone(), s.friends.clone(), s.friends_loading, s.public.clone(), s.public_loading)
        };
        let st = status.unwrap_or(Value::Null);
        let flag = |k: &str| st[k].as_bool() == Some(true);
        let running = flag("serverRunning");
        if running && flag("hosting") {
            self.phase = Phase::Hosting;
        }
        if !running && self.phase != Phase::Idle && self.phase != Phase::Starting && !st.is_null() && busy.is_none() {
            self.phase = Phase::Idle;
        }
        if !flag("joining") && !st.is_null() && busy.is_none() && self.joining.as_ref().is_some_and(|j| j.1) {
            // tunnel closed
        }
        let guid = st["guid"].as_str().unwrap_or("").to_string();
        let is_busy = busy.is_some();
        let busy_is = |n: &str| busy.as_deref() == Some(n);

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(980.0);
                ui.label(RichText::new("Private servers").strong().size(20.0));
                ui.label(RichText::new("Host a Battlefield 3 server with Venice Unleashed for your Steam friends, or join one of theirs. Venice Unleashed servers run separately from Battlelog.").color(DIM));
                ui.add_space(6.0);
                if !error.is_empty() {
                    ui.colored_label(BAD, &error);
                }
                if let Some((t, ok)) = &notice {
                    ui.colored_label(if *ok { GOOD } else { DIM }, t);
                }
                ui.add_space(6.0);

                // ---- requirements
                card(ui, |ui| {
                    heading(ui, "Requirements");
                    let check = |ui: &mut egui::Ui, ok: bool, text: &str| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(if ok { "✔" } else { "✕" }).color(if ok { GOOD } else { BAD }).strong());
                            ui.label(text);
                        });
                    };
                    check(ui, flag("installed"), if flag("installed") { "Venice Unleashed installed" } else { "Venice Unleashed installed — get it from veniceunleashed.net and sign in once" });
                    check(ui, flag("tunnel"), "Steam tunnel (built into the launcher)");
                    ui.horizontal(|ui| {
                        check(ui, flag("hasKey"), "Server key (only for hosting)");
                        if ui.small_button("Open server folder").clicked() {
                            if let Err(e) = vu::vu_open_instance() {
                                self.shared.lock().unwrap().error = e;
                            }
                        }
                        ui.label(RichText::new("— download server.key from veniceunleashed.net/keys into it").color(DIM).size(12.0));
                    });
                    ui.label(RichText::new("Steam must be running on both PCs. Players connect through Steam's relay network, so nobody needs to open ports. Only your Steam friends can join, unless you list the server publicly.").color(DIM).size(12.0));
                });

                // ---- host
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        heading(ui, "Host a server");
                        if running {
                            ui.label(RichText::new(if self.phase == Phase::Hosting { "Online" } else { "Starting" }).color(GOOD).strong());
                        }
                    });
                    ui.add_space(4.0);
                    let mut changed = false;
                    ui.add_enabled_ui(!running, |ui| {
                        egui::Grid::new("pv-form").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                            ui.label("Server name");
                            changed |= ui.add(egui::TextEdit::singleline(&mut self.form.name).char_limit(64).desired_width(320.0)).changed();
                            ui.end_row();
                            ui.label("Password (optional)");
                            changed |= ui.add(egui::TextEdit::singleline(&mut self.form.password).char_limit(32).hint_text("No password").desired_width(200.0)).changed();
                            ui.end_row();
                            ui.label("Max players");
                            egui::ComboBox::from_id_salt("pv-max").selected_text(self.form.max_players.to_string()).show_ui(ui, |ui| {
                                for n in [8u32, 12, 16, 24, 32, 40, 48, 64] {
                                    changed |= ui.selectable_value(&mut self.form.max_players, n, n.to_string()).changed();
                                }
                            });
                            ui.end_row();
                        });
                        changed |= ui.checkbox(&mut self.form.public, "List publicly — anyone using BL Launcher can see and join this server, not only your Steam friends").changed();
                    });
                    ui.add_space(6.0);
                    changed |= self.bots_section(ui, &bots, running);
                    ui.add_space(6.0);
                    ui.label(RichText::new("Map rotation").strong());
                    if running {
                        ui.label(RichText::new(self.form.maps.iter().map(|(m, g)| format!("{} · {}", data::map_name(m), mode_name(g))).collect::<Vec<_>>().join("   →   ")).color(DIM));
                    } else {
                        let mut remove = None;
                        let n = self.form.maps.len();
                        for (i, (m, g)) in self.form.maps.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                match images.get(&api::map_image(prefix, m, "62x42")) {
                                    Some(uri) => {
                                        ui.add(egui::Image::new(uri).fit_to_exact_size(egui::vec2(46.0, 31.0)));
                                    }
                                    None => {
                                        ui.allocate_exact_size(egui::vec2(46.0, 31.0), egui::Sense::hover());
                                    }
                                }
                                egui::ComboBox::from_id_salt(("pv-map", i)).width(200.0).selected_text(data::map_name(m)).show_ui(ui, |ui| {
                                    for (id, label) in data::MAPS {
                                        if ui.selectable_label(m == id, *label).clicked() {
                                            *m = id.to_string();
                                            changed = true;
                                        }
                                    }
                                });
                                egui::ComboBox::from_id_salt(("pv-mode", i)).width(190.0).selected_text(mode_name(g)).show_ui(ui, |ui| {
                                    for (id, label) in VU_MODES {
                                        if ui.selectable_label(g == id, *label).clicked() {
                                            *g = id.to_string();
                                            changed = true;
                                        }
                                    }
                                });
                                if ui.add_enabled(n > 1, egui::Button::new("✕")).on_hover_text("Remove map").clicked() {
                                    remove = Some(i);
                                }
                            });
                        }
                        if let Some(i) = remove {
                            self.form.maps.remove(i);
                            changed = true;
                        }
                        if ui.add_enabled(self.form.maps.len() < 30, egui::Button::new("+ Add map")).clicked() {
                            self.form.maps.push(("MP_001".into(), "ConquestLarge0".into()));
                            changed = true;
                        }
                    }
                    if changed {
                        self.save();
                    }
                    let phase_text = match self.phase {
                        Phase::Starting => Some("Starting the Venice Unleashed server…".to_string()),
                        Phase::WaitingGuid => Some("Waiting for the server to register with Venice Unleashed…".into()),
                        Phase::WaitingTunnel => Some("Server registered, opening the Steam tunnel…".into()),
                        Phase::Hosting => Some(if self.form.public {
                            format!("Hosting publicly. It appears under \"Public servers\" for everyone using BL Launcher{}.", if self.players > 0 { format!(" · {} playing", self.players) } else { String::new() })
                        } else {
                            format!("Hosting. Your Steam friends see this server under \"Friends' servers\" in their launcher.{}", if self.players > 0 { format!(" · {} playing", self.players) } else { String::new() })
                        }),
                        Phase::Idle => None,
                    };
                    if let Some(t) = phase_text {
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if running && self.phase != Phase::Hosting {
                                ui.spinner();
                            }
                            ui.label(RichText::new(t).color(ACCENT));
                        });
                    }
                    if running && guid.is_empty() {
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut self.guid_input).hint_text("Server GUID (if it doesn't appear by itself, copy it from the log)").desired_width(420.0));
                            if ui.button("Use GUID").clicked() {
                                let g = self.guid_input.clone();
                                self.act("guid", None, move || vu::vu_set_guid(g));
                            }
                        });
                    }
                    if !self.peers.is_empty() {
                        ui.label(format!("Connected ({}): {}", self.peers.len(), self.peers.values().cloned().collect::<Vec<_>>().join(", ")));
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let primary = |t: &str| egui::Button::new(RichText::new(t).strong().color(Color32::BLACK)).fill(ACCENT);
                        if running {
                            if ui.add_enabled(!is_busy && !guid.is_empty(), primary(if busy_is("own") { "Starting VU…" } else { "Join my server" })).clicked() {
                                self.own_join_at = Some(Instant::now());
                                let pw = Some(self.form.password.clone()).filter(|p| !p.is_empty());
                                self.act("own", Some("Venice Unleashed is starting and joining your server…"), move || vu::vu_join_own(pw));
                            }
                            if ui.add_enabled(!is_busy, egui::Button::new(RichText::new(if busy_is("stop") { "Stopping…" } else { "Stop server" }).color(BAD))).clicked() {
                                self.act("stop", None, || {
                                    vu::vu_host_stop();
                                    Ok(())
                                });
                            }
                        } else {
                            let ready = flag("installed") && flag("hasKey") && flag("tunnel");
                            if ui.add_enabled(!is_busy && ready, primary(if busy_is("start") { "Starting…" } else { "Start server" })).clicked() {
                                self.log.clear();
                                self.players = 0;
                                self.phase = Phase::Starting;
                                let b = &self.form.bots;
                                let bots_installed = bots.as_ref().is_some_and(|v| v["installed"].as_bool() == Some(true));
                                let opts = vu::HostOptions {
                                    name: self.form.name.clone(),
                                    password: self.form.password.clone(),
                                    max_players: self.form.max_players,
                                    maps: self.form.maps.clone(),
                                    public: self.form.public,
                                    bots: (b.on && bots_installed).then(|| crate::bots::BotOptions { count: b.count, mode: b.mode.clone(), difficulty: b.difficulty.clone(), admins: self.admins() }),
                                };
                                let sh = self.shared.clone();
                                self.act("start", None, move || {
                                    let r = vu::vu_host_start(opts);
                                    if r.is_err() {
                                        vu::emit(serde_json::json!({ "source": "ui", "event": "start_failed" }));
                                    }
                                    let _ = sh;
                                    r
                                });
                            }
                        }
                        if ui.small_button(if self.show_log { "Hide log" } else { "Show log" }).clicked() {
                            self.show_log = !self.show_log;
                        }
                        if !self.log.is_empty() && ui.small_button("Copy log").clicked() {
                            ui.ctx().copy_text(self.log.join("\n"));
                        }
                    });
                    if self.phase == Phase::Starting && busy.is_none() && running {
                        self.phase = Phase::WaitingGuid;
                    }
                    if self.show_log {
                        log_box(ui, "server-log", &self.log, "No output yet.");
                    }
                });

                // ---- public servers
                let can_join = flag("installed") && flag("tunnel") && !running;
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        heading(ui, "Public servers");
                        if ui.add_enabled(!public_loading, egui::Button::new(if public_loading { "Checking Steam…" } else { "Refresh" })).clicked() {
                            self.load_public();
                        }
                    });
                    ui.label(RichText::new("Servers that BL Launcher users listed publicly. You connect through Steam, so nobody needs open ports.").color(DIM).size(12.0));
                    match &public {
                        None if !public_loading => {
                            ui.label(RichText::new("Press Refresh to load the list.").color(DIM));
                        }
                        Some(Err(e)) => {
                            ui.colored_label(BAD, e);
                        }
                        Some(Ok(list)) if list.is_empty() => {
                            ui.label(RichText::new("No public servers right now.").color(DIM));
                        }
                        Some(Ok(list)) => {
                            for h in list {
                                self.server_row(ui, images, prefix, h, can_join && !is_busy, true);
                            }
                        }
                        _ => {}
                    }
                });

                // ---- friends' servers
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        heading(ui, "Friends' servers");
                        if ui.add_enabled(!friends_loading, egui::Button::new(if friends_loading { "Checking Steam…" } else { "Refresh" })).clicked() {
                            self.load_friends();
                        }
                    });
                    match &friends {
                        None if !friends_loading => {
                            ui.label(RichText::new("Press Refresh to see which Steam friends are hosting.").color(DIM));
                        }
                        Some(Err(e)) => {
                            ui.colored_label(BAD, e);
                        }
                        Some(Ok(list)) if list.is_empty() => {
                            ui.label(RichText::new("None of your Steam friends is hosting right now.").color(DIM));
                        }
                        Some(Ok(list)) => {
                            for h in list {
                                self.server_row(ui, images, prefix, h, flag("installed") && flag("tunnel") && !running && !is_busy, false);
                            }
                        }
                        _ => {}
                    }
                    if let Some((name, connected)) = self.joining.clone() {
                        ui.horizontal(|ui| {
                            ui.label(if connected { format!("Connected to {name} through Steam.") } else { format!("Opening the Steam tunnel to {name}…") });
                            if ui.small_button("Close tunnel").clicked() {
                                vu::vu_join_stop();
                                self.joining = None;
                            }
                        });
                    }
                    if !self.tlog.is_empty() {
                        egui::CollapsingHeader::new("Tunnel log").show(ui, |ui| {
                            log_box(ui, "tunnel-log", &self.tlog, "");
                            if ui.small_button("Copy log").clicked() {
                                ui.ctx().copy_text(self.tlog.join("\n"));
                            }
                        });
                    }
                    egui::CollapsingHeader::new("Join with a Steam ID and server GUID").show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut self.manual.0).hint_text("Host Steam ID (64-bit)").desired_width(180.0));
                            ui.add(egui::TextEdit::singleline(&mut self.manual.1).hint_text("Server GUID").desired_width(260.0));
                            ui.add(egui::TextEdit::singleline(&mut self.manual.2).hint_text("Password (optional)").desired_width(140.0));
                            if ui.add_enabled(flag("installed") && flag("tunnel") && !is_busy, egui::Button::new("Join")).clicked() {
                                let (id, g, pw) = (self.manual.0.trim().to_string(), self.manual.1.trim().to_string(), self.manual.2.trim().to_string());
                                self.joining = Some(("the server".into(), false));
                                self.act("join-manual", Some("Venice Unleashed is starting and connecting through Steam…"), move || vu::vu_join(id, g, Some(pw).filter(|p| !p.is_empty())));
                            }
                        });
                    });
                });
            });
        });
        if is_busy || self.phase != Phase::Idle && self.phase != Phase::Hosting {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
    }

    fn server_row(&mut self, ui: &mut egui::Ui, images: &Images, prefix: &str, h: &Value, can_join: bool, public: bool) {
        let steam_id = h["steamId"].as_str().unwrap_or("").to_string();
        let guid = h["guid"].as_str().unwrap_or("").to_string();
        let name = h["name"].as_str().unwrap_or("Server").to_string();
        let player = h["player"].as_str().unwrap_or("").to_string();
        let has_pw = h["password"].as_bool().unwrap_or(!public);
        ui.horizontal(|ui| {
            let map = h["map"].as_str().unwrap_or("");
            let (m, g) = map.split_once(' ').unwrap_or((map, ""));
            if !m.is_empty() {
                match images.get(&api::map_image(prefix, m, "62x42")) {
                    Some(uri) => {
                        ui.add(egui::Image::new(uri).fit_to_exact_size(egui::vec2(46.0, 31.0)));
                    }
                    None => {
                        ui.allocate_exact_size(egui::vec2(46.0, 31.0), egui::Sense::hover());
                    }
                }
            }
            ui.vertical(|ui| {
                ui.label(RichText::new(format!("{}{name}", if public && has_pw { "🔒 " } else { "" })).strong());
                let mut sub = vec![];
                if !m.is_empty() {
                    sub.push(format!("{}{}", data::map_name(m), if g.is_empty() { String::new() } else { format!(" · {}", mode_name(g)) }));
                }
                if !player.is_empty() {
                    sub.push(format!("Hosted by {player}"));
                }
                ui.label(RichText::new(sub.join(" · ")).size(12.0).color(DIM));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if h["mine"].as_bool() == Some(true) {
                    ui.label(RichText::new("Your server").color(GOOD));
                } else {
                    let b = egui::Button::new(RichText::new("Join").strong().color(Color32::BLACK)).fill(ACCENT);
                    if ui.add_enabled(can_join, b).clicked() {
                        let pw = self.passwords.get(&steam_id).cloned().filter(|p| !p.is_empty());
                        self.joining = Some((if name.is_empty() { player.clone() } else { name.clone() }, false));
                        let (id, g) = (steam_id.clone(), guid.clone());
                        self.act(&format!("join-{steam_id}"), Some("Venice Unleashed is starting and connecting through Steam…"), move || vu::vu_join(id, g, pw));
                    }
                    if has_pw {
                        let pw = self.passwords.entry(steam_id.clone()).or_default();
                        ui.add(egui::TextEdit::singleline(pw).hint_text("Password").char_limit(32).desired_width(110.0));
                    }
                }
                if public {
                    ui.label(format!("{} / {}", h["players"].as_u64().unwrap_or(0), h["max"].as_u64().map(|n| n.to_string()).unwrap_or("?".into())));
                }
            });
        });
        ui.add_space(4.0);
    }

    /// Returns true when the form changed.
    fn bots_section(&mut self, ui: &mut egui::Ui, bots: &Option<Value>, running: bool) -> bool {
        let mut changed = false;
        let installed = bots.as_ref().is_some_and(|v| v["installed"].as_bool() == Some(true));
        let version = bots.as_ref().and_then(|v| v["version"].as_str()).unwrap_or("").to_string();
        let p = self.bots_progress.clone();
        let progress = p.as_ref().map(|p| match p["stage"].as_str().unwrap_or("") {
            "checking" => "Checking GitHub…".to_string(),
            "download" => format!(
                "Downloading… {} / {} MB",
                p["done"].as_u64().unwrap_or(0) / 1_048_576,
                p["total"].as_u64().filter(|t| *t > 0).map(|t| (t / 1_048_576).to_string()).unwrap_or("~115".into())
            ),
            "extract" => "Extracting…".into(),
            "done" => "Installed".into(),
            _ => "…".into(),
        });
        if p.as_ref().is_some_and(|p| p["stage"] == "done") {
            self.bots_progress = None;
        }
        ui.label(RichText::new("Bots").strong());
        let install_btn = |ui: &mut egui::Ui, label: &str| -> bool { ui.add_enabled(p.is_none() && !running, egui::Button::new(label)).clicked() };
        if !installed {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Bots come from the fun-bots mod (github.com/Joe91/fun-bots), about 120 MB.").color(DIM));
                if let Some(t) = &progress {
                    ui.spinner();
                    ui.label(t);
                } else if install_btn(ui, "Install fun-bots") {
                    self.install_bots();
                }
            });
            return false;
        }
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!running, |ui| {
                changed |= ui.checkbox(&mut self.form.bots.on, "Add bots").changed();
            });
            ui.label(RichText::new(format!("fun-bots {version}")).color(DIM));
            if let Some(t) = &progress {
                ui.spinner();
                ui.label(t);
            } else if install_btn(ui, "Update") {
                self.install_bots();
            }
        });
        if self.form.bots.on {
            ui.add_enabled_ui(!running, |ui| {
                egui::Grid::new("pv-bots").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    ui.label("Number of bots");
                    egui::ComboBox::from_id_salt("bot-count").selected_text(self.form.bots.count.to_string()).show_ui(ui, |ui| {
                        for n in [4u32, 8, 12, 16, 20, 24, 32, 40, 48, 60] {
                            changed |= ui.selectable_value(&mut self.form.bots.count, n, n.to_string()).changed();
                        }
                    });
                    ui.end_row();
                    ui.label("Mode");
                    let cur = BOT_MODES.iter().find(|m| m.0 == self.form.bots.mode).map(|m| m.1).unwrap_or("");
                    egui::ComboBox::from_id_salt("bot-mode").width(300.0).selected_text(cur).show_ui(ui, |ui| {
                        for (k, l) in BOT_MODES {
                            changed |= ui.selectable_value(&mut self.form.bots.mode, k.to_string(), *l).changed();
                        }
                    });
                    ui.end_row();
                    ui.label("Difficulty");
                    let cur = BOT_DIFFS.iter().find(|m| m.0 == self.form.bots.difficulty).map(|m| m.1).unwrap_or("");
                    egui::ComboBox::from_id_salt("bot-diff").selected_text(cur).show_ui(ui, |ui| {
                        for (k, l) in BOT_DIFFS {
                            changed |= ui.selectable_value(&mut self.form.bots.difficulty, k.to_string(), *l).changed();
                        }
                    });
                    ui.end_row();
                    ui.label("Bot menu (F12) admins");
                    let hint = if self.form.vu_name.is_empty() { "Venice Unleashed names, comma separated (e.g. PlayerOne, PlayerTwo)".to_string() } else { format!("{} (you), …", self.form.vu_name) };
                    changed |= ui.add(egui::TextEdit::singleline(&mut self.form.bots.admins).hint_text(hint).desired_width(360.0)).changed();
                    ui.end_row();
                });
            });
            let me = if self.form.vu_name.is_empty() {
                "Your own name is added automatically the first time you use \"Join my server\" (then restart the server once). ".to_string()
            } else {
                format!("You ({}) are always an admin. ", self.form.vu_name)
            };
            ui.label(RichText::new(me + "Bots only move on maps fun-bots has paths for (most original and DLC maps). Settings saved in the F12 menu override these.").color(DIM).size(12.0));
        }
        changed
    }

    fn install_bots(&mut self) {
        self.bots_progress = Some(serde_json::json!({ "stage": "checking" }));
        let sh = self.shared.clone();
        std::thread::spawn(move || {
            let r = crate::bots::vu_bots_install();
            {
                let mut s = sh.lock().unwrap();
                match r {
                    Ok(v) => s.notice = Some((format!("fun-bots {v} installed"), true)),
                    Err(e) => s.error = format!("fun-bots: {e}"),
                }
                s.bots = Some(crate::bots::vu_bots_status());
            }
            vu::emit(serde_json::json!({ "source": "bots", "stage": "done" }));
        });
    }
}

fn log_box(ui: &mut egui::Ui, id: &str, lines: &[String], empty: &str) {
    egui::Frame::new().fill(Color32::from_rgb(0x0b, 0x0f, 0x14)).corner_radius(4.0).inner_margin(8.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::ScrollArea::vertical().id_salt(id).max_height(260.0).stick_to_bottom(true).show(ui, |ui| {
            if lines.is_empty() {
                ui.label(RichText::new(empty).color(DIM));
            }
            for l in lines {
                ui.label(RichText::new(l).size(11.5).color(Color32::from_gray(200)));
            }
        });
    });
}
