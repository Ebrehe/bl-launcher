//! Soldier page: overview, weapons, vehicles, awards, assignments.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::{Color32, RichText};
use egui_extras::{Column, TableBuilder};

use serde_json::{Map, Value};

use crate::gear::{self, Dogtags, Loadout};
use crate::images::Images;
use crate::session::{self, Session};
use crate::soldier::{self, f, Awards, Overview, Persona, Tree, Vehicle, Weapon};

const GOOD: Color32 = Color32::from_rgb(0x58, 0xc0, 0x70);
const ACCENT: Color32 = Color32::from_rgb(0xf0, 0xa0, 0x30);
const DIM: Color32 = Color32::from_rgb(0x84, 0x96, 0xa6);
const BAD: Color32 = Color32::from_rgb(0xe0, 0x60, 0x50);
const CARD: Color32 = Color32::from_rgb(0x17, 0x20, 0x29);

const KITS: &[(&str, &str, &str)] = &[
    ("1", "Assault", "assault"),
    ("2", "Engineer", "engineer"),
    ("32", "Support", "support"),
    ("8", "Recon", "recon"),
];
const WEAPON_CATS: &[(&str, &str)] = &[
    ("Assault rifles", "Assault rifles"),
    ("Carbines", "Carbines"),
    ("Machine guns", "Machine guns"),
    ("Sniper rifles", "Sniper rifles"),
    ("Sub machine guns", "Submachine guns"),
    ("Shotguns", "Shotguns"),
    ("Handheld weapons", "Handguns"),
    ("Launchers", "Launchers"),
    ("Gadgets", "Gadgets"),
];
const SCORE_PARTS: &[(&str, &str)] = &[
    ("sc_general", "Combat"),
    ("sc_objective", "Objective"),
    ("sc_vehicle", "Vehicle"),
    ("sc_squad", "Squad"),
    ("sc_team", "Team"),
    ("sc_award", "Awards"),
    ("sc_bonus", "Bonus"),
    ("sc_unlock", "Unlocks"),
];
const MODE_RESULTS: &[(&str, &str, &str)] = &[
    ("Conquest", "conquestWins", "conquestLosses"),
    ("Rush", "rushWins", "rushLosses"),
    ("Team Deathmatch", "tdmWins", "tdmLosses"),
    ("Squad Rush", "squadRushWins", "squadRushLosses"),
    ("Squad Deathmatch", "squadDMWins", "squadDMLosses"),
];
const EXTRA: &[(&str, &str)] = &[
    ("revives", "Revives"),
    ("heals", "Heals"),
    ("repairs", "Repairs"),
    ("resupplies", "Resupplies"),
    ("killAssists", "Kill assists"),
    ("suppressionAssists", "Suppression assists"),
    ("vehiclesDestroyed", "Vehicles destroyed"),
    ("dogtagsTaken", "Dog tags taken"),
    ("avengerKills", "Avenger kills"),
    ("saviorKills", "Savior kills"),
    ("nemesisKills", "Nemesis kills"),
    ("killStreakBonus", "Best kill streak"),
    ("flagCaptures", "Flag captures"),
    ("flagDefend", "Flag defends"),
    ("mcomDestroy", "M-COMs destroyed"),
    ("longestHeadshot", "Longest headshot (m)"),
];
const EXPANSIONS: &[(u32, &str)] = &[
    (0, "Battlefield 3"),
    (512, "Back to Karkand"),
    (1024, "Premium"),
    (2048, "Close Quarters"),
    (4096, "Armored Kill"),
    (8192, "Aftermath"),
    (16384, "End Game"),
];

enum Load<T> {
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Default for Load<T> {
    fn default() -> Self {
        Load::Idle
    }
}

#[derive(Default)]
struct Data {
    overview: Load<Overview>,
    weapons: Load<soldier::WeaponStats>,
    vehicles: Load<soldier::VehicleStats>,
    awards: Load<Awards>,
    assignments: Load<Vec<Tree>>,
    dogtags: Load<Dogtags>,
    loadout: Load<Loadout>,
    unlocks: Load<soldier::Unlocks>,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Overview,
    Weapons,
    Vehicles,
    Awards,
    Assignments,
    Dogtags,
    Loadout,
    Unlocks,
}

/// Unsaved loadout changes (a copy of Battlelog's current loadout).
struct Draft {
    kit: String,
    kits: Map<String, Value>,
    accessories: Map<String, Value>,
    vehicles: Map<String, Value>,
    dirty: bool,
    picker: Option<String>,
}

pub struct Page {
    persona: Option<Persona>,
    /// Soldier being looked up by user name (from the friends list).
    looking_up: Arc<Mutex<Option<Result<Persona, String>>>>,
    lookup_busy: bool,
    lookup_error: String,
    tab: Tab,
    data: Arc<Mutex<Data>>,
    strings: Arc<Mutex<HashMap<String, String>>>,
    strings_requested: bool,
    weapon_cat: String,
    /// kit filter on the weapons tab ("" = all)
    weapon_kit: String,
    hide_unused: bool,
    /// (column, ascending) for the weapon / vehicle tables
    weapon_sort: (Col, bool),
    vehicle_sort: (Col, bool),
    /// A weapon (slug) or vehicle (guid) page opened from the lists
    detail: Option<ItemPage>,
    /// Set by the overview's top weapons (drawn through &self).
    open_weapon: std::cell::RefCell<Option<String>>,
    /// Dog tag choice not saved yet: (left, right)
    dt_pick: Option<(u32, u32)>,
    dt_only_unlocked: bool,
    draft: Option<Draft>,
    /// A save is running.
    saving: Arc<Mutex<bool>>,
    /// Message from the last save: (text, ok)
    notice: Arc<Mutex<Option<(String, bool)>>>,
    search: String,
    /// Player search: None = nothing shown, Some(None) = searching
    found: Arc<Mutex<Option<Option<Result<Vec<soldier::Found>, String>>>>>,
}

fn num(n: f64) -> String {
    let neg = n < 0.0;
    let digits = format!("{}", n.abs().round() as u64);
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if neg {
        format!("-{out}")
    } else {
        out
    }
}

fn time(sec: f64) -> String {
    let s = sec.max(0.0).round() as u64;
    let (h, m) = (s / 3600, (s % 3600) / 60);
    if h > 0 {
        format!("{}h {m}m", num(h as f64))
    } else {
        format!("{m}m")
    }
}

fn bar(ui: &mut egui::Ui, percent: f64, width: f32) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(width, 6.0), egui::Sense::hover());
    ui.painter().rect_filled(r, 3.0, Color32::from_gray(45));
    let w = r.width() * (percent.clamp(0.0, 100.0) as f32 / 100.0);
    ui.painter().rect_filled(
        egui::Rect::from_min_size(r.min, egui::vec2(w, r.height())),
        3.0,
        ACCENT,
    );
}

fn pic(ui: &mut egui::Ui, images: &Images, url: Option<String>, size: egui::Vec2) {
    match url.and_then(|u| images.get(&u)) {
        Some(uri) => {
            ui.add_sized(
                size,
                egui::Image::new(uri)
                    .max_size(size)
                    .maintain_aspect_ratio(true),
            );
        }
        None => {
            ui.allocate_exact_size(size, egui::Sense::hover());
        }
    }
}

fn card<R>(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(6.0)
        .inner_margin(12.0)
        .show(ui, |ui| body(ui))
        .inner
}

/// Fixed-width tiles in rows that fit the available width; returns each tile's response.
fn tiles<T>(
    ui: &mut egui::Ui,
    items: &[T],
    width: f32,
    mut f: impl FnMut(&mut egui::Ui, &T),
) -> Vec<egui::Response> {
    let gap = ui.spacing().item_spacing.x;
    let per_row = (((ui.available_width() + gap) / (width + gap)).floor() as usize).max(1);
    let mut out = Vec::with_capacity(items.len());
    for row in items.chunks(per_row) {
        ui.horizontal_top(|ui| {
            for it in row {
                let r = ui.allocate_ui_with_layout(
                    egui::vec2(width, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(width);
                        f(ui, it)
                    },
                );
                out.push(r.response);
            }
        });
    }
    out
}

fn heading(ui: &mut egui::Ui, t: &str) {
    ui.label(RichText::new(t).strong().size(13.0).color(ACCENT));
    ui.add_space(4.0);
}

impl Page {
    pub fn new() -> Self {
        Page {
            persona: None,
            looking_up: Arc::default(),
            lookup_busy: false,
            lookup_error: String::new(),
            tab: Tab::Overview,
            data: Arc::default(),
            strings: Arc::default(),
            strings_requested: false,
            weapon_cat: String::new(),
            weapon_kit: String::new(),
            hide_unused: true,
            weapon_sort: (Col::Kills, false),
            vehicle_sort: (Col::Kills, false),
            detail: None,
            open_weapon: Default::default(),
            dt_pick: None,
            dt_only_unlocked: false,
            draft: None,
            saving: Arc::default(),
            notice: Arc::default(),
            search: String::new(),
            found: Arc::default(),
        }
    }

    pub fn persona(&self) -> Option<&Persona> {
        self.persona.as_ref()
    }

    pub fn open(&mut self, p: Persona) {
        self.lookup_error.clear();
        if self.persona.as_ref().is_some_and(|x| x.id == p.id) {
            return;
        }
        self.persona = Some(p);
        *self.data.lock().unwrap() = Data::default();
        self.tab = Tab::Overview;
        self.weapon_cat.clear();
        self.detail = None;
        self.dt_pick = None;
        self.draft = None;
        *self.notice.lock().unwrap() = None;
    }

    pub fn reload(&mut self) {
        *self.data.lock().unwrap() = Data::default();
        self.dt_pick = None;
        self.draft = None;
    }

    /// Opens a Battlelog user's first BF3 PC soldier (looked up in the background).
    pub fn open_user(&mut self, ctx: &egui::Context, username: String, cookie: Option<String>) {
        self.lookup_busy = true;
        self.lookup_error.clear();
        let (slot, ctx) = (self.looking_up.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = soldier::personas(&session::http(), cookie.as_deref(), &username)
                .map(|l| l[0].clone());
            *slot.lock().unwrap() = Some(r);
            ctx.request_repaint();
        });
    }

    fn tr(&self, sid: &str, fallback: &str) -> String {
        self.strings
            .lock()
            .unwrap()
            .get(sid)
            .cloned()
            .unwrap_or_else(|| fallback.to_string())
    }

    fn ensure(&self, ctx: &egui::Context, tab: Tab, session: Option<&Session>) {
        let Some(p) = self.persona.clone() else {
            return;
        };
        let data = self.data.clone();
        macro_rules! fetch {
            ($field:ident, $call:expr) => {{
                let mut d = data.lock().unwrap();
                if matches!(d.$field, Load::Idle) {
                    d.$field = Load::Loading;
                    drop(d);
                    let (data, ctx, p) = (data.clone(), ctx.clone(), p.clone());
                    std::thread::spawn(move || {
                        let http = session::http();
                        #[allow(clippy::redundant_closure_call)]
                        let r = ($call)(&http, &p, &data);
                        data.lock().unwrap().$field = match r {
                            Ok(v) => Load::Ready(v),
                            Err(e) => Load::Failed(e),
                        };
                        ctx.request_repaint();
                    });
                }
            }};
        }
        // The overview is always needed (header, and the user id for assignments).
        fetch!(overview, |h: &soldier::Http,
                          p: &Persona,
                          _: &Arc<Mutex<Data>>| {
            soldier::overview(h, p)
        });
        match tab {
            Tab::Overview => {}
            Tab::Unlocks => fetch!(unlocks, |h: &soldier::Http, p: &Persona, _: &Arc<Mutex<Data>>| soldier::unlocks(h, p)),
            Tab::Weapons => fetch!(
                weapons,
                |h: &soldier::Http, p: &Persona, _: &Arc<Mutex<Data>>| soldier::weapons(h, p)
            ),
            Tab::Vehicles => fetch!(
                vehicles,
                |h: &soldier::Http, p: &Persona, _: &Arc<Mutex<Data>>| soldier::vehicles(h, p)
            ),
            Tab::Awards => fetch!(
                awards,
                |h: &soldier::Http, p: &Persona, _: &Arc<Mutex<Data>>| soldier::awards(h, p)
            ),
            Tab::Assignments | Tab::Dogtags | Tab::Loadout => {
                let user_id = match &data.lock().unwrap().overview {
                    Load::Ready(o) => Some(o.user_id.clone()),
                    _ => None,
                };
                let Some(uid) = user_id else { return };
                if tab != Tab::Dogtags {
                    let uid = uid.clone();
                    fetch!(assignments, move |h: &soldier::Http, p: &Persona, _: &Arc<Mutex<Data>>| soldier::assignments(h, p, &uid));
                }
                if tab == Tab::Dogtags {
                    let uid = uid.clone();
                    fetch!(dogtags, move |h: &soldier::Http, p: &Persona, _: &Arc<Mutex<Data>>| gear::dogtags(h, p, &uid));
                }
                if tab == Tab::Loadout {
                    let Some(session) = session.cloned() else { return };
                    fetch!(weapons, |h: &soldier::Http, p: &Persona, _: &Arc<Mutex<Data>>| soldier::weapons(h, p));
                    fetch!(awards, |h: &soldier::Http, p: &Persona, _: &Arc<Mutex<Data>>| soldier::awards(h, p));
                    fetch!(loadout, move |h: &soldier::Http, p: &Persona, _: &Arc<Mutex<Data>>| gear::loadout(h, &session, p, &uid));
                }
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, images: &Images, prefix: &str, session: Option<&Session>) {
        let found = self.looking_up.lock().unwrap().take();
        if let Some(r) = found {
            self.lookup_busy = false;
            match r {
                Ok(p) => {
                    self.persona = None;
                    self.open(p);
                }
                Err(e) => {
                    self.persona = None;
                    self.lookup_error = e;
                }
            }
        }
        if !self.strings_requested && !prefix.is_empty() {
            self.strings_requested = true;
            let (strings, ctx, prefix) = (self.strings.clone(), ctx.clone(), prefix.to_string());
            std::thread::spawn(move || {
                let m = soldier::strings(&session::http(), &prefix);
                *strings.lock().unwrap() = m;
                ctx.request_repaint();
            });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            if self.lookup_busy {
                ui.centered_and_justified(|ui| ui.spinner());
                return;
            }
            let Some(p) = self.persona.clone() else {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(if self.lookup_error.is_empty() { "Sign in to see your soldier." } else { self.lookup_error.as_str() })
                            .color(DIM)
                            .size(15.0),
                    )
                });
                return;
            };
            let own = session.is_some_and(|s| s.persona_id == p.id);
            if self.tab == Tab::Loadout && !own {
                self.tab = Tab::Overview;
            }
            if let Some(slug) = self.open_weapon.borrow_mut().take() {
                self.tab = Tab::Weapons;
                self.detail = Some(ItemPage::Weapon(slug));
            }
            self.ensure(ctx, self.tab, session);
            ui.horizontal(|ui| {
                ui.label(RichText::new(&p.name).strong().size(16.0));
                ui.add_space(12.0);
                for (t, label) in [
                    (Tab::Overview, "Overview"),
                    (Tab::Weapons, "Weapons"),
                    (Tab::Vehicles, "Vehicles"),
                    (Tab::Awards, "Awards"),
                    (Tab::Assignments, "Assignments"),
                    (Tab::Dogtags, "Dog Tags"),
                    (Tab::Loadout, "Loadout"),
                    (Tab::Unlocks, "Unlocks"),
                ] {
                    if t == Tab::Loadout && !own {
                        continue;
                    }
                    if ui
                        .selectable_label(self.tab == t, RichText::new(label).strong())
                        .clicked()
                    {
                        self.tab = t;
                        self.detail = None;
                        *self.notice.lock().unwrap() = None;
                    }
                }
                if let Some(session) = session {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let go = ui.button("Find").clicked();
                        let r = ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Find soldier by name…").desired_width(220.0));
                        if go || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                            self.find(ctx, session);
                        }
                    });
                }
            });
            if let Some((text, ok)) = self.notice.lock().unwrap().clone() {
                ui.colored_label(if ok { GOOD } else { BAD }, text);
            }
            if self.search_results(ui, images) {
                return;
            }
            ui.add_space(6.0);
            let data = self.data.clone();
            let d = data.lock().unwrap();
            macro_rules! ready {
                ($field:ident) => {
                    match &d.$field {
                        Load::Ready(v) => v,
                        Load::Failed(e) => {
                            ui.colored_label(BAD, e);
                            return;
                        }
                        _ => {
                            ui.centered_and_justified(|ui| ui.spinner());
                            return;
                        }
                    }
                };
            }
            match self.tab {
                Tab::Overview => {
                    let o = ready!(overview);
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.overview(ui, images, prefix, &p, o));
                }
                Tab::Weapons => {
                    let w = ready!(weapons).clone();
                    drop(d);
                    if let Some(ItemPage::Weapon(slug)) = self.detail.clone() {
                        if let Some(x) = w.list.iter().find(|x| x.slug == slug || x.guid == slug) {
                            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.weapon_page(ui, images, prefix, x));
                            return;
                        }
                    }
                    self.weapons(ui, images, prefix, &w);
                }
                Tab::Vehicles => {
                    let v = ready!(vehicles).clone();
                    drop(d);
                    if let Some(ItemPage::Vehicle(guid)) = self.detail.clone() {
                        if let Some(x) = v.list.iter().find(|x| x.guid == guid) {
                            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.vehicle_page(ui, images, prefix, x));
                            return;
                        }
                    }
                    self.vehicles(ui, images, prefix, &v);
                }
                Tab::Awards => {
                    let a = ready!(awards);
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.awards(ui, images, prefix, a));
                }
                Tab::Assignments => {
                    if let Load::Failed(e) = &d.overview {
                        ui.colored_label(BAD, e);
                        return;
                    }
                    let t = ready!(assignments);
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.assignments(ui, images, prefix, t));
                }
                Tab::Unlocks => {
                    let u = ready!(unlocks);
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.unlocks(ui, images, prefix, u));
                }
                Tab::Dogtags => {
                    let t = ready!(dogtags).clone();
                    drop(d);
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.dogtags(ui, ctx, images, &p, &t, if own { session } else { None }));
                }
                Tab::Loadout => {
                    if let Load::Failed(e) = &d.overview {
                        ui.colored_label(BAD, e);
                        return;
                    }
                    let lo = ready!(loadout);
                    let ws = &ready!(weapons).list;
                    let aw = ready!(awards);
                    let tr = ready!(assignments);
                    let ov = ready!(overview);
                    let ctx_data = Unlocks { weapons: ws, awards: aw, trees: tr, overview: ov, loadout: lo };
                    let Some(session) = session else { return };
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.loadout(ui, ctx, images, prefix, &ctx_data, session));
                }
            }
        });
    }

    fn overview(
        &self,
        ui: &mut egui::Ui,
        images: &Images,
        prefix: &str,
        p: &Persona,
        o: &Overview,
    ) {
        let s = &o.stats;
        let rank = f(&s["rank"]) as u32;
        let score = if f(&s["rankScore"]) > 0.0 {
            f(&s["rankScore"])
        } else {
            f(&s["score"])
        };
        let cur_need = f(&o.cur_rank["pointsNeeded"]);
        let next = (!o.next_rank.is_null()).then_some(&o.next_rank);
        let fav = KITS
            .iter()
            .max_by(|a, b| f(&s["kitTimes"][a.0]).total_cmp(&f(&s["kitTimes"][b.0])))
            .unwrap_or(&KITS[0]);
        ui.set_max_width(1100.0);

        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                pic(
                    ui,
                    images,
                    Some(soldier::portrait(prefix, fav.2, "m")),
                    egui::vec2(110.0, 150.0),
                );
                pic(
                    ui,
                    images,
                    soldier::rank_image(rank, 128),
                    egui::vec2(110.0, 110.0),
                );
                ui.vertical(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new(&p.name).strong().size(24.0));
                    let rank_name = self.tr(o.cur_rank["name"].as_str().unwrap_or(""), "");
                    ui.label(
                        RichText::new(format!(
                            "RANK {rank}{}",
                            if rank_name.is_empty() {
                                String::new()
                            } else {
                                format!(" · {rank_name}")
                            }
                        ))
                        .color(ACCENT)
                        .strong(),
                    );
                    ui.add_space(6.0);
                    match next {
                        Some(n) => {
                            let need = f(&n["pointsNeeded"]);
                            let span = need - cur_need;
                            ui.horizontal(|ui| {
                                bar(
                                    ui,
                                    if span > 0.0 {
                                        (score - cur_need) / span * 100.0
                                    } else {
                                        100.0
                                    },
                                    360.0,
                                );
                                pic(
                                    ui,
                                    images,
                                    soldier::rank_image(f(&n["level"]) as u32, 64),
                                    egui::vec2(32.0, 32.0),
                                );
                            });
                            let nn = self.tr(
                                n["name"].as_str().unwrap_or(""),
                                &format!("Rank {}", f(&n["level"])),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{} / {} points · {} to the next rank ({nn})",
                                    num(score),
                                    num(need),
                                    num(need - score)
                                ))
                                .color(DIM),
                            );
                        }
                        None => {
                            ui.label(
                                RichText::new(format!("{} points · highest rank", num(score)))
                                    .color(DIM),
                            );
                        }
                    }
                    if o.banned {
                        ui.colored_label(BAD, "This soldier is banned on Battlelog.");
                    }
                });
            });
        });
        ui.add_space(8.0);

        let kills = f(&s["kills"]);
        let deaths = f(&s["deaths"]);
        let (wins, losses) = (f(&s["numWins"]), f(&s["numLosses"]));
        let stat_cards: Vec<(&str, String, String)> = vec![
            ("SCORE / MIN", num(f(&s["scorePerMinute"])), String::new()),
            (
                "K/D",
                if deaths > 0.0 {
                    format!("{:.2}", kills / deaths)
                } else {
                    "—".into()
                },
                format!("{} kills · {} deaths", num(kills), num(deaths)),
            ),
            (
                "ACCURACY",
                format!("{:.1} %", f(&s["accuracy"])),
                format!(
                    "{} / {} shots",
                    num(f(&s["shotsHit"])),
                    num(f(&s["shotsFired"]))
                ),
            ),
            (
                "TIME PLAYED",
                time(f(&s["timePlayed"])),
                format!("{} rounds", num(f(&s["numRounds"]))),
            ),
            (
                "WINS",
                if wins + losses > 0.0 {
                    format!("{:.0} %", wins / (wins + losses) * 100.0)
                } else {
                    "—".into()
                },
                format!("{} W / {} L", num(wins), num(losses)),
            ),
            (
                "SKILL",
                if s["skill"].is_null() {
                    "—".into()
                } else {
                    num(f(&s["skill"]))
                },
                String::new(),
            ),
        ];
        ui.columns(6, |cols| {
            for (col, (label, value, sub)) in cols.iter_mut().zip(stat_cards) {
                card(col, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(label).size(11.0).color(DIM));
                    ui.label(RichText::new(value).size(20.0).strong());
                    ui.label(
                        RichText::new(if sub.is_empty() { " ".into() } else { sub })
                            .size(11.0)
                            .color(DIM),
                    );
                });
            }
        });
        ui.add_space(8.0);

        card(ui, |ui| {
            ui.set_width(ui.available_width());
            heading(ui, "CLASSES");
            ui.columns(4, |cols| {
                for (col, (id, label, file)) in cols.iter_mut().zip(KITS) {
                    col.horizontal(|ui| {
                        pic(
                            ui,
                            images,
                            Some(soldier::portrait(prefix, file, "s")),
                            egui::vec2(48.0, 64.0),
                        );
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                pic(
                                    ui,
                                    images,
                                    Some(soldier::kit_icon(prefix, file)),
                                    egui::vec2(18.0, 18.0),
                                );
                                ui.label(RichText::new(*label).strong().color(if fav.0 == *id {
                                    ACCENT
                                } else {
                                    Color32::WHITE
                                }));
                            });
                            ui.label(
                                RichText::new(format!("{} points", num(f(&s["kitScores"][id]))))
                                    .strong(),
                            );
                            let share = f(&s["kitTimesInPercentage"][id]);
                            ui.label(
                                RichText::new(format!(
                                    "{} · {:.0} %",
                                    time(f(&s["kitTimes"][id])),
                                    share
                                ))
                                .size(11.0)
                                .color(DIM),
                            );
                            bar(ui, share, 140.0);
                            ui.label(
                                RichText::new(format!("★ {}", num(f(&s["serviceStars"][id]))))
                                    .size(11.0)
                                    .color(ACCENT),
                            );
                        });
                    });
                }
            });
        });
        ui.add_space(8.0);

        if !o.top.is_empty() {
            card(ui, |ui| {
                ui.set_width(ui.available_width());
                heading(ui, "TOP WEAPONS");
                let rs = tiles(ui, &o.top, 170.0, |ui, w| {
                    pic(
                        ui,
                        images,
                        soldier::item_image(prefix, &w.image, "147x88"),
                        egui::vec2(147.0, 88.0),
                    );
                    ui.label(RichText::new(self.tr(&w.name_sid, &w.name)).strong());
                    ui.label(
                        RichText::new(format!("{} kills · {}", num(w.kills), time(w.time)))
                            .size(11.0)
                            .color(DIM),
                    );
                    ui.label(
                        RichText::new(format!("★ {}", num(w.stars)))
                            .size(11.0)
                            .color(ACCENT),
                    );
                });
                for (r, w) in rs.into_iter().zip(&o.top) {
                    if r.interact(egui::Sense::click()).on_hover_text("Open weapon page").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        *self.open_weapon.borrow_mut() = Some(if w.slug.is_empty() { w.guid.clone() } else { w.slug.clone() });
                    }
                }
            });
            ui.add_space(8.0);
        }

        ui.columns(2, |cols| {
            card(&mut cols[0], |ui| {
                ui.set_width(ui.available_width());
                heading(ui, "SCORE BREAKDOWN");
                let total: f64 = SCORE_PARTS.iter().map(|(k, _)| f(&s[*k])).sum();
                egui::Grid::new("score")
                    .num_columns(3)
                    .spacing([12.0, 4.0])
                    .show(ui, |ui| {
                        for (k, label) in SCORE_PARTS.iter().filter(|(k, _)| f(&s[*k]) > 0.0) {
                            ui.label(*label);
                            bar(
                                ui,
                                if total > 0.0 {
                                    f(&s[*k]) / total * 100.0
                                } else {
                                    0.0
                                },
                                160.0,
                            );
                            ui.label(num(f(&s[*k])));
                            ui.end_row();
                        }
                    });
            });
            card(&mut cols[1], |ui| {
                ui.set_width(ui.available_width());
                heading(ui, "GAME MODE RESULTS");
                egui::Grid::new("modes")
                    .num_columns(3)
                    .spacing([12.0, 4.0])
                    .show(ui, |ui| {
                        for (name, w, l) in MODE_RESULTS {
                            let (w, l) = (f(&s[*w]), f(&s[*l]));
                            if w + l == 0.0 {
                                continue;
                            }
                            ui.label(*name);
                            ui.label(format!("{} W / {} L", num(w), num(l)));
                            ui.label(
                                RichText::new(format!("{:.0} %", w / (w + l) * 100.0)).color(DIM),
                            );
                            ui.end_row();
                        }
                    });
            });
        });
        ui.add_space(8.0);
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            heading(ui, "OTHER");
            egui::Grid::new("extra")
                .num_columns(8)
                .spacing([16.0, 4.0])
                .show(ui, |ui| {
                    for (i, (k, label)) in
                        EXTRA.iter().filter(|(k, _)| !s[*k].is_null()).enumerate()
                    {
                        ui.label(RichText::new(*label).color(DIM));
                        ui.label(if *k == "longestHeadshot" {
                            format!("{:.1}", f(&s[*k]))
                        } else {
                            num(f(&s[*k]))
                        });
                        if i % 4 == 3 {
                            ui.end_row();
                        }
                    }
                });
        });
    }

    fn weapons(&mut self, ui: &mut egui::Ui, images: &Images, prefix: &str, w: &soldier::WeaponStats) {
        egui::Panel::right("unlock-progression").exact_size(300.0).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(4.0);
                heading(ui, "UNLOCK PROGRESSION");
                for (kit, list) in &w.kit_unlocks {
                    if list.is_empty() {
                        continue;
                    }
                    let (label, file) = KITS.iter().find(|k| k.0 == kit).map(|k| (k.1, Some(k.2))).unwrap_or(("General", None));
                    self.prog_group(ui, images, prefix, file.map(|f| soldier::kit_icon(prefix, f)), label, list);
                }
                if !w.spec_unlocks.is_empty() {
                    self.prog_group(ui, images, prefix, None, "Specializations", &w.spec_unlocks);
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("CLASS").size(11.0).color(DIM));
            for (k, label) in [("", "All"), ("1", "Assault"), ("2", "Engineer"), ("32", "Support"), ("8", "Recon"), ("64", "General")] {
                if ui.selectable_label(self.weapon_kit == k, label).clicked() {
                    self.weapon_kit = k.to_string();
                }
            }
            ui.add_space(16.0);
            ui.checkbox(&mut self.hide_unused, "Hide unused");
        });
        ui.horizontal_wrapped(|ui| {
            if ui.selectable_label(self.weapon_cat.is_empty(), "All").clicked() {
                self.weapon_cat.clear();
            }
            for (key, label) in WEAPON_CATS {
                if w.list.iter().any(|x| x.category == *key) && ui.selectable_label(self.weapon_cat == *key, *label).clicked() {
                    self.weapon_cat = key.to_string();
                }
            }
        });
        ui.add_space(4.0);
        let att = |x: &Weapon| {
            let done = x.attachments.iter().filter(|a| attachment_state(a, x.kills).0 == Some(true)).count();
            (done, x.attachments.len())
        };
        let mut shown: Vec<&Weapon> = w
            .list
            .iter()
            .filter(|x| self.weapon_cat.is_empty() || x.category == self.weapon_cat)
            .filter(|x| self.weapon_kit.is_empty() || x.kit == self.weapon_kit)
            .filter(|x| !self.hide_unused || x.kills > 0.0 || x.time > 0.0)
            .collect();
        let (col, asc) = self.weapon_sort;
        shown.sort_by(|a, b| {
            let o = match col {
                Col::Name => self.tr(&a.name_sid, &a.name).cmp(&self.tr(&b.name_sid, &b.name)),
                Col::Kills => a.kills.total_cmp(&b.kills),
                Col::Headshots => a.headshots.total_cmp(&b.headshots),
                Col::Accuracy => (a.shots_hit / a.shots_fired.max(1.0)).total_cmp(&(b.shots_hit / b.shots_fired.max(1.0))),
                Col::Time => a.time.total_cmp(&b.time),
                Col::Unlocks => {
                    let r = |x: &Weapon| { let (d, t) = att(x); if t == 0 { -1.0 } else { d as f64 / t as f64 } };
                    r(a).total_cmp(&r(b))
                }
                Col::Stars => (a.stars * 100.0 + a.stars_progress).total_cmp(&(b.stars * 100.0 + b.stars_progress)),
                Col::Destroyed => std::cmp::Ordering::Equal,
            };
            if asc { o } else { o.reverse() }
        });
        if shown.is_empty() {
            ui.label(RichText::new("No weapon matches this selection.").color(DIM));
        }
        let mut open = None;
        let mut sort = None;
        TableBuilder::new(ui)
            .striped(true)
            .sense(egui::Sense::click())
            .column(Column::exact(90.0))
            .column(Column::remainder().at_least(160.0).clip(true))
            .columns(Column::exact(82.0), 4)
            .column(Column::exact(100.0))
            .column(Column::exact(90.0))
            .header(22.0, |mut h| {
                for (t, c) in [("", None), ("WEAPON", Some(Col::Name)), ("KILLS", Some(Col::Kills)), ("HEADSHOTS", Some(Col::Headshots)), ("ACCURACY", Some(Col::Accuracy)), ("TIME", Some(Col::Time)), ("ATTACHMENTS", Some(Col::Unlocks)), ("STARS", Some(Col::Stars))] {
                    h.col(|ui| sort_header(ui, t, c, self.weapon_sort, &mut sort));
                }
            })
            .body(|body| {
                body.rows(52.0, shown.len(), |mut row| {
                    let x = shown[row.index()];
                    row.col(|ui| pic(ui, images, soldier::item_image(prefix, &x.image, "79x43"), egui::vec2(79.0, 43.0)));
                    row.col(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(self.tr(&x.name_sid, &x.name)).strong());
                            let cat = WEAPON_CATS.iter().find(|c| c.0 == x.category).map(|c| c.1).unwrap_or(&x.category);
                            ui.label(RichText::new(cat).size(11.0).color(DIM));
                        });
                    });
                    row.col(|ui| {
                        ui.label(num(x.kills));
                    });
                    row.col(|ui| {
                        ui.label(if x.kills > 0.0 && x.category != "Gadgets" { format!("{} ({:.0} %)", num(x.headshots), x.headshots / x.kills * 100.0) } else { "—".into() });
                    });
                    row.col(|ui| {
                        ui.label(if x.shots_fired > 0.0 { format!("{:.1} %", x.shots_hit / x.shots_fired * 100.0) } else { "—".into() });
                    });
                    row.col(|ui| {
                        ui.label(time(x.time));
                    });
                    row.col(|ui| {
                        let (d, t) = att(x);
                        if t == 0 {
                            ui.label(RichText::new("—").color(DIM));
                        } else {
                            ui.vertical(|ui| {
                                ui.label(RichText::new(format!("{d}/{t}")).size(12.0).color(DIM));
                                bar(ui, d as f64 / t as f64 * 100.0, 70.0);
                            });
                        }
                    });
                    row.col(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(format!("★ {}", num(x.stars))).color(ACCENT)).on_hover_text(format!("{} service stars, {:.0}% to the next", num(x.stars), x.stars_progress));
                            bar(ui, x.stars_progress, 70.0);
                        });
                    });
                    if row.response().on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        open = Some(if x.slug.is_empty() { x.guid.clone() } else { x.slug.clone() });
                    }
                });
            });
        if let Some(c) = sort {
            self.weapon_sort = if self.weapon_sort.0 == c { (c, !self.weapon_sort.1) } else { (c, c == Col::Name) };
        }
        if let Some(slug) = open {
            self.detail = Some(ItemPage::Weapon(slug));
        }
        if !w.gadgets.is_empty() {
            ui.add_space(8.0);
            card(ui, |ui| {
                ui.set_width(ui.available_width());
                heading(ui, "GADGETS");
                let rs = tiles(ui, &w.gadgets, 230.0, |ui, g| {
                    ui.horizontal(|ui| {
                        pic(ui, images, soldier::item_image(prefix, &g.image, "90x54"), egui::vec2(90.0, 54.0));
                        ui.vertical(|ui| {
                            ui.label(RichText::new(self.tr(&g.name_sid, &g.name)).strong());
                            ui.label(RichText::new(g.performance.iter().map(|(n, l)| format!("{} {l}", num(*n))).collect::<Vec<_>>().join(" · ")).size(11.0).color(DIM));
                        });
                    });
                });
                for (r, g) in rs.into_iter().zip(&w.gadgets) {
                    let d = self.tr(&g.desc_sid, "");
                    if !d.is_empty() {
                        r.on_hover_text(d);
                    }
                }
            });
        }
    }

    /// A group of the side panel's "Unlock Progression": small pictures with progress.
    fn prog_group(&self, ui: &mut egui::Ui, images: &Images, prefix: &str, icon: Option<String>, label: &str, list: &[soldier::Prog]) {
        let taken = list.iter().filter(|u| u.done).count();
        ui.horizontal(|ui| {
            if icon.is_some() {
                pic(ui, images, icon, egui::vec2(16.0, 16.0));
            }
            ui.label(RichText::new(label).strong());
            ui.label(RichText::new(format!("{taken}/{}", list.len())).size(11.0).color(DIM));
        });
        let rs = tiles(ui, list, 62.0, |ui, u| {
            ui.set_opacity(if u.done { 1.0 } else { 0.55 });
            pic(ui, images, soldier::item_image(prefix, &u.image, "79x43"), egui::vec2(60.0, 33.0));
            if !u.done {
                bar(ui, u.completion, 58.0);
            }
        });
        for (r, u) in rs.into_iter().zip(list) {
            r.on_hover_text([self.tr(&u.name_sid, &u.name_sid), self.tr(&u.desc_sid, ""), prog_text(u)].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n"));
        }
        ui.add_space(8.0);
    }

    fn vehicles(&mut self, ui: &mut egui::Ui, images: &Images, prefix: &str, v: &soldier::VehicleStats) {
        egui::Panel::right("vehicle-progression").exact_size(300.0).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(4.0);
                heading(ui, "UNLOCK PROGRESSION");
                for (cat, list) in &v.cat_unlocks {
                    let sample = v.list.iter().find(|x| &x.category == cat).map(|x| x.image.clone()).unwrap_or_default();
                    self.prog_group(ui, images, prefix, soldier::item_image(prefix, &sample, "79x43"), cat, list);
                }
            });
        });
        ui.checkbox(&mut self.hide_unused, "Hide unused");
        ui.add_space(4.0);
        let mut shown: Vec<&Vehicle> = v.list.iter().filter(|x| !self.hide_unused || x.kills > 0.0 || x.time > 0.0).collect();
        let (col, asc) = self.vehicle_sort;
        shown.sort_by(|a, b| {
            let o = match col {
                Col::Name => self.tr(&a.name_sid, &a.name).cmp(&self.tr(&b.name_sid, &b.name)),
                Col::Destroyed => a.destroyed.total_cmp(&b.destroyed),
                Col::Time => a.time.total_cmp(&b.time),
                Col::Stars => (a.stars * 100.0 + a.stars_progress).total_cmp(&(b.stars * 100.0 + b.stars_progress)),
                _ => a.kills.total_cmp(&b.kills),
            };
            if asc { o } else { o.reverse() }
        });
        if shown.is_empty() {
            ui.label(RichText::new("No vehicle matches this selection.").color(DIM));
            return;
        }
        let mut open = None;
        let mut sort = None;
        TableBuilder::new(ui)
            .striped(true)
            .sense(egui::Sense::click())
            .column(Column::exact(90.0))
            .column(Column::remainder().at_least(160.0).clip(true))
            .columns(Column::exact(86.0), 3)
            .column(Column::exact(96.0))
            .column(Column::exact(90.0))
            .header(22.0, |mut h| {
                for (t, c) in [("", None), ("VEHICLE", Some(Col::Name)), ("KILLS", Some(Col::Kills)), ("DESTROYED", Some(Col::Destroyed)), ("TIME", Some(Col::Time)), ("UPGRADES", None), ("STARS", Some(Col::Stars))] {
                    h.col(|ui| sort_header(ui, t, c, self.vehicle_sort, &mut sort));
                }
            })
            .body(|body| {
                body.rows(52.0, shown.len(), |mut row| {
                    let x = shown[row.index()];
                    row.col(|ui| pic(ui, images, soldier::item_image(prefix, &x.image, "79x43"), egui::vec2(79.0, 43.0)));
                    row.col(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(self.tr(&x.name_sid, &x.name)).strong());
                            ui.label(RichText::new(&x.category).size(11.0).color(DIM));
                        });
                    });
                    row.col(|ui| {
                        ui.label(num(x.kills));
                    });
                    row.col(|ui| {
                        ui.label(num(x.destroyed));
                    });
                    row.col(|ui| {
                        ui.label(time(x.time));
                    });
                    row.col(|ui| {
                        let d = x.unlocks.iter().filter(|u| u.done).count();
                        if x.unlocks.is_empty() {
                            ui.label(RichText::new("—").color(DIM));
                        } else {
                            ui.vertical(|ui| {
                                ui.label(RichText::new(format!("{d}/{}", x.unlocks.len())).size(12.0).color(DIM));
                                bar(ui, d as f64 / x.unlocks.len() as f64 * 100.0, 70.0);
                            });
                        }
                    });
                    row.col(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(format!("★ {}", num(x.stars))).color(ACCENT));
                            bar(ui, x.stars_progress, 70.0);
                        });
                    });
                    if row.response().on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        open = Some(x.guid.clone());
                    }
                });
            });
        if let Some(c) = sort {
            self.vehicle_sort = if self.vehicle_sort.0 == c { (c, !self.vehicle_sort.1) } else { (c, c == Col::Name) };
        }
        if let Some(g) = open {
            self.detail = Some(ItemPage::Vehicle(g));
        }
    }

    fn back(&mut self, ui: &mut egui::Ui) {
        if ui.button("← Back to list").clicked() {
            self.detail = None;
        }
        ui.add_space(6.0);
    }

    fn hero(&self, ui: &mut egui::Ui, images: &Images, prefix: &str, image: &str, category: &str, name: &str, desc: &str, specs: &[(&str, String)], stars: (f64, f64)) {
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                pic(ui, images, soldier::item_image(prefix, image, "512x308"), egui::vec2(380.0, 228.0));
                ui.vertical(|ui| {
                    ui.add_space(6.0);
                    ui.label(RichText::new(category.to_uppercase()).color(ACCENT).strong());
                    ui.label(RichText::new(name).strong().size(24.0));
                    if !desc.is_empty() {
                        ui.label(RichText::new(desc).color(DIM));
                    }
                    ui.add_space(6.0);
                    egui::Grid::new("specs").num_columns(2).spacing([14.0, 3.0]).show(ui, |ui| {
                        for (k, v) in specs {
                            ui.label(RichText::new(*k).color(DIM));
                            ui.label(v);
                            ui.end_row();
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("★ {} service stars", num(stars.0))).color(ACCENT));
                        bar(ui, stars.1, 120.0);
                    });
                });
            });
        });
        ui.add_space(8.0);
    }

    fn stat_row(ui: &mut egui::Ui, cards: Vec<(&str, String, String)>) {
        let n = cards.len();
        ui.columns(n, |cols| {
            for (col, (label, value, sub)) in cols.iter_mut().zip(cards) {
                card(col, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(label).size(11.0).color(DIM));
                    ui.label(RichText::new(value).size(20.0).strong());
                    ui.label(RichText::new(if sub.is_empty() { " ".into() } else { sub }).size(11.0).color(DIM));
                });
            }
        });
        ui.add_space(8.0);
    }

    /// Unlock tile (attachment / upgrade): picture, name, progress, how it unlocks.
    fn unlock_tiles(&self, ui: &mut egui::Ui, images: &Images, prefix: &str, list: &[(String, String, String, Option<bool>, Option<f64>, String)]) {
        let rs = tiles(ui, list, 120.0, |ui, (image, name, _desc, done, pct, text)| {
            ui.set_opacity(if *done == Some(false) { 0.6 } else { 1.0 });
            let r = ui.horizontal(|ui| pic(ui, images, soldier::item_image(prefix, image, "90x54"), egui::vec2(90.0, 54.0))).response;
            if *done == Some(true) {
                ui.painter().text(r.rect.right_top() + egui::vec2(-4.0, 4.0), egui::Align2::RIGHT_TOP, "✔", egui::FontId::proportional(14.0), GOOD);
            }
            ui.label(RichText::new(name).size(12.0).strong());
            if let (Some(p), false) = (pct, *done == Some(true)) {
                bar(ui, *p, 110.0);
            }
            ui.label(RichText::new(text).size(11.0).color(DIM));
        });
        for (r, (_, name, desc, _, _, text)) in rs.into_iter().zip(list) {
            r.on_hover_text([name.clone(), desc.clone(), text.clone()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n"));
        }
    }

    fn weapon_page(&mut self, ui: &mut egui::Ui, images: &Images, prefix: &str, w: &Weapon) {
        self.back(ui);
        let name = self.tr(&w.name_sid, &w.name);
        let cat = WEAPON_CATS.iter().find(|c| c.0 == w.category).map(|c| c.1).unwrap_or(&w.category).to_string();
        let mut specs: Vec<(&str, String)> = vec![];
        if !w.fire_modes.is_empty() {
            specs.push(("Fire mode", w.fire_modes.join(" · ")));
        }
        if w.rate_of_fire > 0.0 {
            specs.push(("Rate of fire", format!("{} RPM", num(w.rate_of_fire))));
        }
        if !w.ammo.is_empty() {
            specs.push(("Ammo", w.ammo.clone()));
        }
        if !w.range.is_empty() {
            let range = match w.range.as_str() {
                "BF3_ID_P_RANGE_SHORT" => "Short".to_string(),
                "BF3_ID_P_RANGE_MEDIUM" => "Medium".to_string(),
                "BF3_ID_P_RANGE_LONG" => "Long".to_string(),
                other => self.tr(other, other),
            };
            specs.push(("Range", range));
        }
        let image = if w.big_image.is_empty() { w.image.trim_end_matches("_american").trim_end_matches("_russian").to_string() } else { w.big_image.clone() };
        self.hero(ui, images, prefix, &image, &cat, &name, &self.tr(&w.desc_sid, ""), &specs, (w.stars, w.stars_progress));
        let mut atts: Vec<(&soldier::Attachment, (Option<bool>, Option<f64>, String))> = w.attachments.iter().map(|a| (a, attachment_state(a, w.kills))).collect();
        atts.sort_by(|x, y| {
            let o = |s: &Option<bool>| match s { Some(false) => 0, None => 1, Some(true) => 2 };
            o(&x.1 .0).cmp(&o(&y.1 .0)).then(x.0.needed.total_cmp(&y.0.needed))
        });
        let done = atts.iter().filter(|x| x.1 .0 == Some(true)).count();
        let next = atts.iter().find(|x| x.1 .0 == Some(false)).map(|x| format!("Next: {}", self.tr(&x.0.name_sid, &x.0.id)));
        Self::stat_row(ui, vec![
            ("KILLS", num(w.kills), String::new()),
            ("HEADSHOTS", num(w.headshots), if w.kills > 0.0 { format!("{:.1} % of kills", w.headshots / w.kills * 100.0) } else { String::new() }),
            ("ACCURACY", if w.shots_fired > 0.0 { format!("{:.1} %", w.shots_hit / w.shots_fired * 100.0) } else { "—".into() }, format!("{} / {} shots", num(w.shots_hit), num(w.shots_fired))),
            ("TIME USED", time(w.time), String::new()),
            ("KILLS / MIN", if w.time > 0.0 { format!("{:.2}", w.kills / (w.time / 60.0)) } else { "—".into() }, String::new()),
            ("ATTACHMENTS", if atts.is_empty() { "—".into() } else { format!("{done} / {}", atts.len()) }, next.unwrap_or_default()),
        ]);
        if !atts.is_empty() {
            card(ui, |ui| {
                ui.set_width(ui.available_width());
                heading(ui, &format!("ATTACHMENTS ({})", atts.len()));
                let list: Vec<_> = atts.iter().map(|(a, (d, p, t))| (a.image.clone(), self.tr(&a.name_sid, a.id.trim_start_matches("ID_P_ANAME_")), self.tr(&a.desc_sid, ""), *d, *p, t.clone())).collect();
                self.unlock_tiles(ui, images, prefix, &list);
            });
        }
    }

    fn vehicle_page(&mut self, ui: &mut egui::Ui, images: &Images, prefix: &str, v: &Vehicle) {
        self.back(ui);
        let name = self.tr(&v.name_sid, &v.name);
        self.hero(ui, images, prefix, &v.image, &v.category, &name, &self.tr(&v.desc_sid, ""), &[], (v.stars, v.stars_progress));
        let done = v.unlocks.iter().filter(|u| u.done).count();
        Self::stat_row(ui, vec![
            ("KILLS", num(v.kills), String::new()),
            ("DESTROYED", num(v.destroyed), String::new()),
            ("TIME USED", time(v.time), String::new()),
            ("UPGRADES", if v.unlocks.is_empty() { "—".into() } else { format!("{done} / {}", v.unlocks.len()) }, String::new()),
        ]);
        if !v.unlocks.is_empty() {
            card(ui, |ui| {
                ui.set_width(ui.available_width());
                heading(ui, &format!("UPGRADES ({})", v.unlocks.len()));
                let list: Vec<_> = v
                    .unlocks
                    .iter()
                    .map(|u| (u.image.clone(), self.tr(&u.name_sid, &u.name_sid), self.tr(&u.desc_sid, ""), Some(u.done).filter(|_| u.kind != "license" || u.done), Some(u.completion), prog_text(u)))
                    .collect();
                self.unlock_tiles(ui, images, prefix, &list);
            });
        }
    }

    fn awards(&self, ui: &mut egui::Ui, images: &Images, prefix: &str, a: &Awards) {
        if !a.upcoming.is_empty() {
            card(ui, |ui| {
                ui.set_width(ui.available_width());
                heading(ui, "COMING UP");
                let rs = tiles(ui, &a.upcoming, 118.0, |ui, x| {
                    ui.vertical_centered(|ui| {
                        pic(ui, images, soldier::award_image(prefix, x), if x.medal { egui::vec2(64.0, 64.0) } else { egui::vec2(96.0, 32.0) });
                        ui.label(RichText::new(self.tr(&x.name_sid, &x.code)).size(11.0));
                        if x.needed > 0.0 {
                            bar(ui, x.actual / x.needed * 100.0, 90.0);
                            ui.label(RichText::new(format!("{} / {}", num(x.actual), num(x.needed))).size(10.0).color(DIM));
                        }
                    });
                });
                for (r, x) in rs.into_iter().zip(&a.upcoming) {
                    let how = self.tr(&x.desc_sid, "");
                    r.on_hover_text([self.tr(&x.name_sid, &x.code), if how.is_empty() { String::new() } else { format!("How to earn: {how}") }].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("
"));
                }
            });
            ui.add_space(8.0);
        }
        for (title, list, size) in [
            ("RIBBONS", &a.ribbons, egui::vec2(96.0, 32.0)),
            ("MEDALS", &a.medals, egui::vec2(64.0, 64.0)),
        ] {
            card(ui, |ui| {
                ui.set_width(ui.available_width());
                let taken = list.iter().filter(|x| x.times > 0.0).count();
                ui.horizontal(|ui| {
                    heading(ui, title);
                    ui.label(RichText::new(format!("{taken} / {} earned", list.len())).color(DIM));
                });
                let rs = tiles(ui, list, 118.0, |ui, x| {
                    let name = self.tr(&x.name_sid, &x.code);
                    ui.set_opacity(if x.times > 0.0 { 1.0 } else { 0.45 });
                    ui.vertical_centered(|ui| {
                        pic(ui, images, soldier::award_image(prefix, x), size);
                        ui.label(RichText::new(&name).size(11.0));
                        if x.times > 0.0 {
                            ui.label(
                                RichText::new(format!("×{}", num(x.times)))
                                    .size(11.0)
                                    .color(ACCENT),
                            );
                        } else if x.needed > 0.0 {
                            bar(ui, x.actual / x.needed * 100.0, 90.0);
                        }
                    });
                });
                for (r, x) in rs.into_iter().zip(list.iter()) {
                    let name = self.tr(&x.name_sid, &x.code);
                    let how = self.tr(&x.desc_sid, "");
                    let how = if how.is_empty() { how } else { format!("How to earn: {how}") };
                    let status = if x.times > 0.0 {
                        format!("Earned {} times", num(x.times))
                    } else if x.needed > 0.0 {
                        format!("Progress: {} / {}", num(x.actual), num(x.needed))
                    } else {
                        String::new()
                    };
                    r.on_hover_text(
                        [name, how, status]
                            .into_iter()
                            .filter(|t| !t.is_empty())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                }
            });
            ui.add_space(8.0);
        }
    }

    fn assignments(&self, ui: &mut egui::Ui, images: &Images, prefix: &str, trees: &[Tree]) {
        if trees.is_empty() {
            ui.label(RichText::new("No assignments.").color(DIM));
        }
        for t in trees {
            card(ui, |ui| {
                ui.set_width(ui.available_width());
                let done = t.missions.iter().filter(|m| m.completion >= 100.0).count();
                ui.horizontal(|ui| {
                    pic(ui, images, Some(crate::api::expansion_logo(prefix, t.expansion)), egui::vec2(110.0, 22.0));
                    heading(
                        ui,
                        &EXPANSIONS
                            .iter()
                            .find(|e| e.0 == t.expansion)
                            .map(|e| e.1.to_uppercase())
                            .unwrap_or(format!("EXPANSION {}", t.expansion)),
                    );
                    ui.label(
                        RichText::new(format!("{done} / {} completed", t.missions.len()))
                            .color(DIM),
                    );
                });
                let rs = tiles(ui, &t.missions, 266.0, |ui, m| {
                    egui::Frame::new()
                        .fill(Color32::from_rgb(0x1e, 0x29, 0x35))
                        .corner_radius(4.0)
                        .inner_margin(8.0)
                        .show(ui, |ui| {
                            ui.set_width(250.0);
                            ui.set_min_height(130.0);
                            ui.horizontal(|ui| {
                                pic(
                                    ui,
                                    images,
                                    soldier::mission_image(prefix, t.expansion, &m.image),
                                    egui::vec2(64.0, 64.0),
                                );
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(self.tr(&m.name_sid, &m.name_sid))
                                            .strong()
                                            .color(if m.completion >= 100.0 {
                                                ACCENT
                                            } else {
                                                Color32::WHITE
                                            }),
                                    );
                                    bar(ui, m.completion, 160.0);
                                    ui.label(
                                        RichText::new(if m.completion >= 100.0 {
                                            "Completed".into()
                                        } else {
                                            format!("{:.0} %", m.completion)
                                        })
                                        .size(11.0)
                                        .color(DIM),
                                    );
                                });
                            });
                            for c in &m.criteria {
                                let fmt = |n: f64| if c.hours { time(n) } else { num(n) };
                                ui.label(
                                    RichText::new(format!(
                                        "{} — {} / {}",
                                        self.tr(&c.desc_sid, "Criterion"),
                                        fmt(c.actual.min(c.needed)),
                                        fmt(c.needed)
                                    ))
                                    .size(11.0)
                                    .color(DIM),
                                );
                            }
                            if !m.rewards.is_empty() {
                                ui.add_space(4.0);
                                ui.label(RichText::new("REWARDS").size(10.0).color(DIM));
                                for rw in &m.rewards {
                                    ui.horizontal(|ui| {
                                        pic(ui, images, soldier::item_image(prefix, &rw.image, "79x43"), egui::vec2(44.0, 24.0));
                                        ui.label(RichText::new(self.tr(&rw.name_sid, &rw.name_sid)).size(11.0));
                                    });
                                }
                            }
                        });
                });
                for (r, m) in rs.into_iter().zip(&t.missions) {
                    let d = self.tr(&m.desc_sid, "");
                    if !d.is_empty() {
                        r.on_hover_text(d);
                    }
                }
            });
            ui.add_space(8.0);
        }
    }

    /* ---------- dog tags ---------- */

    fn dogtag(&self, ui: &mut egui::Ui, images: &Images, image: &str, size: u32, name: Option<(&str, &str)>) -> egui::Response {
        let px = egui::vec2(size as f32, size as f32 * 148.0 / 256.0);
        let r = match gear::dogtag_image(image, size).and_then(|u| images.get(&u)) {
            Some(uri) => ui.add(egui::Image::new(uri).fit_to_exact_size(px).sense(egui::Sense::click())),
            None => ui.allocate_exact_size(px, egui::Sense::click()).1,
        };
        // Like Battlelog: the left tag carries the clan tag and soldier name.
        if let Some((soldier, clan)) = name {
            let lines: Vec<String> = [(!clan.is_empty()).then(|| format!("[{clan}]")), Some(soldier.to_uppercase())].into_iter().flatten().collect();
            let font = egui::FontId::proportional(px.y * if soldier.len() > 13 { 0.09 } else { 0.11 });
            let x = r.rect.left() + px.x * 0.30;
            let mut y = r.rect.top() + px.y * 0.42;
            for l in lines {
                ui.painter().text(egui::pos2(x, y), egui::Align2::LEFT_CENTER, l, font.clone(), Color32::from_gray(225));
                y += px.y * 0.14;
            }
        }
        r
    }

    fn save(&self, ctx: &egui::Context, job: impl FnOnce(&soldier::Http) -> Result<String, String> + Send + 'static, after: impl FnOnce(&Arc<Mutex<Data>>) + Send + 'static) {
        let (saving, notice, data, ctx) = (self.saving.clone(), self.notice.clone(), self.data.clone(), ctx.clone());
        *saving.lock().unwrap() = true;
        std::thread::spawn(move || {
            let r = job(&session::http());
            *saving.lock().unwrap() = false;
            match r {
                Ok(msg) => {
                    *notice.lock().unwrap() = Some((msg, true));
                    after(&data);
                }
                Err(e) => *notice.lock().unwrap() = Some((format!("Couldn't save: {e}"), false)),
            }
            ctx.request_repaint();
        });
    }

    fn dogtags(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, images: &Images, p: &Persona, d: &Dogtags, session: Option<&Session>) {
        let cat = gear::catalog();
        let cur = (d.basic, d.advanced);
        let sel = self.dt_pick.unwrap_or(cur);
        let changed = sel != cur;
        let saving = *self.saving.lock().unwrap();
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            heading(ui, "EQUIPPED DOG TAGS");
            ui.horizontal_top(|ui| {
                for (slot, idx, label) in [("basic", sel.0, "Left dog tag"), ("advanced", sel.1, "Right dog tag")] {
                    let t = cat.tags[slot].get(&idx).cloned().unwrap_or_default();
                    ui.vertical(|ui| {
                        self.dogtag(ui, images, &t.image, 256, (slot == "basic").then_some((p.name.as_str(), d.clan.as_str())));
                        ui.label(RichText::new(self.tr(&t.name_sid, &t.image)).strong().color(if (slot == "basic" && sel.0 != cur.0) || (slot == "advanced" && sel.1 != cur.1) { ACCENT } else { Color32::WHITE }));
                        ui.label(RichText::new(label).size(11.0).color(DIM));
                    });
                    ui.add_space(16.0);
                }
            });
            if let Some(session) = session {
                ui.horizontal(|ui| {
                    if changed {
                        ui.label(RichText::new("Change not saved yet.").color(ACCENT));
                        if ui.button("Cancel").clicked() {
                            self.dt_pick = None;
                        }
                        let btn = egui::Button::new(RichText::new(if saving { "Saving…" } else { "Save" }).strong().color(Color32::BLACK)).fill(ACCENT);
                        if ui.add_enabled(!saving, btn).clicked() {
                            let (session, p, clan) = (session.clone(), p.clone(), d.clan.clone());
                            let want = sel;
                            self.dt_pick = None;
                            self.save(
                                ctx,
                                move |h| gear::save_dogtags(h, &session, &p, &clan, want.0, want.1).map(|_| "Dog tags saved".to_string()),
                                move |data| {
                                    if let Load::Ready(t) = &mut data.lock().unwrap().dogtags {
                                        t.basic = want.0;
                                        t.advanced = want.1;
                                    }
                                },
                            );
                        }
                    } else {
                        ui.label(RichText::new("Click an unlocked dog tag below to change it (left tags go to the left slot, right tags to the right).").color(DIM));
                    }
                });
            }
        });
        ui.add_space(8.0);

        if !d.seen.is_empty() {
            card(ui, |ui| {
                ui.set_width(ui.available_width());
                heading(ui, &format!("COLLECTED ENEMY DOG TAGS ({})", d.seen.len()));
                tiles(ui, &d.seen, 200.0, |ui, t| {
                    ui.horizontal(|ui| {
                        self.dogtag(ui, images, &t.image, 61, None);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(if t.clan.is_empty() { t.name.clone() } else { format!("[{}] {}", t.clan, t.name) }).strong());
                            ui.label(RichText::new(format!("{}×", num(t.count))).size(11.0).color(DIM));
                        });
                    });
                });
            });
            ui.add_space(8.0);
        }

        let total = d.unlocked_basic.len() + d.unlocked_advanced.len();
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} dog tags unlocked", num(total as f64))).color(DIM));
            ui.checkbox(&mut self.dt_only_unlocked, "Unlocked only");
        });
        ui.add_space(4.0);
        const CATS: &[(&str, &str)] = &[("DTC_Weapons", "WEAPON"), ("DTC_Ranks", "RANK"), ("DTC_ServiceStars", "SERVICE STARS"), ("DTC_Ribbons", "RIBBON"), ("DTC_Medals", "MEDAL"), ("DTC_Misc", "MISC")];
        for (c, label) in CATS {
            let mut list: Vec<(&str, u32, &gear::TagInfo, bool)> = vec![];
            for slot in ["basic", "advanced"] {
                let unlocked = if slot == "basic" { &d.unlocked_basic } else { &d.unlocked_advanced };
                for (idx, t) in &cat.tags[slot] {
                    let open = unlocked.contains(idx);
                    if t.category != *c || (t.hidden && !open) || (self.dt_only_unlocked && !open) {
                        continue;
                    }
                    list.push((slot, *idx, t, open));
                }
            }
            if list.is_empty() {
                continue;
            }
            list.sort_by_key(|x| !x.3);
            let open = list.iter().filter(|x| x.3).count();
            card(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    heading(ui, label);
                    ui.label(RichText::new(format!("{open} / {}", list.len())).color(DIM));
                });
                let mut pick = None;
                tiles(ui, &list, 136.0, |ui, (slot, idx, t, open)| {
                    let selected = if *slot == "basic" { sel.0 == *idx } else { sel.1 == *idx };
                    ui.set_opacity(if *open { 1.0 } else { 0.4 });
                    let r = self.dogtag(ui, images, &t.image, 128, (*slot == "basic").then_some((p.name.as_str(), d.clan.as_str())));
                    if selected {
                        ui.painter().rect_stroke(r.rect.expand(2.0), 4.0, egui::Stroke::new(2.0, ACCENT), egui::StrokeKind::Outside);
                    }
                    ui.label(RichText::new(self.tr(&t.name_sid, &t.image)).size(11.0));
                    let tip = [self.tr(&t.name_sid, ""), self.tr(&t.desc_sid, ""), if !*open { "Locked".into() } else if session.is_some() { format!("Click to use as {} dog tag", if *slot == "basic" { "left" } else { "right" }) } else { String::new() }];
                    let r = r.on_hover_text(tip.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n"));
                    if r.clicked() && *open && session.is_some() {
                        pick = Some((*slot, *idx));
                    }
                });
                if let Some((slot, idx)) = pick {
                    let mut v = self.dt_pick.unwrap_or(cur);
                    if slot == "basic" { v.0 = idx } else { v.1 = idx }
                    self.dt_pick = Some(v);
                }
            });
            ui.add_space(8.0);
        }
    }

    /* ---------- loadout ---------- */

    fn loadout(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, images: &Images, prefix: &str, u: &Unlocks, session: &Session) {
        let lo = u.loadout;
        let draft = self.draft.get_or_insert_with(|| Draft {
            kit: lo.kit_order.first().cloned().unwrap_or_else(|| "1".into()),
            kits: lo.kits.clone(),
            accessories: lo.accessories.clone(),
            vehicles: lo.vehicles.clone(),
            dirty: false,
            picker: None,
        });
        let saving = *self.saving.lock().unwrap();
        let mut apply = false;
        let mut undo = false;
        ui.horizontal(|ui| {
            for k in &lo.kit_order {
                let (_, label, file) = KITS.iter().find(|x| x.0 == k).copied().unwrap_or(("", "Class", "assault"));
                ui.horizontal(|ui| {
                    pic(ui, images, Some(soldier::kit_icon(prefix, file)), egui::vec2(16.0, 16.0));
                    if ui.selectable_label(draft.kit == *k, RichText::new(label).strong()).clicked() {
                        draft.kit = k.clone();
                        draft.picker = None;
                    }
                });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let btn = egui::Button::new(RichText::new(if saving { "Applying…" } else { "Use this loadout" }).strong().color(Color32::BLACK)).fill(ACCENT);
                if ui.add_enabled(draft.dirty && !saving, btn).clicked() {
                    apply = true;
                }
                if draft.dirty && ui.button("Undo changes").clicked() {
                    undo = true;
                }
            });
        });
        if undo {
            self.draft = None;
            return;
        }
        let draft = self.draft.as_mut().unwrap();
        if apply {
            let (session, kits, acc, veh) = (session.clone(), draft.kits.clone(), draft.accessories.clone(), draft.vehicles.clone());
            let (k2, a2, v2) = (kits.clone(), acc.clone(), veh.clone());
            draft.dirty = false;
            draft.picker = None;
            self.save(
                ctx,
                move |h| gear::use_loadout(h, &session, &kits, &acc, &veh).map(|_| "Loadout applied; it takes effect on your next spawn.".to_string()),
                move |data| {
                    if let Load::Ready(l) = &mut data.lock().unwrap().loadout {
                        l.kits = k2;
                        l.accessories = a2;
                        l.vehicles = v2;
                    }
                },
            );
            return;
        }
        ui.add_space(6.0);
        let strings = self.strings.lock().unwrap().clone();
        let tr = |sid: &str, fallback: &str| strings.get(sid).cloned().unwrap_or_else(|| fallback.to_string());
        let kit = draft.kit.clone();
        let file = KITS.iter().find(|x| x.0 == kit).map(|x| x.2).unwrap_or("assault");
        let mut change: Option<Box<dyn FnOnce(&mut Draft)>> = None;
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                pic(ui, images, Some(soldier::portrait(prefix, file, "m")), egui::vec2(150.0, 210.0));
                ui.vertical(|ui| {
                    for (slot, label) in [("primary", "PRIMARY"), ("secondary", "SECONDARY"), ("gadget1", "GADGET 1"), ("gadget2", "GADGET 2"), ("specialization", "SPECIALIZATION")] {
                        let cur_key = draft.kits.get(&kit).and_then(|k| k.get(slot)).map(|v| v.as_str().map(String::from).unwrap_or_default()).unwrap_or_default();
                        let options = u.options(slot, &kit);
                        let current = options.iter().find(|o| o.key == cur_key).cloned().or_else(|| u.find(&cur_key));
                        let pid = format!("slot:{slot}");
                        ui.horizontal(|ui| {
                            ui.add_sized([110.0, 20.0], egui::Label::new(RichText::new(label).size(11.0).color(DIM)));
                            let (img, name) = current.as_ref().map(|c| (c.image.clone(), tr(&c.name_sid, &c.name))).unwrap_or_default();
                            pic(ui, images, soldier::item_image(prefix, &img, "90x54"), egui::vec2(90.0, 54.0));
                            ui.label(RichText::new(if name.is_empty() { "—".into() } else { name }).strong());
                            if ui.button(if draft.picker.as_deref() == Some(pid.as_str()) { "Close" } else { "Change ▾" }).clicked() {
                                draft.picker = if draft.picker.as_deref() == Some(pid.as_str()) { None } else { Some(pid.clone()) };
                            }
                        });
                        if draft.picker.as_deref() == Some(pid.as_str()) {
                            if let Some(k) = option_grid(ui, images, prefix, &options, &cur_key, &tr) {
                                let (kit, slot) = (kit.clone(), slot.to_string());
                                change = Some(Box::new(move |d: &mut Draft| {
                                    let entry = d.kits.entry(kit).or_insert_with(|| Value::Object(Map::new()));
                                    if let Some(o) = entry.as_object_mut() {
                                        o.insert(slot, Value::String(k));
                                    }
                                }));
                            }
                        }
                        // attachments of the weapon in this slot
                        if slot == "primary" || slot == "secondary" {
                            if let Some(w) = lo.weapons.iter().find(|w| w.guid == cur_key) {
                                let mut slots: Vec<&str> = w.accessories.iter().map(|a| a.slot.as_str()).collect();
                                slots.sort();
                                slots.dedup();
                                ui.horizontal_wrapped(|ui| {
                                    ui.add_space(118.0);
                                    for sl in &slots {
                                        let accs: Vec<&gear::Accessory> = w.accessories.iter().filter(|a| a.slot == *sl).collect();
                                        let chosen_id = draft.accessories.get(&w.guid).and_then(|m| m.get(*sl)).and_then(Value::as_str).map(String::from);
                                        let chosen = chosen_id.as_ref().and_then(|id| accs.iter().find(|a| &a.id == id)).or_else(|| accs.iter().find(|a| a.id.starts_with("ID_P_ANAME_NO") || a.id == "ID_P_ANAME_DEFAULTCAMO")).or(accs.first()).copied();
                                        let Some(chosen) = chosen else { continue };
                                        let apid = format!("acc:{}:{sl}", w.guid);
                                        let name = tr(&chosen.name_sid, chosen.id.trim_start_matches("ID_P_ANAME_"));
                                        let btn = match soldier::item_image(prefix, &chosen.image, "79x43").and_then(|u| images.get(&u)) {
                                            Some(uri) => egui::Button::image_and_text(egui::Image::new(uri).fit_to_exact_size(egui::vec2(52.0, 28.0)), RichText::new(name).size(11.0)),
                                            None => egui::Button::new(RichText::new(name).size(11.0)),
                                        };
                                        let r = ui.add(btn);
                                        if r.on_hover_text(ACC_SLOTS.iter().find(|x| x.0 == *sl).map(|x| x.1).unwrap_or("Attachment")).clicked() {
                                            draft.picker = if draft.picker.as_deref() == Some(apid.as_str()) { None } else { Some(apid.clone()) };
                                        }
                                    }
                                });
                                for sl in &slots {
                                    let apid = format!("acc:{}:{sl}", w.guid);
                                    if draft.picker.as_deref() != Some(apid.as_str()) {
                                        continue;
                                    }
                                    let kills = u.kills(&w.guid);
                                    let options: Vec<Opt> = w
                                        .accessories
                                        .iter()
                                        .filter(|a| a.slot == *sl)
                                        .map(|a| {
                                            let (open, reason) = u.accessory_state(a, &w.guid, kills);
                                            Opt { key: a.id.clone(), name: a.id.trim_start_matches("ID_P_ANAME_").to_string(), name_sid: a.name_sid.clone(), desc_sid: a.desc_sid.clone(), image: a.image.clone(), open, reason }
                                        })
                                        .collect();
                                    let cur = draft.accessories.get(&w.guid).and_then(|m| m.get(*sl)).and_then(Value::as_str).unwrap_or("").to_string();
                                    if let Some(k) = option_grid(ui, images, prefix, &options, &cur, &tr) {
                                        let (g, sl) = (w.guid.clone(), sl.to_string());
                                        change = Some(Box::new(move |d: &mut Draft| {
                                            let entry = d.accessories.entry(g).or_insert_with(|| Value::Object(Map::new()));
                                            if !entry.is_object() {
                                                *entry = Value::Object(Map::new());
                                            }
                                            entry.as_object_mut().unwrap().insert(sl, Value::String(k));
                                        }));
                                    }
                                }
                            }
                        }
                        ui.add_space(4.0);
                    }
                });
            });
        });
        ui.add_space(8.0);
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            heading(ui, "VEHICLES");
            for cat in &lo.vehicle_order {
                let slots = lo.vehicle_unlocks.get(cat).cloned().unwrap_or_default();
                let cur = draft.vehicles.get(cat).and_then(Value::as_object).cloned().unwrap_or_default();
                let mut keys: Vec<String> = if cur.is_empty() { slots.keys().cloned().collect() } else { cur.keys().cloned().collect() };
                keys.sort_by_key(|k| (k.split(' ').next() == Some("gunner"), ["active", "passive", "stance"].iter().position(|x| k.ends_with(x)).unwrap_or(9)));
                ui.horizontal_wrapped(|ui| {
                    ui.add_sized([180.0, 20.0], egui::Label::new(RichText::new(cat.trim_start_matches("Vehicle ")).strong()));
                    for k in &keys {
                        let options = slots.get(k.split(' ').next_back().unwrap_or(k)).or_else(|| slots.get(k)).cloned().unwrap_or_default();
                        let cur_id = cur.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                        let chosen = options.iter().find(|o| o.id == cur_id).or(options.first());
                        let label = chosen.map(|c| tr(&c.name_sid, &c.id)).unwrap_or_else(|| k.clone());
                        let vpid = format!("veh:{cat}:{k}");
                        let img = chosen.and_then(|c| soldier::item_image(prefix, &c.image, "79x43")).and_then(|u| images.get(&u));
                        let btn = match img {
                            Some(uri) => egui::Button::image_and_text(egui::Image::new(uri).fit_to_exact_size(egui::vec2(52.0, 28.0)), RichText::new(label).size(11.0)),
                            None => egui::Button::new(RichText::new(label).size(11.0)),
                        };
                        if ui.add(btn).on_hover_text(VEHICLE_SLOTS.iter().find(|x| x.0 == k).map(|x| x.1).unwrap_or(k)).clicked() {
                            draft.picker = if draft.picker.as_deref() == Some(vpid.as_str()) { None } else { Some(vpid.clone()) };
                        }
                    }
                });
                for k in &keys {
                    let vpid = format!("veh:{cat}:{k}");
                    if draft.picker.as_deref() != Some(vpid.as_str()) {
                        continue;
                    }
                    let options = slots.get(k.split(' ').next_back().unwrap_or(k)).or_else(|| slots.get(k)).cloned().unwrap_or_default();
                    let opts: Vec<Opt> = options
                        .iter()
                        .map(|o| Opt { key: o.id.clone(), name: o.id.trim_start_matches("ID_P_VUNAME_").to_string(), name_sid: o.name_sid.clone(), desc_sid: String::new(), image: o.image.clone(), open: o.completion >= 100.0, reason: "Earn more points in this vehicle class".into() })
                        .collect();
                    let cur_id = cur.get(k).and_then(Value::as_str).map(String::from).unwrap_or_else(|| options.first().map(|o| o.id.clone()).unwrap_or_default());
                    if let Some(id) = option_grid(ui, images, prefix, &opts, &cur_id, &tr) {
                        let (cat, k) = (cat.clone(), k.clone());
                        change = Some(Box::new(move |d: &mut Draft| {
                            let entry = d.vehicles.entry(cat).or_insert_with(|| Value::Object(Map::new()));
                            if let Some(o) = entry.as_object_mut() {
                                o.insert(k, Value::String(id));
                            }
                        }));
                    }
                }
                ui.add_space(2.0);
            }
        });
        if let Some(c) = change {
            c(draft);
            draft.dirty = true;
            draft.picker = None;
        }
    }


    fn find(&mut self, ctx: &egui::Context, session: &Session) {
        let (found, ctx, session, q) = (self.found.clone(), ctx.clone(), session.clone(), self.search.clone());
        if q.trim().is_empty() {
            return;
        }
        *found.lock().unwrap() = Some(None);
        std::thread::spawn(move || {
            let r = soldier::search(&session::http(), &session, &q);
            *found.lock().unwrap() = Some(Some(r));
            ctx.request_repaint();
        });
    }

    /// Search results above the page; returns true while they are shown.
    fn search_results(&mut self, ui: &mut egui::Ui, images: &Images) -> bool {
        let Some(state) = self.found.lock().unwrap().clone() else { return false };
        let mut open = None;
        let mut close = false;
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                heading(ui, &format!("SOLDIERS NAMED \"{}\"", self.search.trim().to_uppercase()));
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
            match &state {
                None => {
                    ui.spinner();
                }
                Some(Err(e)) => {
                    ui.colored_label(BAD, e);
                }
                Some(Ok(list)) if list.is_empty() => {
                    ui.label(RichText::new("No Battlefield 3 PC soldier found.").color(DIM));
                }
                Some(Ok(list)) => {
                    egui::ScrollArea::vertical().max_height(560.0).show(ui, |ui| {
                        for f in list {
                            ui.horizontal(|ui| {
                                pic(ui, images, crate::friends::avatar_url(&f.gravatar), egui::vec2(32.0, 32.0));
                                let name = if f.clan.is_empty() { f.persona.name.clone() } else { format!("[{}] {}", f.clan, f.persona.name) };
                                let mut text = egui::text::LayoutJob::default();
                                text.append(&name, 0.0, egui::TextFormat { font_id: egui::FontId::proportional(14.0), color: Color32::WHITE, ..Default::default() });
                                if !f.username.is_empty() && f.username != f.persona.name {
                                    text.append(&format!("   Battlelog: {}", f.username), 0.0, egui::TextFormat { font_id: egui::FontId::proportional(11.0), color: DIM, ..Default::default() });
                                }
                                if ui.add(egui::Button::new(text).frame(false)).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Open soldier").clicked() {
                                    open = Some(f.persona.clone());
                                }
                            });
                        }
                    });
                }
            }
        });
        if close || open.is_some() {
            *self.found.lock().unwrap() = None;
        }
        if let Some(p) = open {
            self.open(p);
        }
        true
    }

    fn unlocks(&self, ui: &mut egui::Ui, images: &Images, prefix: &str, u: &soldier::Unlocks) {
        let progress = |ui: &mut egui::Ui, label: &str, taken: f64, total: f64| {
            ui.label(RichText::new(label).strong());
            bar(ui, if total > 0.0 { taken / total * 100.0 } else { 0.0 }, 150.0);
            ui.label(RichText::new(format!("{} / {} unlocked", num(taken), num(total))).size(11.0).color(DIM));
        };
        if !u.kits.is_empty() {
            card(ui, |ui| {
                ui.set_width(ui.available_width());
                heading(ui, "CLASS UNLOCKS");
                let mut list: Vec<(String, f64, f64)> = u.kits.clone();
                list.push(("specializations".into(), u.specs.0, u.specs.1));
                tiles(ui, &list, 200.0, |ui, (k, t, n)| {
                    ui.horizontal(|ui| {
                        if KITS.iter().any(|x| x.2 == k) {
                            pic(ui, images, Some(soldier::portrait(prefix, k, "s")), egui::vec2(36.0, 48.0));
                        }
                        ui.vertical(|ui| {
                            let mut name = k.clone();
                            name[..1].make_ascii_uppercase();
                            progress(ui, &name, *t, *n);
                        });
                    });
                });
            });
            ui.add_space(8.0);
        }
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            heading(ui, &format!("UPCOMING UNLOCKS ({})", u.upcoming.len()));
            if u.upcoming.is_empty() {
                ui.label(RichText::new("No upcoming unlocks.").color(DIM));
            }
            for x in &u.upcoming {
                ui.horizontal(|ui| {
                    ui.set_min_height(56.0);
                    pic(ui, images, soldier::item_image(prefix, if x.image.is_empty() { &x.parent_image } else { &x.image }, "90x54"), egui::vec2(90.0, 54.0));
                    ui.vertical(|ui| {
                        let kind = match x.kind.as_str() {
                            "weaponAddonUnlock" => "WEAPON ATTACHMENT",
                            "weaponUnlock" | "campaignWeaponUnlock" => "WEAPON",
                            "vehicleAddonUnlock" => "VEHICLE UPGRADE",
                            "soldierSpecializationUnlock" => "SPECIALIZATION",
                            "appearanceUnlock" => "CAMO",
                            "dogTagUnlock" => "DOG TAG",
                            "battlepackUnlock" => "BATTLEPACK",
                            "kitItemUnlock" => "GADGET",
                            _ => "UNLOCK",
                        };
                        let kit = KITS.iter().find(|k| k.0 == x.kit).map(|k| format!(" · {}", k.1)).unwrap_or_default();
                        ui.label(RichText::new(format!("{kind}{kit}")).size(10.0).color(DIM));
                        ui.label(RichText::new(self.tr(&x.name_sid, &x.name_sid)).strong());
                        let parent = if x.parent_sid.is_empty() { String::new() } else { format!(" · {}", self.tr(&x.parent_sid, "")) };
                        let how = match x.by.as_str() {
                            "weapon" => format!("{} / {} kills{parent}", num(x.actual), num(x.needed)),
                            "rank" => format!("Rank {} / {}", num(x.actual), num(x.needed)),
                            "bucket" => format!("{} / {} points{parent}", num(x.actual), num(x.needed)),
                            "award" => "Unlocked by an assignment".into(),
                            "license" => "Expansion / Premium".into(),
                            _ if x.needed > 0.0 => format!("{} / {}", num(x.actual), num(x.needed)),
                            _ => String::new(),
                        };
                        ui.label(RichText::new(how).size(11.0).color(DIM));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("{:.0} %", x.completion)).strong());
                        bar(ui, x.completion, 160.0);
                    });
                });
            }
        });
        ui.add_space(8.0);
        if !u.vehicles.is_empty() {
            card(ui, |ui| {
                ui.set_width(ui.available_width());
                heading(ui, "VEHICLE UNLOCKS");
                tiles(ui, &u.vehicles, 200.0, |ui, (cat, t, n)| progress(ui, cat, *t, *n));
            });
        }
    }
}


const ACC_SLOTS: &[(&str, &str)] = &[("0", "Optic"), ("1", "Underslung rail"), ("2", "Barrel / side rail"), ("3", "Camo")];
const VEHICLE_SLOTS: &[(&str, &str)] = &[
    ("active", "Active"),
    ("passive", "Passive"),
    ("stance", "Weapon"),
    ("pilot active", "Pilot: active"),
    ("pilot passive", "Pilot: passive"),
    ("pilot stance", "Pilot: weapon"),
    ("gunner active", "Gunner: active"),
    ("gunner passive", "Gunner: passive"),
    ("gunner stance", "Gunner: weapon"),
];
const SOLDIER_SLOT: &[(&str, &str)] = &[("primary", "ID_M_SOLDIER_PRIMARY"), ("secondary", "ID_M_SOLDIER_SECONDARY"), ("gadget1", "ID_M_SOLDIER_GADGET1"), ("gadget2", "ID_M_SOLDIER_GADGET2")];
const KIT_BUCKETS: &[(&str, &str)] = &[("sc_assault", "1"), ("sc_engineer", "2"), ("sc_support", "32"), ("sc_recon", "8")];

#[derive(Clone, Default)]
struct Opt {
    key: String,
    name: String,
    name_sid: String,
    desc_sid: String,
    image: String,
    open: bool,
    reason: String,
}

/// Everything the lock rules look at.
struct Unlocks<'a> {
    weapons: &'a [Weapon],
    awards: &'a Awards,
    trees: &'a [Tree],
    overview: &'a Overview,
    loadout: &'a Loadout,
}

impl Unlocks<'_> {
    fn kills(&self, guid: &str) -> f64 {
        self.weapons.iter().find(|w| w.guid == guid).map(|w| w.kills).unwrap_or(0.0)
    }

    fn assignment_done(&self, code: &str) -> Option<bool> {
        for t in self.trees {
            if let Some(m) = t.missions.iter().find(|m| m.code == code) {
                return Some(m.completion >= 100.0);
            }
        }
        self.awards.ribbons.iter().chain(&self.awards.medals).find(|a| a.code == code).map(|a| a.times > 0.0)
    }

    fn mission_name(&self, code: &str) -> Option<String> {
        self.trees.iter().flat_map(|t| &t.missions).find(|m| m.code == code).map(|m| m.name_sid.clone())
    }

    /// One unlock rule: Some(true/false), or None when it can't be told.
    fn met(&self, r: &gear::Req, kills: f64) -> Option<bool> {
        let s = &self.overview.stats;
        match r.kind.as_str() {
            "weapon" => Some(r.needed <= 0.0 || kills >= r.needed),
            "license" => Some(gear::license_pack(&r.license).is_some_and(|p| self.loadout.expansions.contains(&p))),
            "award" => self.assignment_done(r.code.trim_end_matches("_00")),
            "rank" => Some(f(&s["rank"]) >= r.needed),
            "bucket" => {
                if let Some((_, kit)) = KIT_BUCKETS.iter().find(|b| b.0 == r.code) {
                    Some(f(&s["kitScores"][kit]) >= r.needed)
                } else if !s[&r.code].is_null() {
                    Some(f(&s[&r.code]) >= r.needed)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn equipped(&self, guid: &str) -> bool {
        self.loadout.kits.values().any(|k| k.as_object().is_some_and(|o| o.values().any(|v| v.as_str() == Some(guid))))
    }

    /// (unlocked, why it is locked)
    fn item_state(&self, it: &gear::Item) -> (bool, String) {
        let stat = self.weapons.iter().find(|w| w.guid == it.guid);
        if it.started_with || it.completion >= 100.0 || self.equipped(&it.guid) || stat.is_some_and(|w| w.kills > 0.0 || w.time > 0.0) {
            return (true, String::new());
        }
        if it.reqs.is_empty() {
            return (true, String::new());
        }
        if it.reqs.iter().any(|r| self.met(r, 0.0) == Some(true)) {
            return (true, String::new());
        }
        (false, self.reason(&it.reqs, 0.0))
    }

    fn accessory_state(&self, a: &gear::Accessory, weapon: &str, kills: f64) -> (bool, String) {
        if a.id.starts_with("ID_P_ANAME_NO") || a.id == "ID_P_ANAME_DEFAULTCAMO" || a.completion >= 100.0 || a.reqs.is_empty() {
            return (true, String::new());
        }
        let equipped = self.loadout.accessories.get(weapon).and_then(Value::as_object).is_some_and(|o| o.values().any(|v| v.as_str() == Some(a.id.as_str())));
        if equipped || a.reqs.iter().any(|r| self.met(r, kills) == Some(true)) {
            return (true, String::new());
        }
        (false, self.reason(&a.reqs, kills))
    }

    fn reason(&self, reqs: &[gear::Req], kills: f64) -> String {
        let s = &self.overview.stats;
        let mut out = vec![];
        for r in reqs {
            out.push(match r.kind.as_str() {
                "weapon" if r.needed > 0.0 => format!("{} / {} kills with this weapon", num(kills.min(r.needed)), num(r.needed)),
                "license" => "Requires expansion / Premium".into(),
                "award" => format!("Complete the assignment {}", self.mission_name(r.code.trim_end_matches("_00")).unwrap_or_else(|| r.code.clone())),
                "rank" => format!("Reach rank {}", num(r.needed)),
                "bucket" => match KIT_BUCKETS.iter().find(|b| b.0 == r.code) {
                    Some((_, kit)) => format!("{} / {} class points", num(f(&s["kitScores"][kit]).min(r.needed)), num(r.needed)),
                    None => format!("{} points ({})", num(r.needed), r.code),
                },
                _ => continue,
            });
        }
        if out.is_empty() { "Locked".into() } else { out.join("\nor ") }
    }

    fn options(&self, slot: &str, kit: &str) -> Vec<Opt> {
        let lo = self.loadout;
        let mut out: Vec<(Opt, String)> = vec![];
        let mk = |it: &gear::Item, open: bool, reason: String| Opt { key: it.guid.clone(), name: it.name.clone(), name_sid: it.name_sid.clone(), desc_sid: it.desc_sid.clone(), image: it.image.clone(), open, reason };
        if slot == "specialization" {
            return lo.specs.iter().map(|x| mk(x, true, String::new())).collect();
        }
        let want = SOLDIER_SLOT.iter().find(|x| x.0 == slot).map(|x| x.1).unwrap_or("");
        for w in lo.weapons.iter().filter(|w| w.slot == want && (w.kit == kit || w.kit == "64" || slot == "secondary")) {
            let (open, why) = self.item_state(w);
            out.push((mk(w, open, why), w.guid.clone()));
        }
        if slot.starts_with("gadget") {
            for g in lo.kititems.get(kit).into_iter().flatten().filter(|g| g.slot.is_empty() || g.slot == want) {
                let (open, why) = self.item_state(g);
                out.push((mk(g, open, why), g.guid.clone()));
            }
        }
        let mut seen = std::collections::HashSet::new();
        let mut list: Vec<Opt> = out.into_iter().filter(|(_, g)| seen.insert(g.clone())).map(|(o, _)| o).collect();
        list.sort_by(|a, b| b.open.cmp(&a.open).then(a.name.cmp(&b.name)));
        list
    }

    fn find(&self, key: &str) -> Option<Opt> {
        let lo = self.loadout;
        let it = lo.weapons.iter().chain(lo.kititems.values().flatten()).chain(&lo.specs).find(|x| x.guid == key)?;
        Some(Opt { key: it.guid.clone(), name: it.name.clone(), name_sid: it.name_sid.clone(), image: it.image.clone(), open: true, ..Default::default() })
    }
}

/// Grid of choices; returns the key picked (only unlocked ones can be).
fn option_grid(ui: &mut egui::Ui, images: &Images, prefix: &str, options: &[Opt], current: &str, tr: &dyn Fn(&str, &str) -> String) -> Option<String> {
    let mut picked = None;
    egui::Frame::new().fill(Color32::from_rgb(0x0f, 0x15, 0x1c)).corner_radius(4.0).inner_margin(8.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if options.is_empty() {
            ui.label(RichText::new("Nothing to choose here.").color(DIM));
        }
        let rs = tiles(ui, options, 112.0, |ui, o| {
            ui.set_opacity(if o.open { 1.0 } else { 0.4 });
            pic(ui, images, soldier::item_image(prefix, &o.image, "90x54"), egui::vec2(90.0, 54.0));
            let name = tr(&o.name_sid, &o.name);
            ui.label(RichText::new(if o.open { name } else { format!("🔒 {name}") }).size(11.0).color(if o.key == current { ACCENT } else { Color32::WHITE }));
        });
        for (r, o) in rs.into_iter().zip(options) {
            let r = r.interact(egui::Sense::click());
            let tip = [tr(&o.name_sid, &o.name), tr(&o.desc_sid, ""), if o.open { String::new() } else { o.reason.clone() }];
            let r = r.on_hover_text(tip.into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n"));
            if r.clicked() && o.open {
                picked = Some(o.key.clone());
            }
        }
    });
    picked
}


#[derive(Clone, Copy, PartialEq, Debug)]
enum Col {
    Name,
    Kills,
    Headshots,
    Accuracy,
    Time,
    Unlocks,
    Stars,
    Destroyed,
}

#[derive(Clone, Debug, PartialEq)]
enum ItemPage {
    Weapon(String),
    Vehicle(String),
}

fn sort_header(ui: &mut egui::Ui, label: &str, col: Option<Col>, current: (Col, bool), out: &mut Option<Col>) {
    let arrow = match col {
        Some(c) if c == current.0 => if current.1 { " ▲" } else { " ▼" },
        _ => "",
    };
    let text = RichText::new(format!("{label}{arrow}")).size(11.0).color(if arrow.is_empty() { DIM } else { ACCENT });
    match col {
        Some(c) => {
            if ui.add(egui::Button::new(text).frame(false)).on_hover_text("Sort").clicked() {
                *out = Some(c);
            }
        }
        None => {
            ui.label(text);
        }
    }
}

/// (unlocked?, progress %, text) of a weapon attachment; most need kills with the weapon.
fn attachment_state(a: &soldier::Attachment, kills: f64) -> (Option<bool>, Option<f64>, String) {
    if a.id.starts_with("ID_P_ANAME_NO") || a.id == "ID_P_ANAME_DEFAULTCAMO" {
        return (Some(true), None, "Default".into());
    }
    if a.completion >= 100.0 {
        return (Some(true), None, "Unlocked".into());
    }
    match a.kind.as_str() {
        "weapon" if a.needed > 0.0 => {
            let done = kills >= a.needed;
            (Some(done), Some(kills / a.needed * 100.0), format!("{} / {} kills", num(kills.min(a.needed)), num(a.needed)))
        }
        "license" => (None, None, "Expansion / Premium".into()),
        "award" => (None, None, "Unlocked by an assignment".into()),
        "" => (Some(true), None, "Unlocked by default".into()),
        _ if a.needed > 0.0 => (None, None, format!("{} points", num(a.needed))),
        _ => (None, None, String::new()),
    }
}

/// Short text of an unlock's progress ("Score" on Battlelog means class score).
fn prog_text(u: &soldier::Prog) -> String {
    if u.done {
        return "Unlocked".into();
    }
    match u.kind.as_str() {
        "license" => "Expansion / Premium".into(),
        "award" => "Unlocked by an assignment".into(),
        "rank" => format!("Rank {} / {}", num(u.actual), num(u.needed)),
        "weapon" => format!("{} / {} kills", num(u.actual), num(u.needed)),
        _ if u.needed > 0.0 => format!("{} / {} points", num(u.actual), num(u.needed)),
        _ => format!("{:.0} %", u.completion),
    }
}
