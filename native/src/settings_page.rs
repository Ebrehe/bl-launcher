//! Settings: game folder, HUD fix mod, PunkBuster, EA license repair, image cache.
//! The work itself is in tools.rs (same as the Tauri launcher's Settings).

use std::sync::{Arc, Mutex};

use egui::{Color32, RichText};
use serde_json::Value;

use crate::instance::{self, Source};
use crate::session;
use crate::tools;

const ACCENT: Color32 = Color32::from_rgb(0xf0, 0xa0, 0x30);
const GOOD: Color32 = Color32::from_rgb(0x58, 0xc0, 0x70);
const BAD: Color32 = Color32::from_rgb(0xe0, 0x60, 0x50);
const DIM: Color32 = Color32::from_rgb(0x84, 0x96, 0xa6);
const CARD: Color32 = Color32::from_rgb(0x17, 0x20, 0x29);

fn settings_file() -> std::path::PathBuf {
    session::data_dir().join("settings.json")
}

/// The selected instance's game folder (legacy callers that only need the path).
pub fn custom_dir() -> Option<String> {
    instance::current_dir()
}

fn set_custom_dir(dir: Option<&str>) {
    match dir.map(str::trim).filter(|d| !d.is_empty()) {
        Some(d) => {
            let _ = instance::set_manual_dir(d);
        }
        None => {
            let _ = instance::reset_auto();
        }
    }
}

fn read_settings() -> Value {
    std::fs::read_to_string(settings_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).filter(Value::is_object).unwrap_or_else(|| serde_json::json!({}))
}

/// Turn HUD fix off for PunkBuster servers (default on: the game doesn't start there with it).
pub fn hudfix_pb_off() -> bool {
    read_settings()["hudfixPunkBusterOff"].as_bool().unwrap_or(true)
}

fn set_hudfix_pb_off(on: bool) {
    let mut v = read_settings();
    v["hudfixPunkBusterOff"] = Value::Bool(on);
    let _ = std::fs::create_dir_all(session::data_dir());
    let _ = std::fs::write(settings_file(), v.to_string());
}

/// Start the EA app (and Steam for the Steam copy) when the launcher opens. Default on, but off
/// under Wine/Proton (docs/linux.md: the EA app is started by Steam's session or the helper).
pub fn start_clients() -> bool {
    read_settings()["startClients"].as_bool().unwrap_or_else(|| !crate::wine::active())
}

fn set_start_clients(on: bool) {
    let mut v = read_settings();
    v["startClients"] = Value::Bool(on);
    let _ = std::fs::create_dir_all(session::data_dir());
    let _ = std::fs::write(settings_file(), v.to_string());
}

fn images_dir() -> std::path::PathBuf {
    session::data_dir().join("images")
}

fn cache_size() -> (u64, usize) {
    std::fs::read_dir(images_dir())
        .map(|r| r.filter_map(|e| e.ok()?.metadata().ok()).filter(|m| m.is_file()).fold((0, 0), |(b, n), m| (b + m.len(), n + 1)))
        .unwrap_or((0, 0))
}

fn short_date(s: &str) -> String {
    // "2025-03-14T10:00:00Z" → "2025-03-14"
    s.get(..10).unwrap_or(s).to_string()
}

#[derive(Default)]
struct State {
    info: Option<Value>,
    instances: Option<instance::Snapshot>,
    steam: Option<Value>,
    latest: Option<Result<Value, String>>,
    cache: (u64, usize),
    loading: bool,
    busy: Option<&'static str>,
    message: Option<(String, bool)>,
}

pub struct Page {
    state: Arc<Mutex<State>>,
    dir_input: String,
    loaded: bool,
    dir_loaded: bool,
}

impl Page {
    pub fn new() -> Self {
        Page { state: Arc::default(), dir_input: String::new(), loaded: false, dir_loaded: false }
    }

    fn load(&self, ctx: &egui::Context) {
        let (state, ctx) = (self.state.clone(), ctx.clone());
        state.lock().unwrap().loading = true;
        let need_latest = state.lock().unwrap().latest.is_none();
        std::thread::spawn(move || {
            let snap = instance::snapshot();
            let dir = snap.selected_instance().map(|i| i.game_dir.clone());
            let info = tools::game_tools_status(dir).ok();
            let steam = crate::steam::steam_launch_status();
            {
                let mut s = state.lock().unwrap();
                s.instances = Some(snap);
                s.info = info;
                s.steam = Some(steam);
                s.cache = cache_size();
                s.loading = false;
            }
            ctx.request_repaint();
            if need_latest {
                let l = tools::hudfix_latest(&session::http());
                state.lock().unwrap().latest = Some(l);
                ctx.request_repaint();
            }
        });
    }

    /// Runs a tool in the background, shows its result and reloads the status.
    fn run(&self, ctx: &egui::Context, name: &'static str, job: impl FnOnce() -> Result<String, String> + Send + 'static) {
        {
            let mut s = self.state.lock().unwrap();
            if s.busy.is_some() {
                return;
            }
            s.busy = Some(name);
            s.message = None;
        }
        let (state, ctx2) = (self.state.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = job();
            {
                let mut s = state.lock().unwrap();
                s.busy = None;
                s.message = Some(match r {
                    Ok(t) => (t, true),
                    Err(e) => (e, false),
                });
            }
            let snap = instance::snapshot();
            let dir = snap.selected_instance().map(|i| i.game_dir.clone());
            let info = tools::game_tools_status(dir).ok();
            let steam = crate::steam::steam_launch_status();
            let mut s = state.lock().unwrap();
            s.instances = Some(snap);
            s.info = info;
            s.steam = Some(steam);
            s.cache = cache_size();
            ctx2.request_repaint();
        });
    }

    pub fn reload(&mut self) {
        self.loaded = false;
    }

    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if !self.loaded {
            self.loaded = true;
            self.load(ctx);
        }
        let (info, instances, latest, cache, loading, busy, message, steam) = {
            let s = self.state.lock().unwrap();
            (s.info.clone(), s.instances.clone(), s.latest.clone(), s.cache, s.loading, s.busy, s.message.clone(), s.steam.clone())
        };
        if !self.dir_loaded {
            if let Some(snap) = &instances {
                if self.dir_input.trim().is_empty() {
                    if let Some(inst) = snap.selected_instance() {
                        self.dir_input = inst.game_dir.clone();
                    }
                }
                self.dir_loaded = true;
            }
        }
        if busy.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(820.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Settings").strong().size(18.0));
                    if loading {
                        ui.spinner();
                    }
                });
                if let Some((t, ok)) = &message {
                    ui.colored_label(if *ok { GOOD } else { BAD }, t);
                }
                ui.add_space(6.0);
                let found = info.as_ref().is_some_and(|i| i["found"].as_bool() == Some(true));
                let running = info.as_ref().is_some_and(|i| i["running"].as_bool() == Some(true));
                let btn = |ui: &mut egui::Ui, name: &str, label: &str, busy_label: &str, primary: bool, enabled: bool| -> bool {
                    let text = if busy == Some(name) { busy_label } else { label };
                    let mut b = egui::Button::new(if primary { RichText::new(text).strong().color(Color32::BLACK) } else { RichText::new(text) });
                    if primary {
                        b = b.fill(ACCENT);
                    }
                    let r = ui.add_enabled(enabled && busy.is_none(), b);
                    if busy == Some(name) {
                        ui.spinner();
                    }
                    r.clicked()
                };

                // ---- updates
                let stage = crate::update::stage();
                let pill = match &stage {
                    crate::update::Stage::Available(_) => Some(("Update available", GOOD)),
                    crate::update::Stage::UpToDate => Some(("Up to date", DIM)),
                    _ => None,
                };
                section(ui, "BL Launcher", pill, |ui| {
                    ui.label(format!("Version {} · github.com/{}", crate::update::VERSION, crate::update::REPO));
                    match &stage {
                        crate::update::Stage::Idle | crate::update::Stage::UpToDate => {
                            if ui.button("Check for updates").clicked() {
                                crate::update::check_async(ctx);
                            }
                        }
                        crate::update::Stage::Checking => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Checking GitHub…");
                            });
                        }
                        crate::update::Stage::Available(r) => {
                            ui.label(RichText::new(format!("Version {} is available.", r.version)).color(GOOD).strong());
                            if !r.notes.trim().is_empty() {
                                ui.label(RichText::new(r.notes.trim()).color(DIM).size(12.0));
                            }
                            ui.horizontal(|ui| {
                                let b = egui::Button::new(RichText::new("Update and restart").strong().color(Color32::BLACK)).fill(ACCENT);
                                if ui.add(b).clicked() {
                                    crate::update::update_async(ctx, r.clone());
                                }
                                if !r.page.is_empty() {
                                    ui.hyperlink_to("Release page", &r.page);
                                }
                            });
                            ui.label(RichText::new("The download is checked against GitHub's checksum. A running private server is stopped; the launcher restarts by itself.").color(DIM).size(12.0));
                        }
                        crate::update::Stage::Downloading(d, t) => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(format!("Downloading… {:.1} / {:.1} MB", *d as f64 / 1_048_576.0, *t as f64 / 1_048_576.0));
                            });
                        }
                        crate::update::Stage::Failed(e) => {
                            ui.colored_label(BAD, format!("Update check failed: {e}"));
                            if ui.button("Try again").clicked() {
                                crate::update::check_async(ctx);
                            }
                        }
                    }
                });

                // ---- game instances
                let snap = instances.as_ref();
                let selected = snap.and_then(|s| s.selected_instance());
                let selected_source = selected.map(|i| i.source);
                let host_label = snap.map(|s| s.host.label()).unwrap_or("");
                let mut pick: Option<String> = None;
                section(ui, "Game instance", (!host_label.is_empty()).then_some((host_label, DIM)), |ui| {
                    match snap {
                        Some(s) if !s.instances.is_empty() => {
                            let current_name = s.selected_instance().map(|i| i.name.clone()).unwrap_or_else(|| "Choose…".into());
                            egui::ComboBox::from_id_salt("game-instance").width(360.0).selected_text(current_name).show_ui(ui, |ui| {
                                for inst in &s.instances {
                                    let label = format!("{} · {}", inst.name, inst.source.label());
                                    if ui.selectable_label(s.selected.as_deref() == Some(inst.id.as_str()), label).clicked() {
                                        pick = Some(inst.id.clone());
                                    }
                                }
                            });
                            if let Some(inst) = s.selected_instance() {
                                ui.label(RichText::new(format!("{} · {}", inst.source.label(), s.host.label())).color(DIM).size(12.0));
                                ui.label(RichText::new(format!("Folder: {}", inst.game_dir)).color(DIM).size(12.0));
                                if let Some(prefix) = &inst.prefix {
                                    ui.label(RichText::new(format!("Prefix: {prefix}")).color(DIM).size(12.0));
                                }
                                if let Some(offer) = &inst.offer_id {
                                    ui.label(RichText::new(format!("EA offer: {offer}")).color(DIM).size(12.0));
                                }
                                ui.label(RichText::new(format!("Instance ID: {}", inst.id)).color(DIM).size(11.0));
                            }
                        }
                        Some(_) => {
                            ui.label(RichText::new("No Battlefield 3 instance found. Rescan, or pick a folder below.").color(DIM));
                        }
                        None => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Detecting Battlefield 3 instances…");
                            });
                        }
                    }
                    if btn(ui, "rescan", "Rescan", "Scanning…", false, true) {
                        self.run(ctx, "rescan", || {
                            let s = instance::refresh();
                            Ok(format!("Found {} game folder(s).", s.instances.len()))
                        });
                    }
                    ui.label(RichText::new("Copies are found in the registry, EA app offers, Steam libraries and Lutris configs. The folder below adds one manually.").color(DIM).size(12.0));
                });
                if let Some(id) = pick {
                    let _ = instance::select(&id);
                    if let Some(inst) = instances.as_ref().and_then(|s| s.instances.iter().find(|i| i.id == id)) {
                        self.dir_input = inst.game_dir.clone();
                    }
                    self.load(ctx);
                }

                // ---- game folder
                section(ui, "Battlefield 3 folder", None, |ui| {
                    match &info {
                        Some(i) if found => {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(i["dir"].as_str().unwrap_or("")).strong());
                                if let Some(v) = i["version"].as_str() {
                                    ui.label(RichText::new(format!("· v{v}")).color(DIM));
                                }
                                if selected_source.is_some_and(|s| s != Source::Manual) {
                                    ui.label(RichText::new("· detected automatically").color(DIM));
                                }
                            });
                        }
                        Some(i) => {
                            ui.colored_label(BAD, i["error"].as_str().unwrap_or("Battlefield 3 folder not found."));
                        }
                        None => {}
                    }
                    ui.horizontal(|ui| {
                        let hint = info.as_ref().and_then(|i| i["detected"].as_str()).unwrap_or(r"C:\Program Files\EA Games\Battlefield 3").to_string();
                        let r = ui.add(egui::TextEdit::singleline(&mut self.dir_input).hint_text(hint).desired_width(420.0));
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if ui.button("Use").clicked() || enter {
                            set_custom_dir(Some(&self.dir_input));
                            self.load(ctx);
                        }
                        if ui.button("Auto-detect").clicked() {
                            let s = instance::reset_auto();
                            self.dir_input = s.selected_instance().map(|i| i.game_dir.clone()).unwrap_or_default();
                            self.load(ctx);
                        }
                        if found && ui.button("Open folder").clicked() {
                            let _ = tools::open_game_folder(custom_dir());
                        }
                    });
                });

                // ---- start the EA app / Steam
                let steam_copy = found && !crate::wine::active() && selected_source == Some(Source::Steam);
                let mut on = start_clients();
                section(ui, "On start", Some(if on { ("On", GOOD) } else { ("Off", DIM) }), |ui| {
                    let what = if steam_copy { "Start Steam and the EA app when BL Launcher opens" } else { "Start the EA app when BL Launcher opens" };
                    if ui.checkbox(&mut on, what).changed() {
                        set_start_clients(on);
                        if on {
                            std::thread::spawn(|| tools::start_clients(custom_dir()));
                        }
                    }
                    ui.label(RichText::new(if steam_copy {
                        "Your Battlefield 3 is the Steam copy: the EA app starts it through Steam, so both are started in the background (if they aren't running yet) and joining doesn't wait for them."
                    } else {
                        "The EA app is started in the background (if it isn't running yet) so joining doesn't wait for it."
                    }).color(DIM).size(12.0));
                });

                // ---- Steam (only for the Steam copy)
                let steam_instance = snap.map_or(true, |s| {
                    s.selected_instance().map_or(s.host != instance::Host::LutrisWine, |i| i.source == Source::Steam)
                });
                if steam_instance {
                let sl = steam.unwrap_or(Value::Null);
                let has_steam = sl["steam"].as_bool() == Some(true);
                let has_account = sl["account"].as_bool() == Some(true);
                let enabled = sl["enabled"].as_bool() == Some(true);
                let pill = if sl.is_null() {
                    None
                } else if !has_steam {
                    Some(("Steam not found", DIM))
                } else if !has_account {
                    Some(("No Steam account", DIM))
                } else if enabled {
                    Some(("On", GOOD))
                } else {
                    Some(("Off", DIM))
                };
                section(ui, "Open from Steam", pill, |ui| {
                    ui.label("Pressing Play on Battlefield 3 in Steam opens BL Launcher instead of the Battlelog website. Joining servers keeps working as before: those game starts are passed straight through.");
                    if sl["otherPath"].as_bool() == Some(true) {
                        ui.colored_label(BAD, "Steam points to a BL Launcher in another folder (or the other launcher). Turn this on again to use this copy.");
                    }
                    let linux = sl["linux"].as_bool() == Some(true);
                    let running = sl["running"].as_bool() == Some(true);
                    // Steam started BL Launcher's Wine (Play): closing Steam would close it too.
                    let in_session = running && sl["session"].as_bool() == Some(true);
                    if in_session {
                        ui.colored_label(BAD, "Steam started BL Launcher, so it can't close and restart Steam for this change. To change or remove the launch option, edit Battlefield 3's launch options in Steam, or exit Steam and start BL Launcher outside Steam (docs/linux.md).");
                    }
                    let own = sl["own"].as_str().map(|o| format!(" ({})", if o.is_empty() { "none" } else { o })).unwrap_or_default();
                    let what = if linux { "run a small script that starts this exe with Battlefield 3's Proton" } else { "start this exe" };
                    ui.label(RichText::new(format!("This sets the Steam launch option for Battlefield 3 to {what} (so keep it where it is). Steam is closed and started again for the change, and your other launch options{own} are kept.")).color(DIM).size(12.0));
                    let usable = has_steam && has_account && !in_session;
                    if enabled {
                        if btn(ui, "steam", "Turn off", "Restarting Steam…", false, usable) {
                            self.run(ctx, "steam", || crate::steam::steam_launch_setup(false));
                        }
                    } else if btn(ui, "steam", if running { "Turn on (restarts Steam)" } else { "Turn on" }, "Restarting Steam…", true, usable) {
                        self.run(ctx, "steam", || crate::steam::steam_launch_setup(true));
                    }
                });
                }

                // ---- hudfix
                let h = info.as_ref().map(|i| i["hudfix"].clone()).unwrap_or(Value::Null);
                let installed = h["installed"].as_bool() == Some(true);
                let suspended = h["suspended"].as_bool() == Some(true);
                let lat = latest.as_ref().and_then(|l| l.as_ref().ok());
                let release_updated = h["release"]["updated"].as_str();
                let outdated = installed && lat.is_some_and(|l| {
                    let changed_tag = h["release"]["tag"].as_str().zip(l["tag"].as_str()).is_some_and(|(a, b)| a != b);
                    // Only when both dates are known: a release-page install records none.
                    let changed_asset = l["updated"].as_str().zip(release_updated).is_some_and(|(latest, installed)| latest != installed);
                    changed_tag || changed_asset
                });
                let unknown = installed && h["release"].is_null();
                let supported = info.as_ref().is_some_and(|i| i["supported"].as_bool() == Some(true));
                let pill = if !found {
                    ("Game not found", DIM)
                } else if outdated {
                    ("Update available", ACCENT)
                } else if suspended {
                    ("Installed · off for PunkBuster", ACCENT)
                } else if installed {
                    ("Installed", GOOD)
                } else {
                    ("Not installed", DIM)
                };
                section(ui, "HUD fix", Some(pill), |ui| {
                    ui.label("Scales the in-game HUD to your resolution (BF3 draws it at 720p) and adds size, opacity and colour options for each HUD element, plus sight, FOV and colour-grading options. Its options are in the game under Options → Gameplay (HUD, AIM, TAGS, VEHICLE pages).");
                    let mut pb_off = hudfix_pb_off();
                    if ui.checkbox(&mut pb_off, "Turn it off for PunkBuster servers").changed() {
                        set_hudfix_pb_off(pb_off);
                        if !pb_off && suspended {
                            self.run(ctx, "hud-pb", || tools::hudfix_resume(custom_dir()).map(|_| "HUD fix turned back on".into()));
                        }
                    }
                    ui.label(RichText::new(if pb_off {
                        "The game doesn't start on PunkBuster servers with this mod, so the launcher turns it off when you join one and back on for servers without PunkBuster."
                    } else {
                        "The mod stays on everywhere. Battlefield 3 may not start when you join a PunkBuster server."
                    }).color(DIM).size(12.0));
                    let mut line = "Mod by Bartis1313 · github.com/Bartis1313/bf3-hudfix".to_string();
                    if let Some(l) = lat {
                        line += &format!(" · latest release \"{}\"", l["tag"].as_str().unwrap_or("?"));
                        if let Some(date) = l["updated"].as_str().or(l["published"].as_str()) {
                            line += &format!(", {}", short_date(date));
                        }
                    }
                    if let (true, Some(u)) = (installed, release_updated) {
                        line += &format!(" · installed {}", short_date(u));
                    }
                    if unknown {
                        line += " · installed outside the launcher";
                    }
                    ui.label(RichText::new(line).color(DIM).size(12.0));
                    if let Some(Err(e)) = &latest {
                        ui.label(RichText::new(format!("Couldn't check GitHub for updates: {e}")).color(DIM).size(12.0));
                    }
                    if found && !supported {
                        let v = info.as_ref().and_then(|i| i["version"].as_str()).unwrap_or("an unknown version");
                        ui.colored_label(BAD, format!("This mod supports only bf3.exe 1.6.0.0; your game is {v}."));
                    }
                    if running {
                        ui.label(RichText::new("Close Battlefield 3 to install or remove the mod.").color(ACCENT));
                    }
                    ui.horizontal(|ui| {
                        let ok = found && !running;
                        if !installed {
                            if btn(ui, "hud-install", "Install", "Installing…", true, ok && supported) {
                                self.run(ctx, "hud-install", || tools::hudfix_install(&session::http(), custom_dir()).map(|_| "HUD fix installed".into()));
                            }
                        } else {
                            if (outdated || unknown) && btn(ui, "hud-install", "Update", "Updating…", true, ok) {
                                self.run(ctx, "hud-install", || tools::hudfix_install(&session::http(), custom_dir()).map(|_| "HUD fix updated".into()));
                            }
                            if btn(ui, "hud-remove", "Uninstall", "Removing…", false, ok) {
                                self.run(ctx, "hud-remove", || tools::hudfix_uninstall(custom_dir()).map(|_| "HUD fix removed; the original game file is back".into()));
                            }
                        }
                    });
                });

                // ---- PunkBuster
                let pb = info.as_ref().map(|i| i["punkbuster"].clone()).unwrap_or(Value::Null);
                let a = pb["serviceA"].as_str().unwrap_or("");
                let pb_ok = !a.is_empty() && a != "missing";
                let pill = info.as_ref().map(|_| if pb_ok { ("Installed", GOOD) } else { ("Not installed", BAD) });
                section(ui, "PunkBuster", pill, |ui| {
                    ui.label("Most Battlefield 3 servers run PunkBuster and kick players without it. Install or repair PunkBuster Services if you get PunkBuster kicks or errors.");
                    if info.is_some() {
                        let svc = |s: &str| match s {
                            "running" => "running",
                            "stopped" => "installed",
                            "missing" => "missing",
                            _ => "—",
                        };
                        let b = pb["serviceB"].as_str().unwrap_or("");
                        let mut line = format!("PnkBstrA service: {} · PnkBstrB: {}", svc(a), if b == "missing" && pb_ok { "created while the game runs" } else { svc(b) });
                        if found {
                            line += &format!(" · game PB files: {}", if pb["files"].as_bool() == Some(true) { "present" } else { "missing" });
                        }
                        ui.label(RichText::new(line).color(DIM).size(12.0));
                    }
                    ui.label(RichText::new("Uses the installer signed by Even Balance (downloaded from evenbalance.com, or the copy that came with the game). Windows asks for administrator permission. Installing means you accept the PunkBuster EULA.").color(DIM).size(12.0));
                    ui.horizontal(|ui| {
                        if btn(ui, "pb", if pb_ok { "Repair PunkBuster" } else { "Install PunkBuster" }, "Waiting for the installer…", !pb_ok, true) {
                            self.run(ctx, "pb", || tools::pb_install(&session::http(), custom_dir()).map(|_| "PunkBuster installer finished".into()));
                        }
                        if btn(ui, "pbsetup", "Update PunkBuster files", "PBSetup is open…", false, true) {
                            if let Some(d) = info.as_ref().and_then(|i| i["dir"].as_str()) {
                                ui.ctx().copy_text(d.to_string());
                            }
                            self.run(ctx, "pbsetup", || tools::pb_setup(&session::http()).map(|_| "PBSetup closed".into()));
                        }
                    });
                    ui.label(
                        RichText::new(format!(
                            "Update PunkBuster files opens Even Balance's PBSetup, which updates the game's PunkBuster files when PunkBuster can't update itself. In PBSetup click \"Add a Game\", choose Battlefield 3{}, then click \"Update PunkBuster\".",
                            if found { " and paste the game folder (copied when you press the button)" } else { "" }
                        ))
                        .color(DIM)
                        .size(12.0),
                    );
                });

                // ---- license
                section(ui, "Product key prompt", None, |ui| {
                    ui.label("If Battlefield 3 asks for a product key although you own it (Steam / EA app), EA's license file for it is broken. This button repairs it.");
                    ui.label(RichText::new(r"Closes the game, moves Battlefield 3's license file out of C:\ProgramData\Electronic Arts\EA Services\License (into a backup folder there, nothing is deleted) and restarts the EA app, which writes a new one.").color(DIM).size(12.0));
                    if btn(ui, "license", "Repair EA license", "Repairing…", false, true) {
                        self.run(ctx, "license", || tools::fix_ea_license().map(|moved| format!("EA license repaired ({} moved). Start the game again.", moved.join(", "))));
                    }
                });

                // ---- image cache
                let size = if cache.0 >= 1 << 20 { format!("{:.1} MB", cache.0 as f64 / (1u64 << 20) as f64) } else { format!("{} KB", cache.0 / 1024) };
                let cache_label = format!("{} files · {size}", cache.1);
                section(ui, "Image cache", Some((cache_label.as_str(), DIM)), |ui| {
                    ui.label("Weapon, map, rank and other game images are kept on disk so pages load faster.");
                    if btn(ui, "cache", "Clear cache", "Clearing…", false, true) {
                        self.run(ctx, "cache", || {
                            let dir = images_dir();
                            let mut n = 0;
                            for e in std::fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten() {
                                if e.path().is_file() && std::fs::remove_file(e.path()).is_ok() {
                                    n += 1;
                                }
                            }
                            Ok(format!("Image cache cleared ({n} files). Images download again when shown; restart the launcher to drop the ones already loaded."))
                        });
                    }
                });
            });
        });
    }
}

fn section(ui: &mut egui::Ui, title: &str, pill: Option<(&str, Color32)>, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(CARD).corner_radius(6.0).inner_margin(14.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).strong().size(15.0));
            if let Some((t, c)) = pill {
                egui::Frame::new().stroke(egui::Stroke::new(1.0, c)).corner_radius(10.0).inner_margin(egui::Margin::symmetric(8, 2)).show(ui, |ui| {
                    ui.label(RichText::new(t).size(11.0).color(c));
                });
            }
        });
        ui.add_space(4.0);
        body(ui);
    });
    ui.add_space(10.0);
}
