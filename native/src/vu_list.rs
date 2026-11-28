//! The "Venice Unleashed" tab of the server list: every VU community server bflist.io can
//! see (VU has no public list of its own; some servers are missing), joined directly with
//! `vu://join/<guid>` (no Steam tunnel, no Battlelog).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::{Color32, RichText};
use egui_extras::{Column, TableBuilder};
use serde_json::Value;

use crate::images::Images;
use crate::{api, data, vu};

const ACCENT: Color32 = Color32::from_rgb(0xf0, 0xa0, 0x30);
const GOOD: Color32 = Color32::from_rgb(0x58, 0xc0, 0x70);
const BAD: Color32 = Color32::from_rgb(0xe0, 0x60, 0x50);
const DIM: Color32 = Color32::from_rgb(0x84, 0x96, 0xa6);

#[derive(Default)]
struct State {
    servers: Vec<Value>,
    loading: bool,
    error: String,
    /// Venice Unleashed is installed (checked on each refresh).
    installed: bool,
    joining: bool,
    notice: Option<(String, bool)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Key {
    Name,
    Map,
    Players,
    Ping,
}

pub struct List {
    state: Arc<Mutex<State>>,
    loaded: bool,
    selected: Option<String>,
    password: String,
    hide_empty: bool,
    sort: (Key, bool),
    pings: Arc<Mutex<HashMap<String, Option<u32>>>>,
}

/// A server's game type as bflist reports it ("ConquestLarge", no index); mods add their own.
fn mode_name(g: &str) -> String {
    match g {
        "ConquestLarge" => "Conquest Large",
        "ConquestSmall" => "Conquest",
        "ConquestAssaultLarge" => "Conquest Assault Large",
        "ConquestAssaultSmall" | "ConquestAssaultSmall1" => "Conquest Assault",
        "RushLarge" => "Rush",
        "SquadRush" => "Squad Rush",
        "SquadDeathMatch" => "Squad Deathmatch",
        "TeamDeathMatch" => "Team Deathmatch",
        "TeamDeathMatchC" => "TDM Close Quarters",
        "GunMaster" => "Gun Master",
        "Domination" => "Conquest Domination",
        "TankSuperiority" => "Tank Superiority",
        "Scavenger" => "Scavenger",
        "CaptureTheFlag" => "Capture the Flag",
        "AirSuperiority" => "Air Superiority",
        "SkirmishStd" => "Skirmish",
        "TrainingStd" => "Training",
        "AdvanceAndSecureStd" => "Advance & Secure",
        other => other,
    }
    .to_string()
}

fn str_of<'a>(s: &'a Value, k: &str) -> &'a str {
    s[k].as_str().unwrap_or("")
}

fn num(s: &Value, k: &str) -> u64 {
    s[k].as_u64().unwrap_or(0)
}

fn map_label(s: &Value) -> String {
    let label = str_of(s, "mapLabel");
    if label.is_empty() { data::map_name(str_of(s, "map")).to_string() } else { label.to_string() }
}

/// "1:05:12" / "12:34".
fn duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// A bflist server's round: which round, how long it has run, and the teams' tickets as bars
/// (tickets count down in Conquest/Rush and up to the target score in deathmatch modes).
pub fn round_info(ui: &mut egui::Ui, server: &Value) {
    let mut parts = vec![];
    let (played, total) = (num(server, "roundsPlayed"), num(server, "roundsTotal"));
    if total > 0 {
        parts.push(format!("Round {} of {total}", (played + 1).min(total)));
    }
    if let Some(t) = server["roundTime"].as_u64() {
        parts.push(format!("{} played", duration(t)));
    }
    let target = num(server, "targetScore");
    if target > 0 {
        parts.push(format!("first to {target}"));
    }
    if !parts.is_empty() {
        ui.label(RichText::new(parts.join(" · ")).size(12.0));
    }
    let tickets: Vec<f64> = server["teams"].as_array().map(|t| t.iter().filter_map(|v| v["tickets"].as_f64()).collect()).unwrap_or_default();
    if tickets.len() < 2 || tickets.iter().all(|t| *t <= 0.0) {
        return;
    }
    let max = tickets.iter().cloned().fold(target as f64, f64::max).max(1.0);
    let lead = tickets.iter().cloned().fold(f64::MIN, f64::max);
    for (i, t) in tickets.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.add_sized([48.0, 14.0], egui::Label::new(RichText::new(format!("Team {}", i + 1)).size(11.0).color(DIM)));
            let (rect, _) = ui.allocate_exact_size(egui::vec2(200.0, 8.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, 2.0, Color32::from_gray(45));
            let w = (*t / max).clamp(0.0, 1.0) as f32;
            let color = if *t >= lead && tickets.iter().filter(|x| **x >= lead).count() == 1 { ACCENT } else { Color32::from_gray(150) };
            ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() * w, 8.0)), 2.0, color);
            ui.label(RichText::new(format!("{}", t.round())).size(11.0));
        });
    }
}

/// A VU bot (fun-bots and the like): bots have no ping, bflist reports 65535 for them (as for a
/// player still loading, for a moment). Venice Unleashed's own browser doesn't count them.
pub fn is_bot(p: &Value) -> bool {
    p["ping"].as_i64().map_or(true, |x| !(0..65535).contains(&x))
}

/// (people, bots) on a VU server; without a player list, numPlayers people.
fn counts(s: &Value) -> (u64, u64) {
    match s["players"].as_array() {
        Some(ps) if !ps.is_empty() => {
            let bots = ps.iter().filter(|p| is_bot(p)).count() as u64;
            (ps.len() as u64 - bots, bots)
        }
        _ => (num(s, "numPlayers"), 0),
    }
}

/// A bflist server's players, team by team (score, K/D, ping), best score first; `name`
/// draws the name cell (the server list makes it a link to the soldier). With `bots` (VU),
/// players without a ping are counted and marked as bots.
pub fn scoreboard(ui: &mut egui::Ui, server: &Value, salt: &str, bots: bool, mut name: impl FnMut(&mut egui::Ui, &Value)) {
    let players = server["players"].as_array().cloned().unwrap_or_default();
    if players.is_empty() {
        return;
    }
    let teams = server["teams"].as_array().cloned().unwrap_or_default();
    let mut ids: Vec<u64> = players.iter().map(|p| num(p, "team")).collect();
    ids.sort();
    ids.dedup();
    // Team 0 are players still joining: last.
    ids.sort_by_key(|t| (*t == 0, *t));
    for t in ids {
        let mut ps: Vec<&Value> = players.iter().filter(|p| num(p, "team") == t).collect();
        ps.sort_by_key(|p| std::cmp::Reverse(p["score"].as_i64().unwrap_or(0)));
        let tickets = t.checked_sub(1).and_then(|i| teams.get(i as usize)).and_then(|v| v["tickets"].as_f64());
        let title = match t {
            0 => "Joining".to_string(),
            _ => format!("Team {t}{}", tickets.map(|x| format!(" · {} tickets", x.round())).unwrap_or_default()),
        };
        let nbots = if bots { ps.iter().filter(|p| is_bot(p)).count() } else { 0 };
        let count = match nbots {
            0 => ps.len().to_string(),
            b if b == ps.len() => format!("{b} bots"),
            b => format!("{} + {b} bots", ps.len() - b),
        };
        ui.label(RichText::new(format!("{title} ({count})")).strong().size(12.0).color(ACCENT));
        egui::Grid::new((salt, "team", t)).num_columns(4).spacing([10.0, 2.0]).striped(true).show(ui, |ui| {
            for h in ["", "SCORE", "K / D", "PING"] {
                ui.label(RichText::new(h).size(10.0).color(DIM));
            }
            ui.end_row();
            for p in ps {
                ui.allocate_ui_with_layout(egui::vec2(150.0, 16.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(150.0);
                    ui.set_max_width(150.0);
                    name(ui, p);
                });
                ui.label(p["score"].as_i64().unwrap_or(0).to_string());
                ui.label(format!("{} / {}", p["kills"].as_i64().unwrap_or(0), p["deaths"].as_i64().unwrap_or(0)));
                // 65535: no ping (bots, or players still loading).
                let ping = match p["ping"].as_i64().filter(|x| (0..65535).contains(x)) {
                    Some(x) => x.to_string(),
                    None if bots => "bot".into(),
                    None => "—".into(),
                };
                ui.label(RichText::new(ping).color(DIM));
                ui.end_row();
            }
        });
        ui.add_space(6.0);
    }
}

impl List {
    pub fn new() -> Self {
        List {
            state: Arc::default(),
            loaded: false,
            selected: None,
            password: String::new(),
            hide_empty: false,
            sort: (Key::Players, false),
            pings: Arc::default(),
        }
    }

    pub fn reload(&self, ctx: &egui::Context) {
        let (state, pings, ctx) = (self.state.clone(), self.pings.clone(), ctx.clone());
        if std::mem::replace(&mut state.lock().unwrap().loading, true) {
            return;
        }
        std::thread::spawn(move || {
            let installed = vu::vu_installed();
            let result = vu::vu_community_servers();
            let ips: Vec<String> = {
                let mut s = state.lock().unwrap();
                s.loading = false;
                s.installed = installed;
                match result {
                    Ok(list) => {
                        s.servers = list;
                        s.error.clear();
                    }
                    Err(e) => s.error = e,
                }
                let known = pings.lock().unwrap();
                s.servers.iter().map(|v| str_of(v, "ip").to_string()).filter(|ip| !ip.is_empty() && !known.contains_key(ip)).collect()
            };
            ctx.request_repaint();
            let ips: Vec<String> = ips.into_iter().collect::<std::collections::BTreeSet<_>>().into_iter().collect();
            for chunk in ips.chunks(32) {
                let got: Vec<(String, Option<u32>)> = std::thread::scope(|sc| {
                    let hs: Vec<_> = chunk.iter().map(|ip| sc.spawn(move || (ip.clone(), api::ping(ip)))).collect();
                    hs.into_iter().filter_map(|h| h.join().ok()).collect()
                });
                pings.lock().unwrap().extend(got);
                ctx.request_repaint();
            }
        });
    }

    fn join(&self, ctx: &egui::Context, guid: String, name: String, password: Option<String>) {
        let (state, ctx) = (self.state.clone(), ctx.clone());
        {
            let mut s = state.lock().unwrap();
            if s.joining {
                return;
            }
            s.joining = true;
            s.notice = Some((format!("Starting Venice Unleashed for {name}…"), true));
        }
        std::thread::spawn(move || {
            let r = vu::vu_join_server(guid, password);
            let mut s = state.lock().unwrap();
            s.joining = false;
            s.notice = Some(match r {
                Ok(()) => (format!("Venice Unleashed is joining {name}."), true),
                Err(e) => (e, false),
            });
            ctx.request_repaint();
        });
    }

    /// The tab's content below the top bar; `tabs` draws the server-list tab row.
    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, images: &Images, prefix: &str, search: &str, tabs: impl FnOnce(&mut egui::Ui)) {
        if !self.loaded {
            self.loaded = true;
            self.reload(ctx);
        }
        let (servers, loading, error, installed, joining, notice) = {
            let s = self.state.lock().unwrap();
            (s.servers.clone(), s.loading, s.error.clone(), s.installed, s.joining, s.notice.clone())
        };
        let pings = self.pings.lock().unwrap().clone();
        let ping_of = |s: &Value| pings.get(str_of(s, "ip")).copied().flatten();
        let q = search.trim().to_lowercase();
        let mut list: Vec<&Value> = servers
            .iter()
            .filter(|s| !self.hide_empty || counts(s).0 > 0)
            .filter(|s| q.is_empty() || [str_of(s, "name").to_string(), map_label(s), mode_name(str_of(s, "gameType"))].iter().any(|t| t.to_lowercase().contains(&q)))
            .collect();
        let (key, asc) = self.sort;
        list.sort_by(|a, b| {
            use std::cmp::Ordering;
            let o = match key {
                Key::Name => str_of(a, "name").to_lowercase().cmp(&str_of(b, "name").to_lowercase()),
                Key::Map => map_label(a).cmp(&map_label(b)),
                Key::Players => counts(a).cmp(&counts(b)),
                Key::Ping => match (ping_of(a), ping_of(b)) {
                    (Some(x), Some(y)) => x.cmp(&y),
                    (Some(_), None) => return Ordering::Less,
                    (None, Some(_)) => return Ordering::Greater,
                    (None, None) => Ordering::Equal,
                },
            };
            let o = if asc { o } else { o.reverse() };
            o.then_with(|| str_of(a, "name").cmp(str_of(b, "name")))
        });

        // ---- details of the selected server
        let selected = self.selected.as_ref().and_then(|g| servers.iter().find(|s| str_of(s, "guid") == g)).cloned();
        let mut join: Option<(String, String, Option<String>)> = None;
        if let Some(s) = &selected {
            egui::Panel::right("vu-detail").exact_size(340.0).show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.add_space(8.0);
                    let map = str_of(s, "map");
                    match images.get(&api::map_image(prefix, map, "992x164")) {
                        Some(uri) => {
                            ui.add(egui::Image::new(uri).fit_to_exact_size(egui::vec2(316.0, 52.0)).corner_radius(3.0));
                        }
                        None => {
                            ui.allocate_exact_size(egui::vec2(316.0, 52.0), egui::Sense::hover());
                        }
                    }
                    ui.add_space(6.0);
                    ui.label(RichText::new(str_of(s, "name")).strong().size(16.0));
                    ui.label(RichText::new(format!("{} · {}", map_label(s), mode_name(str_of(s, "gameType")))).color(DIM));
                    let ((n, nbots), max) = (counts(s), num(s, "maxPlayers"));
                    let mut facts = vec![format!("{n} / {max} players{}", if nbots > 0 { format!(" + {nbots} bots") } else { String::new() })];
                    if let Some(ms) = ping_of(s) {
                        facts.push(format!("{ms} ms"));
                    }
                    ui.label(facts.join(" · "));
                    let mut small = vec![];
                    if !str_of(s, "ip").is_empty() {
                        small.push(format!("{}:{}", str_of(s, "ip"), num(s, "port")));
                    }
                    if !str_of(s, "version").is_empty() {
                        small.push(format!("VU build {}", str_of(s, "version")));
                    }
                    ui.label(RichText::new(small.join(" · ")).color(DIM).size(11.0));
                    ui.add_space(4.0);
                    round_info(ui, s);
                    ui.add_space(8.0);

                    let has_pw = s["password"].as_bool() == Some(true);
                    if has_pw {
                        ui.add(egui::TextEdit::singleline(&mut self.password).hint_text("Server password").char_limit(32).desired_width(316.0));
                    }
                    let b = egui::Button::new(RichText::new("Join").strong().color(Color32::BLACK)).fill(ACCENT).min_size(egui::vec2(316.0, 32.0));
                    let can = installed && !joining && (!has_pw || !self.password.trim().is_empty());
                    let r = ui.add_enabled(can, b);
                    let r = if !installed { r.on_disabled_hover_text("Venice Unleashed isn't installed (veniceunleashed.net)") } else { r };
                    if r.clicked() {
                        join = Some((str_of(s, "guid").to_string(), str_of(s, "name").to_string(), Some(self.password.trim().to_string()).filter(|p| !p.is_empty())));
                    }
                    if let Some((t, ok)) = &notice {
                        ui.colored_label(if *ok { GOOD } else { BAD }, t);
                    }
                    if !installed {
                        ui.label(RichText::new("Venice Unleashed isn't installed. Get it from veniceunleashed.net and sign in once.").color(DIM).size(12.0));
                    }

                    ui.add_space(10.0);
                    scoreboard(ui, s, "vu", true, |ui, p| {
                        let text = RichText::new(str_of(p, "name"));
                        ui.add(egui::Label::new(if is_bot(p) { text.color(DIM) } else { text }).truncate());
                    });
                });
            });
        }

        // ---- the list
        let mut clicked: Option<(String, bool)> = None;
        let mut sort_by: Option<Key> = None;
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                tabs(ui);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !servers.is_empty() {
                        let total: u64 = servers.iter().map(|s| counts(s).0).sum();
                        ui.label(RichText::new(format!("Showing {} of {} servers · {total} players online", list.len(), servers.len())).color(DIM).size(12.0))
                            .on_hover_text("People only: bots aren't counted");
                    }
                    ui.checkbox(&mut self.hide_empty, "Hide empty").on_hover_text("Hide servers without people (bots only, or nobody)");
                });
            });
            ui.label(RichText::new("Community servers running Venice Unleashed, from bflist.io (some servers can't be reached by it and are missing). Joining opens Venice Unleashed, not Battlelog.").color(DIM).size(11.0));
            ui.add_space(4.0);
            if loading && servers.is_empty() {
                ui.centered_and_justified(|ui| ui.spinner());
                return;
            }
            if !error.is_empty() {
                ui.colored_label(BAD, &error);
            }
            if list.is_empty() && !loading {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(if servers.is_empty() { "No Venice Unleashed servers right now." } else { "No server matches." }).color(DIM));
                });
                return;
            }
            TableBuilder::new(ui)
                .striped(true)
                .sense(egui::Sense::click())
                .column(Column::exact(56.0))
                .column(Column::remainder().at_least(120.0).clip(true))
                .column(Column::exact(180.0).clip(true))
                .column(Column::exact(130.0))
                .column(Column::exact(58.0))
                .header(22.0, |mut h| {
                    for (t, k) in [("", None), ("SERVER", Some(Key::Name)), ("MAP / MODE", Some(Key::Map)), ("PLAYERS", Some(Key::Players)), ("PING", Some(Key::Ping))] {
                        h.col(|ui| {
                            let arrow = match k {
                                Some(k) if k == key => if asc { " ▲" } else { " ▼" },
                                _ => "",
                            };
                            let text = RichText::new(format!("{t}{arrow}")).color(if arrow.is_empty() { DIM } else { ACCENT }).size(11.0);
                            match k {
                                Some(k) => {
                                    if ui.add(egui::Button::new(text).frame(false)).on_hover_text("Sort").clicked() {
                                        sort_by = Some(k);
                                    }
                                }
                                None => {
                                    ui.label(text);
                                }
                            }
                        });
                    }
                })
                .body(|body| {
                    body.rows(42.0, list.len(), |mut row| {
                        let s = list[row.index()];
                        let guid = str_of(s, "guid");
                        row.set_selected(self.selected.as_deref() == Some(guid));
                        row.col(|ui| match images.get(&api::map_image(prefix, str_of(s, "map"), "62x42")) {
                            Some(uri) => {
                                ui.add(egui::Image::new(uri).fit_to_exact_size(egui::vec2(50.0, 34.0)).corner_radius(3.0));
                            }
                            None => {
                                let (r, _) = ui.allocate_exact_size(egui::vec2(50.0, 34.0), egui::Sense::hover());
                                ui.painter().rect_filled(r, 3.0, Color32::from_gray(30));
                            }
                        });
                        row.col(|ui| {
                            ui.horizontal(|ui| {
                                ui.add(egui::Label::new(RichText::new(str_of(s, "name").trim()).strong()).truncate());
                                if s["password"].as_bool() == Some(true) {
                                    ui.label(RichText::new("Password").size(10.0).strong().color(ACCENT)).on_hover_text("Password protected");
                                }
                            });
                        });
                        row.col(|ui| {
                            ui.vertical(|ui| {
                                ui.add(egui::Label::new(map_label(s)).truncate());
                                ui.label(RichText::new(mode_name(str_of(s, "gameType"))).color(DIM).size(12.0));
                            });
                        });
                        row.col(|ui| {
                            let ((n, nbots), max) = (counts(s), num(s, "maxPlayers"));
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    let full = max > 0 && n >= max;
                                    ui.label(RichText::new(format!("{n} / {max}")).color(if full { ACCENT } else { Color32::WHITE }));
                                    if nbots > 0 {
                                        ui.label(RichText::new(format!("+{nbots} bots")).size(11.0).color(DIM)).on_hover_text("Bots aren't counted as players");
                                    }
                                });
                                // People in orange, bots in grey after them.
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(80.0, 3.0), egui::Sense::hover());
                                ui.painter().rect_filled(rect, 1.5, Color32::from_gray(45));
                                let part = |x: u64| if max > 0 { (x as f32 / max as f32).min(1.0) * rect.width() } else { 0.0 };
                                let (wp, wb) = (part(n), part(n + nbots) - part(n));
                                ui.painter().rect_filled(egui::Rect::from_min_size(rect.min + egui::vec2(wp, 0.0), egui::vec2(wb, 3.0)), 1.5, Color32::from_gray(110));
                                ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(wp, 3.0)), 1.5, ACCENT);
                            });
                        });
                        row.col(|ui| match pings.get(str_of(s, "ip")) {
                            None => {
                                ui.label(RichText::new("…").color(DIM));
                            }
                            Some(None) => {
                                ui.label(RichText::new("—").color(DIM)).on_hover_text("The server doesn't answer pings");
                            }
                            Some(Some(ms)) => {
                                let c = if *ms < 80 { GOOD } else if *ms < 150 { ACCENT } else { BAD };
                                ui.label(RichText::new(format!("{ms} ms")).color(c));
                            }
                        });
                        let r = row.response();
                        if r.clicked() {
                            clicked = Some((guid.to_string(), false));
                        }
                        if r.double_clicked() {
                            clicked = Some((guid.to_string(), true));
                        }
                    });
                });
        });
        if let Some(k) = sort_by {
            self.sort = if self.sort.0 == k { (k, !self.sort.1) } else { (k, matches!(k, Key::Name | Key::Map | Key::Ping)) };
        }
        if let Some((g, join_now)) = clicked {
            if self.selected.as_deref() != Some(g.as_str()) {
                self.password.clear();
                self.state.lock().unwrap().notice = None;
            }
            self.selected = Some(g.clone());
            if join_now && installed {
                if let Some(s) = servers.iter().find(|s| str_of(s, "guid") == g && s["password"].as_bool() != Some(true)) {
                    join = Some((g, str_of(s, "name").to_string(), None));
                }
            }
        }
        if let Some((g, name, pw)) = join {
            self.join(ctx, g, name, pw);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bots_are_not_players() {
        // Shaped like bflist's VU data: one person among fun-bots (ping 65535, names vary).
        let mut players = vec![json!({ "name": "player", "team": 1, "ping": 87 })];
        players.extend((0..23).map(|i| json!({ "name": format!("BOT_{i}"), "team": 2, "ping": 65535 })));
        players.push(json!({ "name": "NoPrefixBot", "team": 1, "ping": 65535 }));
        let s = json!({ "numPlayers": 25, "maxPlayers": 48, "players": players });
        assert_eq!(counts(&s), (1, 24));
        assert!(is_bot(&json!({ "ping": 65535 })) && is_bot(&json!({})) && !is_bot(&json!({ "ping": 0 })));
        // No player list: numPlayers people.
        assert_eq!(counts(&json!({ "numPlayers": 5, "players": [] })), (5, 0));
    }
}
