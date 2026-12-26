//! The native window: session bar, server list, details and joining.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::{Color32, RichText};
use egui_extras::{Column, TableBuilder};

use std::collections::{BTreeMap, BTreeSet};

use crate::api::{self, Server};
use crate::data;
use crate::filters::{self, Filters};
use crate::friends::{self, Friend, Friends, Group};
use crate::images::Images;
use crate::join::{self, Progress};
use crate::session::{self, Session};

const ACCENT: Color32 = Color32::from_rgb(0xf0, 0xa0, 0x30);
const GOOD: Color32 = Color32::from_rgb(0x58, 0xc0, 0x70);
const BAD: Color32 = Color32::from_rgb(0xe0, 0x60, 0x50);
const DIM: Color32 = Color32::from_rgb(0x84, 0x96, 0xa6);

#[derive(Clone, PartialEq)]
enum Auth {
    Checking,
    SignedIn(Box<Session>),
    SignedOut(String),
    SigningIn(String),
}

#[derive(Default)]
struct Shared {
    servers: Vec<Server>,
    real: HashMap<String, u32>,
    loading: bool,
    error: String,
    prefix: String,
    status: Option<(String, Color32)>,
    /// A join is running (reserving, queued, launching, or the game is running).
    joining: bool,
    queued: bool,
    in_game: Option<String>,
    cancel: join::Cancel,
    /// Bumped by every join; a superseded join's thread no longer touches the status.
    join_gen: u64,
}

impl PartialEq for Session {
    fn eq(&self, other: &Self) -> bool {
        self.cookie == other.cookie
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Servers,
    Friends,
    Soldier,
    Coop,
    Private,
    Settings,
}

#[derive(Default)]
struct FriendsState {
    data: Option<Friends>,
    loading: bool,
    error: String,
    /// user ids with an accept/decline in flight
    busy: BTreeSet<String>,
    loaded_at: Option<std::time::Instant>,
}

/// Live scoreboards of BF3 servers from bflist.io (Battlelog has none for BF3), by guid.
#[derive(Default)]
struct Live {
    at: Option<std::time::Instant>,
    loading: bool,
    servers: HashMap<String, serde_json::Value>,
}

#[derive(Clone, Copy, PartialEq)]
enum SortKey {
    Name,
    Map,
    Country,
    Players,
    Ping,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    All,
    Favourites,
    History,
    /// Venice Unleashed community servers (vu_list.rs).
    Vu,
}

pub struct App {
    shared: Arc<Mutex<Shared>>,
    auth: Arc<Mutex<Auth>>,
    images: Images,
    selected: Option<String>,
    /// The server list as shown (guid, password), for the controller's D-pad.
    visible: Vec<(String, bool)>,
    /// Scroll the server table to this row next frame.
    scroll_row: Option<usize>,
    search: String,
    password: String,
    tab: Tab,
    filters: Filters,
    regions: Arc<Mutex<BTreeMap<u32, Vec<String>>>>,
    /// Favourite server guids (for the star), loaded after signing in.
    favs: Arc<Mutex<BTreeSet<String>>>,
    signed_in_before: bool,
    section: Section,
    friends: Arc<Mutex<FriendsState>>,
    soldier: crate::soldier_page::Page,
    settings: crate::settings_page::Page,
    private: crate::private_page::Page,
    vu: crate::vu_list::List,
    coop: Arc<Mutex<Option<join::CoopInfo>>>,
    coop_requested: bool,
    coop_diff: String,
    /// Friend waiting for "Remove friend" confirmation: (user id, name)
    confirm_remove: Option<(String, String)>,
    /// (column, ascending)
    sort: (SortKey, bool),
    pings: Arc<Mutex<HashMap<String, Option<u32>>>>,
    ping_asked: Arc<Mutex<std::collections::HashSet<String>>>,
    /// server guid → details (None while loading)
    details: Arc<Mutex<HashMap<String, Option<Result<api::Detail, String>>>>>,
    live: Arc<Mutex<Live>>,
    /// The whole map rotation in the details (otherwise the current map and the next two).
    rotation_all: bool,
    /// Players online (bflist.io): [BF3, VU] as (players, servers, coverage).
    online: Arc<Mutex<[Option<(u64, u64, f64)>; 2]>>,
}

impl App {
    pub fn new(ctx: &egui::Context) -> Self {
        setup_style(ctx);
        crate::vu::set_context(ctx);
        crate::update::check_async(ctx);
        if crate::settings_page::start_clients() {
            std::thread::spawn(|| crate::tools::start_clients(crate::settings_page::custom_dir()));
        }
        let app = App {
            shared: Arc::default(),
            auth: Arc::new(Mutex::new(Auth::Checking)),
            images: Images::new(ctx.clone()),
            selected: None,
            visible: Vec::new(),
            scroll_row: None,
            search: String::new(),
            password: String::new(),
            tab: Tab::All,
            filters: Filters::load(),
            regions: Arc::default(),
            favs: Arc::default(),
            signed_in_before: false,
            section: Section::Servers,
            friends: Arc::default(),
            soldier: crate::soldier_page::Page::new(),
            settings: crate::settings_page::Page::new(),
            private: crate::private_page::Page::new(),
            vu: crate::vu_list::List::new(),
            coop: Arc::default(),
            coop_requested: false,
            coop_diff: "NORMAL".into(),
            confirm_remove: None,
            sort: (SortKey::Players, false),
            pings: Arc::default(),
            ping_asked: Arc::default(),
            details: Arc::default(),
            live: Arc::default(),
            rotation_all: false,
            online: Arc::default(),
        };
        {
            // Players online, every two minutes.
            let (online, ctx) = (app.online.clone(), ctx.clone());
            std::thread::spawn(move || loop {
                let got = [api::bflist_livestats("bf3"), api::bflist_livestats("vu")];
                {
                    let mut o = online.lock().unwrap();
                    for (slot, g) in o.iter_mut().zip(got) {
                        if g.is_some() {
                            *slot = g;
                        }
                    }
                }
                ctx.request_repaint();
                std::thread::sleep(std::time::Duration::from_secs(120));
            });
        }
        {
            let (regions, ctx) = (app.regions.clone(), ctx.clone());
            std::thread::spawn(move || {
                let r = api::regions(&session::http());
                *regions.lock().unwrap() = r;
                ctx.request_repaint();
            });
        }
        app.refresh(ctx);
        app.check_session(ctx, true);
        app
    }

    /// Refreshes the live scoreboards when they are older than 30 s (while a server is shown).
    fn load_live(&self, ctx: &egui::Context) {
        {
            let mut l = self.live.lock().unwrap();
            if l.loading || l.at.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(30)) {
                return;
            }
            l.loading = true;
        }
        let (live, ctx) = (self.live.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = api::bflist_servers("bf3");
            {
                let mut l = live.lock().unwrap();
                l.loading = false;
                l.at = Some(std::time::Instant::now());
                if let Ok(list) = r {
                    l.servers = list.into_iter().filter_map(|s| Some((s["guid"].as_str()?.to_lowercase(), s))).collect();
                }
            }
            ctx.request_repaint();
            // Once more after the data goes stale, so an open panel stays current.
            ctx.request_repaint_after(std::time::Duration::from_secs(31));
        });
    }

    fn cookie(&self) -> Option<String> {
        match &*self.auth.lock().unwrap() {
            Auth::SignedIn(s) => Some(s.cookie.clone()),
            _ => None,
        }
    }

    fn refresh(&self, ctx: &egui::Context) {
        if self.tab == Tab::Vu {
            self.vu.reload(ctx);
            return;
        }
        let (shared, live, ctx) = (self.shared.clone(), self.live.clone(), ctx.clone());
        let (tab, query, cookie) = (self.tab, self.filters.query(), self.cookie());
        shared.lock().unwrap().loading = true;
        std::thread::spawn(move || {
            // bflist.io in parallel: real player counts in one request (and the details' live
            // scoreboards), instead of one Battlelog request per server.
            let bflist = {
                let fresh = live.lock().unwrap().at.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(30));
                (!fresh).then(|| std::thread::spawn(|| api::bflist_servers("bf3")))
            };
            let http = session::http();
            if shared.lock().unwrap().prefix.is_empty() {
                let p = api::static_prefix(&http);
                shared.lock().unwrap().prefix = p;
            }
            let result = match (tab, cookie) {
                (Tab::All, _) => api::servers(&http, &query),
                (Tab::Favourites, Some(c)) => api::session_servers(&http, &c, "favourites"),
                (Tab::History, Some(c)) => api::session_servers(&http, &c, "history"),
                _ => Err("Sign in to see your favourites and history".into()),
            };
            {
                let mut s = shared.lock().unwrap();
                s.loading = false;
                match result {
                    Ok(list) => {
                        s.servers = list;
                        s.error.clear();
                    }
                    Err(e) => s.error = e,
                }
            }
            ctx.request_repaint();
            if let Some(h) = bflist {
                if let Ok(Ok(list)) = h.join() {
                    let mut l = live.lock().unwrap();
                    l.at = Some(std::time::Instant::now());
                    l.servers = list.into_iter().filter_map(|s| Some((s["guid"].as_str()?.to_lowercase(), s))).collect();
                }
            }
            // Real player counts (some servers inflate theirs): the names bflist sees on the
            // server; Battlelog's own roster, a few at a time, for servers bflist doesn't see.
            let guids: Vec<String> = {
                let l = live.lock().unwrap();
                let mut s = shared.lock().unwrap();
                let mut rest = vec![];
                for srv in s.servers.clone() {
                    match l.servers.get(&srv.guid.to_lowercase()) {
                        Some(v) => {
                            let n = v["players"].as_array().map(|a| a.len() as u32).filter(|n| *n > 0).or_else(|| v["numPlayers"].as_u64().map(|n| n as u32)).unwrap_or(0);
                            s.real.insert(srv.guid.clone(), n);
                        }
                        None if srv.players > 0 => rest.push(srv.guid.clone()),
                        None => {}
                    }
                }
                rest
            };
            ctx.request_repaint();
            for chunk in guids.chunks(6) {
                let handles: Vec<_> = chunk
                    .iter()
                    .cloned()
                    .map(|g| {
                        let http = http.clone();
                        std::thread::spawn(move || (api::real_players(&http, &g), g))
                    })
                    .collect();
                for h in handles {
                    if let Ok((Some(n), g)) = h.join() {
                        shared.lock().unwrap().real.insert(g, n);
                    }
                }
                ctx.request_repaint();
            }
        });
    }

    /// Validates the stored cookies; with `silent_login`, tries EA's remembered sign-in.
    fn check_session(&self, ctx: &egui::Context, silent_login: bool) {
        let (auth, ctx) = (self.auth.clone(), ctx.clone());
        *auth.lock().unwrap() = Auth::Checking;
        std::thread::spawn(move || {
            let http = session::http();
            let mut result = session::load_cookies()
                .ok_or_else(|| "Not signed in".to_string())
                .and_then(|c| session::check(&http, &c));
            if result.is_err() && silent_login && run_login(true, &|_| {}).is_ok() {
                result = session::load_cookies()
                    .ok_or_else(|| "Not signed in".to_string())
                    .and_then(|c| session::check(&http, &c));
            }
            *auth.lock().unwrap() = match result {
                Ok(s) => Auth::SignedIn(Box::new(s)),
                Err(e) => Auth::SignedOut(e),
            };
            ctx.request_repaint();
        });
    }

    fn sign_in(&self, ctx: &egui::Context) {
        let (auth, ctx2) = (self.auth.clone(), ctx.clone());
        *auth.lock().unwrap() = Auth::SigningIn("Preparing sign-in…".into());
        let me = self.auth.clone();
        let ctx3 = ctx.clone();
        std::thread::spawn(move || {
            let progress = |message: &str| {
                *me.lock().unwrap() = Auth::SigningIn(message.into());
                ctx2.request_repaint();
            };
            let result = run_login(false, &progress);
            ctx2.request_repaint();
            if let Err(error) = result {
                *me.lock().unwrap() = Auth::SignedOut(error);
                ctx3.request_repaint();
                return;
            }
            let http = session::http();
            *auth.lock().unwrap() = match session::load_cookies()
                .ok_or_else(|| "Not signed in".to_string())
                .and_then(|c| session::check(&http, &c))
            {
                Ok(s) => Auth::SignedIn(Box::new(s)),
                Err(e) => Auth::SignedOut(e),
            };
            ctx3.request_repaint();
        });
    }

    fn load_favs(&self, ctx: &egui::Context) {
        let Some(cookie) = self.cookie() else { return };
        let (favs, ctx) = (self.favs.clone(), ctx.clone());
        std::thread::spawn(move || {
            if let Ok(list) = api::session_servers(&session::http(), &cookie, "favourites") {
                *favs.lock().unwrap() = list.into_iter().map(|s| s.guid).collect();
                ctx.request_repaint();
            }
        });
    }

    fn toggle_fav(&self, ctx: &egui::Context, guid: String) {
        let Auth::SignedIn(s) = self.auth.lock().unwrap().clone() else {
            return;
        };
        let (favs, shared, ctx) = (self.favs.clone(), self.shared.clone(), ctx.clone());
        std::thread::spawn(move || {
            let ok = session::http()
                .post(format!(
                    "{}/bf3/gameserverbookmark/toggleFavourite/",
                    session::BASE
                ))
                .header("Cookie", &s.cookie)
                .header("X-Requested-With", "XMLHttpRequest")
                .form(&[
                    ("guid", guid.as_str()),
                    ("post-check-sum", s.checksum.as_str()),
                ])
                .send()
                .map(|r| r.status().is_success())
                .unwrap_or(false);
            if ok {
                let mut f = favs.lock().unwrap();
                let added = if f.contains(&guid) {
                    f.remove(&guid);
                    false
                } else {
                    f.insert(guid);
                    true
                };
                shared.lock().unwrap().status = Some((
                    if added {
                        "Added to favourites"
                    } else {
                        "Removed from favourites"
                    }
                    .into(),
                    GOOD,
                ));
            } else {
                shared.lock().unwrap().status =
                    Some(("Couldn't update the favourite, try again".into(), BAD));
            }
            ctx.request_repaint();
        });
    }

    fn load_friends(&self, ctx: &egui::Context) {
        let Auth::SignedIn(s) = self.auth.lock().unwrap().clone() else {
            return;
        };
        let (state, ctx) = (self.friends.clone(), ctx.clone());
        {
            let mut st = state.lock().unwrap();
            if st.loading {
                return;
            }
            st.loading = true;
        }
        std::thread::spawn(move || {
            let r = friends::load(&session::http(), &s);
            let mut st = state.lock().unwrap();
            st.loading = false;
            st.loaded_at = Some(std::time::Instant::now());
            match r {
                Ok(d) => {
                    st.data = Some(d);
                    st.error.clear();
                }
                Err(e) => st.error = e,
            }
            ctx.request_repaint();
        });
    }

    /// verb: acceptFriendship / declineFriendship / removeFriend
    fn friend_action(&self, ctx: &egui::Context, user_id: String, verb: &'static str) {
        let Auth::SignedIn(s) = self.auth.lock().unwrap().clone() else {
            return;
        };
        let (state, shared, ctx) = (self.friends.clone(), self.shared.clone(), ctx.clone());
        state.lock().unwrap().busy.insert(user_id.clone());
        std::thread::spawn(move || {
            let r = friends::act(&session::http(), &s, verb, &user_id);
            let mut st = state.lock().unwrap();
            st.busy.remove(&user_id);
            match r {
                Ok(()) => {
                    if let Some(d) = st.data.as_mut() {
                        d.requests.retain(|f| f.user_id != user_id);
                        if verb == "removeFriend" {
                            d.friends.retain(|f| f.user_id != user_id);
                        }
                    }
                    st.loaded_at = None; // reload to show the new friend
                    shared.lock().unwrap().status = Some((
                        match verb {
                            "acceptFriendship" => "Friend request accepted",
                            "declineFriendship" => "Friend request declined",
                            _ => "Removed from friends",
                        }
                        .into(),
                        GOOD,
                    ));
                }
                Err(e) => {
                    shared.lock().unwrap().status =
                        Some((format!("Couldn't do that: {e}"), BAD))
                }
            }
            drop(st);
            ctx.request_repaint();
        });
    }

    fn join(&self, ctx: &egui::Context, guid: String, password: Option<String>) {
        self.join_with(ctx, guid, password, None);
    }

    /// `friend`: (friend's personaId, server name) to join into the friend's squad.
    fn join_with(
        &self,
        ctx: &egui::Context,
        guid: String,
        password: Option<String>,
        friend: Option<(String, String)>,
    ) {
        let Auth::SignedIn(s) = self.auth.lock().unwrap().clone() else {
            self.shared.lock().unwrap().status = Some(("Sign in to join servers".into(), BAD));
            return;
        };
        let (shared, ctx) = (self.shared.clone(), ctx.clone());
        let cancel = join::Cancel::default();
        let (friend_persona, friend_server) = friend.unzip();
        let name = friend_server
            .filter(|n| !n.is_empty())
            .or_else(|| {
                shared
                    .lock()
                    .unwrap()
                    .servers
                    .iter()
                    .find(|x| x.guid == guid)
                    .map(|x| x.name.clone())
            })
            .unwrap_or_else(|| "the server".into());
        let gen = {
            let mut st = shared.lock().unwrap();
            // Joining another server while playing: stop following the old game (the new
            // join closes it, like Battlelog).
            st.cancel.cancel();
            st.join_gen += 1;
            st.joining = true;
            st.queued = false;
            st.in_game = None;
            st.cancel = cancel.clone();
            st.join_gen
        };
        std::thread::spawn(move || {
            let http = session::http();
            // hudfix keeps the game from starting on PunkBuster servers: set it aside first
            // (unless turned off in Settings).
            match crate::tools::hudfix_for_server(&http, &guid, &crate::settings_page::custom_dir(), crate::settings_page::hudfix_pb_off()) {
                Ok(Some(note)) => shared.lock().unwrap().status = Some((note, Color32::WHITE)),
                Ok(None) => {}
                Err(e) => shared.lock().unwrap().status = Some((e, BAD)),
            }
            join::join(
                &http,
                &s,
                &guid,
                password.as_deref(),
                friend_persona.as_deref(),
                cancel,
                progress(shared.clone(), ctx.clone(), name, gen),
            );
            let mut st = shared.lock().unwrap();
            if st.join_gen == gen {
                st.joining = false;
                st.queued = false;
            }
            ctx.request_repaint();
        });
    }

    /// The campaign offline (no Battlelog, no sign-in), with the same status bar as a join.
    fn start_offline_campaign(&self, ctx: &egui::Context) {
        let (shared, ctx) = (self.shared.clone(), ctx.clone());
        let gen = {
            let mut st = shared.lock().unwrap();
            st.cancel.cancel();
            st.join_gen += 1;
            st.joining = true;
            st.queued = false;
            st.in_game = None;
            st.join_gen
        };
        std::thread::spawn(move || {
            join::start_offline_campaign(progress(shared.clone(), ctx.clone(), "the campaign".into(), gen));
            let mut st = shared.lock().unwrap();
            if st.join_gen == gen {
                st.joining = false;
            }
            ctx.request_repaint();
        });
    }

    /// A public co-op match, with the same status bar as a server join.
    fn start_solo(&self, ctx: &egui::Context, mode: join::Solo) {
        let Auth::SignedIn(s) = self.auth.lock().unwrap().clone() else {
            self.shared.lock().unwrap().status = Some(("Sign in to play".into(), BAD));
            return;
        };
        let (shared, ctx) = (self.shared.clone(), ctx.clone());
        let name = match &mode {
            join::Solo::Coop { level, .. } => join::COOP_MISSIONS.iter().find(|m| m.0 == level).map(|m| format!("co-op: {}", m.1)).unwrap_or_else(|| "co-op".into()),
        };
        let gen = {
            let mut st = shared.lock().unwrap();
            st.cancel.cancel();
            st.join_gen += 1;
            st.joining = true;
            st.queued = false;
            st.in_game = None;
            st.join_gen
        };
        std::thread::spawn(move || {
            let http = session::http();
            join::start_solo(&http, &s, mode, progress(shared.clone(), ctx.clone(), name, gen));
            let mut st = shared.lock().unwrap();
            if st.join_gen == gen {
                st.joining = false;
            }
            ctx.request_repaint();
        });
    }

    fn coop_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, signed_in: bool, joining: bool) {
        if signed_in && !self.coop_requested {
            self.coop_requested = true;
            if let Auth::SignedIn(s) = self.auth.lock().unwrap().clone() {
                let (slot, ctx) = (self.coop.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let info = join::coop_info(&session::http(), &s);
                    *slot.lock().unwrap() = Some(info);
                    ctx.request_repaint();
                });
            }
        }
        let info = self.coop.lock().unwrap().clone();
        let prefix = self.shared.lock().unwrap().prefix.clone();
        let mut start: Option<join::Solo> = None;
        egui::CentralPanel::default().show(ui, |ui| {
            if !signed_in {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| ui.label(RichText::new("Sign in to play co-op. The campaign needs no sign-in: use CAMPAIGN at the top.").color(DIM).size(15.0)));
                return;
            }
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(1100.0);
                let frame = || egui::Frame::new().fill(Color32::from_rgb(0x17, 0x20, 0x29)).corner_radius(6.0).inner_margin(14.0);
                frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new("CO-OP QUICK MATCH").strong().color(ACCENT));
                            ui.label("Matches you with a random player on one of your unlocked missions.");
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let b = egui::Button::new(RichText::new("Quick match").strong().color(Color32::BLACK)).fill(ACCENT);
                            if ui.add_enabled(!joining, b).clicked() {
                                start = Some(join::Solo::Coop { level: "any".into(), difficulty: self.coop_diff.clone() });
                            }
                            egui::ComboBox::from_id_salt("quick-diff")
                                .selected_text(join::DIFFICULTIES.iter().find(|d| d.0 == self.coop_diff).map(|d| d.1).unwrap_or("Normal"))
                                .show_ui(ui, |ui| {
                                    for (k, l) in join::DIFFICULTIES {
                                        ui.selectable_value(&mut self.coop_diff, k.to_string(), *l);
                                    }
                                });
                        });
                    });
                });
                ui.add_space(10.0);
                ui.label(RichText::new("MISSIONS").strong().color(ACCENT));
                ui.add_space(4.0);
                let per_row = ((ui.available_width().min(1100.0) + 8.0) / 346.0).floor().max(1.0) as usize;
                for row in join::COOP_MISSIONS.chunks(per_row) {
                    ui.horizontal_top(|ui| {
                        for (id, name, place) in row {
                            frame().show(ui, |ui| ui.vertical(|ui| {
                                ui.set_width(310.0);
                                let url = format!("{prefix}/public/coop/cards/652x310/{}.jpg", id.to_ascii_lowercase());
                                self.image(ui, &url, egui::vec2(310.0, 147.0));
                                ui.label(RichText::new(*name).strong().size(15.0));
                                ui.label(RichText::new(*place).color(DIM));
                                let unlocked = info.as_ref().and_then(|i| i.unlocked.get(*id)).cloned();
                                let done = info.as_ref().and_then(|i| i.completed.get(*id)).cloned().unwrap_or_default();
                                ui.horizontal(|ui| {
                                    for (k, l) in join::DIFFICULTIES {
                                        let ok = done.iter().any(|d| d == k);
                                        ui.label(RichText::new(if ok { format!("✔ {l}") } else { l.to_string() }).size(11.0).color(if ok { GOOD } else { DIM }))
                                            .on_hover_text(if ok { format!("Completed on {l}") } else { format!("Not completed on {l} yet") });
                                    }
                                });
                                let board = info.as_ref().and_then(|i| i.board.get(*id)).cloned().unwrap_or_default();
                                if !board.is_empty() {
                                    ui.add_space(4.0);
                                    ui.label(RichText::new("FRIENDS LEADERBOARD").size(10.0).color(DIM));
                                    egui::Grid::new(format!("board-{id}")).num_columns(3).spacing([10.0, 2.0]).show(ui, |ui| {
                                        for (i, (clan, who, score)) in board.iter().take(3).enumerate() {
                                            ui.label(RichText::new(format!("{}.", i + 1)).size(12.0).color(DIM));
                                            ui.label(RichText::new(if clan.is_empty() { who.clone() } else { format!("[{clan}] {who}") }).size(12.0));
                                            ui.label(RichText::new(crate::soldier::thousands(*score)).size(12.0).color(DIM));
                                            ui.end_row();
                                        }
                                    });
                                    ui.add_space(4.0);
                                }
                                match (&info, &unlocked) {
                                    (None, _) => {
                                        ui.spinner();
                                    }
                                    (Some(_), None) => {
                                        ui.label(RichText::new("Locked: finish the previous missions first.").size(11.0).color(DIM));
                                    }
                                    (Some(_), Some(diffs)) => {
                                        ui.horizontal(|ui| {
                                            for (k, l) in join::DIFFICULTIES.iter().filter(|d| diffs.iter().any(|x| x == d.0)) {
                                                if ui.add_enabled(!joining, egui::Button::new(*l)).on_hover_text(format!("Quick match on {name}, {l}")).clicked() {
                                                    start = Some(join::Solo::Coop { level: id.to_string(), difficulty: k.to_string() });
                                                }
                                            }
                                        });
                                    }
                                }
                            }));
                        }
                    });
                    ui.add_space(10.0);
                }
            });
        });
        if let Some(m) = start {
            self.start_solo(ctx, m);
        }
    }

    fn image(&self, ui: &mut egui::Ui, url: &str, size: egui::Vec2) {
        match self.images.get(url) {
            Some(uri) => {
                ui.add(
                    egui::Image::new(uri)
                        .fit_to_exact_size(size)
                        .corner_radius(3.0),
                );
            }
            None => {
                let (r, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                ui.painter().rect_filled(r, 3.0, Color32::from_gray(30));
            }
        }
    }
}

impl App {
    fn avatar(&self, ui: &mut egui::Ui, f: &Friend, size: f32) {
        let uri = friends::avatar_url(&f.gravatar).and_then(|u| self.images.get(&u));
        match uri {
            Some(uri) => {
                ui.add(
                    egui::Image::new(uri)
                        .fit_to_exact_size(egui::vec2(size, size))
                        .corner_radius(3.0),
                );
            }
            None => {
                let (r, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
                ui.painter().rect_filled(r, 3.0, Color32::from_gray(40));
                let first = f
                    .username
                    .chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_default();
                ui.painter().text(
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    first,
                    egui::FontId::proportional(size * 0.5),
                    DIM,
                );
            }
        }
    }

    fn friends_page(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        signed_in: bool,
        joining: bool,
    ) {
        // Load on first visit and refresh every 60 s while the page is open.
        let stale = self
            .friends
            .lock()
            .unwrap()
            .loaded_at
            .is_none_or(|t| t.elapsed().as_secs() >= 60);
        if signed_in && stale {
            self.load_friends(ctx);
        }
        if signed_in {
            ctx.request_repaint_after(std::time::Duration::from_secs(60));
        }
        let (data, loading, error, busy) = {
            let st = self.friends.lock().unwrap();
            (
                st.data.clone(),
                st.loading,
                st.error.clone(),
                st.busy.clone(),
            )
        };
        let q = self.search.to_lowercase();
        let mut join_req: Option<(String, String, String)> = None;
        let mut answer: Option<(String, bool)> = None;
        let mut open_user: Option<String> = None;
        let mut remove_ask: Option<(String, String)> = None;
        egui::CentralPanel::default().show(ui, |ui| {
            if !signed_in {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("Sign in to see your friends.")
                            .color(DIM)
                            .size(15.0),
                    );
                });
                return;
            }
            let Some(d) = data else {
                if !error.is_empty() {
                    ui.colored_label(BAD, &error);
                } else {
                    ui.centered_and_justified(|ui| ui.spinner());
                }
                return;
            };
            if !error.is_empty() {
                ui.colored_label(BAD, &error);
            }
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(760.0);
                    if !d.requests.is_empty() {
                        ui.label(
                            RichText::new(format!("FRIEND REQUESTS  ({})", d.requests.len()))
                                .color(ACCENT)
                                .size(12.0)
                                .strong(),
                        );
                        ui.add_space(2.0);
                        for f in &d.requests {
                            egui::Frame::new()
                                .fill(Color32::from_rgb(0x17, 0x20, 0x29))
                                .corner_radius(4.0)
                                .inner_margin(8.0)
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        self.avatar(ui, f, 36.0);
                                        ui.vertical(|ui| {
                                            ui.label(RichText::new(&f.username).strong());
                                            ui.label(RichText::new("Wants to be your friend").size(12.0).color(DIM));
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if busy.contains(&f.user_id) {
                                                    ui.spinner();
                                                } else {
                                                    if ui.button("Decline").clicked() {
                                                        answer = Some((f.user_id.clone(), false));
                                                    }
                                                    if ui
                                                        .button(RichText::new("Accept").color(GOOD))
                                                        .clicked()
                                                    {
                                                        answer = Some((f.user_id.clone(), true));
                                                    }
                                                }
                                            },
                                        );
                                    });
                                });
                        }
                        ui.add_space(12.0);
                    }
                    let list: Vec<&Friend> = d
                        .friends
                        .iter()
                        .filter(|f| q.is_empty() || f.username.to_lowercase().contains(&q))
                        .collect();
                    if d.friends.is_empty() {
                        ui.label(RichText::new("No friends on Battlelog yet.").color(DIM));
                    } else if list.is_empty() {
                        ui.label(RichText::new("No friend matches the search.").color(DIM));
                    }
                    for (g, title) in [
                        (Group::Playing, "PLAYING"),
                        (Group::Online, "ONLINE"),
                        (Group::Away, "AWAY"),
                        (Group::Offline, "OFFLINE"),
                    ] {
                        let members: Vec<&&Friend> = list.iter().filter(|f| f.group == g).collect();
                        if members.is_empty() {
                            continue;
                        }
                        let color = match g {
                            Group::Playing => ACCENT,
                            Group::Online => GOOD,
                            Group::Away => Color32::from_rgb(0xd0, 0xb0, 0x40),
                            Group::Offline => DIM,
                        };
                        ui.label(
                            RichText::new(format!("{title}  ({})", members.len()))
                                .color(color)
                                .size(12.0)
                                .strong(),
                        );
                        ui.add_space(2.0);
                        for f in members {
                            ui.horizontal(|ui| {
                                ui.set_min_height(40.0);
                                self.avatar(ui, f, 34.0);
                                ui.vertical(|ui| {
                                    let name = RichText::new(&f.username).strong().color(
                                        if g == Group::Offline {
                                            DIM
                                        } else {
                                            Color32::WHITE
                                        },
                                    );
                                    if ui
                                        .add(egui::Label::new(name).sense(egui::Sense::click()))
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text("Open soldier")
                                        .clicked()
                                    {
                                        open_user = Some(f.username.clone());
                                    }
                                    ui.label(
                                        RichText::new(&f.text)
                                            .size(12.0)
                                            .color(if g == Group::Playing { color } else { DIM }),
                                    );
                                });
                                {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if busy.contains(&f.user_id) {
                                                ui.spinner();
                                            } else if ui.button(RichText::new("✕").color(DIM)).on_hover_text(format!("Remove {} from friends", f.username)).clicked() {
                                                remove_ask = Some((f.user_id.clone(), f.username.clone()));
                                            }
                                            if ui.button("Profile").on_hover_text("Open this player's soldier").clicked() {
                                                open_user = Some(f.username.clone());
                                            }
                                            let Some(j) = &f.join else { return };
                                            let btn = egui::Button::new(
                                                RichText::new("Join")
                                                    .strong()
                                                    .color(Color32::BLACK),
                                            )
                                            .fill(ACCENT);
                                            if ui
                                                .add_enabled(!joining, btn)
                                                .on_hover_text(format!(
                                                    "Join {} on {}",
                                                    f.username, j.server
                                                ))
                                                .clicked()
                                            {
                                                join_req = Some((
                                                    j.guid.clone(),
                                                    j.friend_persona.clone(),
                                                    j.server.clone(),
                                                ));
                                            }
                                        },
                                    );
                                }
                            });
                        }
                        ui.add_space(10.0);
                    }
                    if loading {
                        ui.spinner();
                    }
                });
        });
        if let Some((guid, persona, server)) = join_req {
            self.join_with(ctx, guid, None, Some((persona, server)));
        }
        if let Some(name) = open_user {
            self.soldier.open_user(ctx, name, self.cookie());
            self.section = Section::Soldier;
        }
        if let Some((id, accept)) = answer {
            self.friend_action(ctx, id, if accept { "acceptFriendship" } else { "declineFriendship" });
        }
        if let Some(f) = remove_ask {
            self.confirm_remove = Some(f);
        }
        // "Remove friend" asks first (it can't be undone from here).
        if let Some((id, name)) = self.confirm_remove.clone() {
            let mut open = true;
            let mut decided: Option<bool> = None;
            egui::Window::new("Remove friend")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.label(format!("Remove {name} from your Battlelog friends?"));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Remove").color(BAD)).clicked() {
                            decided = Some(true);
                        }
                        if ui.button("Cancel").clicked() {
                            decided = Some(false);
                        }
                    });
                });
            if !open || decided.is_some() {
                self.confirm_remove = None;
            }
            if decided == Some(true) {
                self.friend_action(ctx, id, "removeFriend");
            }
        }
    }
}

/// Turns join / launch progress into the status bar.
fn progress(shared: Arc<Mutex<Shared>>, ctx: egui::Context, name: String, gen: u64) -> impl FnMut(Progress) {
    move |p| {
        let mut st = shared.lock().unwrap();
        if st.join_gen != gen {
            return; // a newer join owns the status bar
        }
        match p {
            Progress::Step(t) => st.status = Some((t, Color32::WHITE)),
            Progress::Warning(t) => st.status = Some((t, ACCENT)),
            Progress::Queue(n) => {
                st.queued = true;
                st.status = Some((if n > 0 { format!("Server is full · position {n} in the queue") } else { "Server is full · waiting in the queue…".into() }, ACCENT));
            }
            Progress::Launched => {
                st.queued = false;
                st.status = Some(("Game started through the EA app…".into(), GOOD));
            }
            Progress::State(t) => st.status = Some((t, Color32::WHITE)),
            Progress::InGame => {
                st.in_game = Some(name.clone());
                st.status = Some((format!("Playing {}", if name.starts_with("the ") || name.starts_with("co-op") { name.clone() } else { format!("on {name}") }), GOOD));
            }
            Progress::GameClosed => {
                st.in_game = None;
                st.status = Some(("Game closed.".into(), DIM));
            }
            Progress::Failed(e) => {
                st.queued = false;
                st.status = Some((e, BAD));
            }
        }
        ctx.request_repaint();
    }
}

/// Runs the sign-in window (this exe with --login) and waits for it. On Wine, an interactive
/// sign-in also installs WebView2 into the prefix on first use, so no setup script is needed.
fn run_login(silent: bool, progress: &dyn Fn(&str)) -> Result<(), String> {
    if !silent && crate::wine::active() {
        crate::login::ensure_runtime(progress)?;
    }
    let me = std::env::current_exe().map_err(|e| format!("Couldn't locate the sign-in executable: {e}"))?;
    let mut cmd = std::process::Command::new(me);
    cmd.arg("--login");
    if silent {
        cmd.arg("--silent");
    }
    let status = cmd.status().map_err(|e| format!("Couldn't start sign-in: {e}"))?;
    if status.success() { Ok(()) } else { Err(crate::login::failure_message(status.code())) }
}

fn setup_style(ctx: &egui::Context) {
    // Segoe UI covers the scripts server names use (Cyrillic, Greek, accents…).
    let mut fonts = egui::FontDefinitions::default();
    for (name, file) in [
        ("segoe", r"C:\Windows\Fonts\segoeui.ttf"),
        ("segoe-bold", r"C:\Windows\Fonts\segoeuib.ttf"),
        ("segoe-symbol", r"C:\Windows\Fonts\seguisym.ttf"),
    ] {
        if let Ok(bytes) = std::fs::read(file) {
            fonts
                .font_data
                .insert(name.into(), Arc::new(egui::FontData::from_owned(bytes)));
        }
    }
    if fonts.font_data.contains_key("segoe") {
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe".into());
    }
    // ★ and other symbols Segoe UI lacks.
    if fonts.font_data.contains_key("segoe-symbol") {
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .push("segoe-symbol".into());
    }
    ctx.set_fonts(fonts);
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::from_rgb(0x11, 0x18, 0x21);
    v.window_fill = Color32::from_rgb(0x11, 0x18, 0x21);
    v.extreme_bg_color = Color32::from_rgb(0x0b, 0x0f, 0x14);
    v.faint_bg_color = Color32::from_rgb(0x17, 0x20, 0x29);
    v.selection.bg_fill = Color32::from_rgb(0x4a, 0x36, 0x14);
    v.selection.stroke.color = ACCENT;
    v.hyperlink_color = ACCENT;
    ctx.set_visuals(v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        // Descriptions show at once, like the Tauri launcher's data-tip.
        s.interaction.tooltip_delay = 0.0;
        // Labels are not selectable text: clicks go to the row / tile under them.
        s.interaction.selectable_labels = false;
    });
}

/// The server list's tabs; `new_tab` is set when another one is clicked.
fn tab_row(ui: &mut egui::Ui, current: Tab, new_tab: &mut Option<Tab>) {
    for (t, label) in [(Tab::All, "All servers"), (Tab::Favourites, "Favourites"), (Tab::History, "History"), (Tab::Vu, "Venice Unleashed")] {
        if ui.selectable_label(current == t, RichText::new(label).strong()).clicked() && current != t {
            *new_tab = Some(t);
        }
    }
}

impl App {
    fn refresh_section(&mut self, ctx: &egui::Context) {
        match self.section {
            Section::Servers => self.refresh(ctx),
            Section::Friends => self.load_friends(ctx),
            Section::Soldier => self.soldier.reload(),
            Section::Settings => self.settings.reload(),
            Section::Coop => self.coop_requested = false,
            Section::Private => self.private.reload(),
        }
    }
}

impl crate::window::App for App {
    /// Controller: LB/RB switch sections, Y refreshes; on the server list the D-pad moves the
    /// selection (while no widget has keyboard focus) and Start joins.
    fn gamepad(&mut self, ctx: &egui::Context, pad: crate::gamepad::Pad) -> bool {
        use crate::gamepad::Pad;
        const ORDER: [Section; 5] = [Section::Servers, Section::Friends, Section::Soldier, Section::Coop, Section::Private];
        let servers = self.section == Section::Servers;
        match pad {
            Pad::Lb | Pad::Rb => {
                let n = ORDER.len();
                let i = ORDER.iter().position(|s| *s == self.section).unwrap_or(0);
                self.section = ORDER[if pad == Pad::Rb { (i + 1) % n } else { (i + n - 1) % n }];
                ctx.memory_mut(|m| m.stop_text_input());
                true
            }
            Pad::Y => {
                self.refresh_section(ctx);
                true
            }
            Pad::Up | Pad::Down if servers && self.tab != Tab::Vu && !self.visible.is_empty() && ctx.memory(|m| m.focused()).is_none() => {
                let cur = self.selected.as_ref().and_then(|g| self.visible.iter().position(|v| &v.0 == g));
                let i = match (cur, pad) {
                    (None, _) => 0,
                    (Some(i), Pad::Up) => i.saturating_sub(1),
                    (Some(i), _) => (i + 1).min(self.visible.len() - 1),
                };
                let g = self.visible[i].0.clone();
                if self.selected.as_deref() != Some(g.as_str()) {
                    self.password.clear();
                    self.details.lock().unwrap().remove(&g);
                }
                self.selected = Some(g);
                self.scroll_row = Some(i);
                true
            }
            Pad::Start if servers && self.tab != Tab::Vu && ctx.memory(|m| m.focused()).is_none() => {
                if let Some(g) = self.selected.clone() {
                    if !self.visible.iter().any(|v| v.0 == g && v.1) {
                        self.join(ctx, g, None);
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        let auth = self.auth.lock().unwrap().clone();
        let signed_in = matches!(auth, Auth::SignedIn(_));
        if signed_in != self.signed_in_before {
            self.signed_in_before = signed_in;
            if let (true, Auth::SignedIn(s)) = (signed_in, &auth) {
                if self.soldier.persona().is_none() && !s.persona_id.is_empty() {
                    self.soldier.open(crate::soldier::Persona {
                        id: s.persona_id.clone(),
                        name: s.persona_name.clone(),
                    });
                }
            }
            if signed_in {
                self.load_favs(ctx);
                if matches!(self.tab, Tab::Favourites | Tab::History) {
                    self.refresh(ctx);
                }
            }
        }

        egui::Panel::top("top").exact_size(52.0).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.label(RichText::new("BL").strong().color(ACCENT).size(18.0));
                ui.label(RichText::new("Launcher").strong().size(17.0));
                ui.label(RichText::new("BATTLEFIELD 3").color(DIM).size(11.0));
                ui.add_space(16.0);
                // CAMPAIGN (None) looks like the sections but isn't one: it starts the campaign
                // right away, offline (no Battlelog).
                for (sec, label) in [
                    (Some(Section::Servers), "SERVERS"),
                    (Some(Section::Friends), "FRIENDS"),
                    (Some(Section::Soldier), "SOLDIER"),
                    (Some(Section::Coop), "CO-OP"),
                    (None, "CAMPAIGN"),
                    (Some(Section::Private), "PRIVATE"),
                ] {
                    let on = sec == Some(self.section);
                    let text = RichText::new(label).strong().size(13.0).color(if on { ACCENT } else { Color32::LIGHT_GRAY });
                    let r = ui.selectable_label(on, text);
                    match sec {
                        Some(sec) => {
                            if r.clicked() {
                                self.section = sec;
                            }
                        }
                        None => {
                            let busy = self.shared.lock().unwrap().joining;
                            let r = r.on_hover_text(if busy {
                                "A game is already starting"
                            } else {
                                "Play the campaign offline: Battlefield 3 starts through the EA app, without Battlelog or signing in"
                            });
                            if r.clicked() && !busy {
                                self.start_offline_campaign(ctx);
                            }
                        }
                    }
                }
                ui.add_space(12.0);
                if matches!(self.section, Section::Settings | Section::Coop | Section::Private) {
                } else if self.section != Section::Soldier {
                    let hint = if self.section == Section::Servers {
                        "Search server name…"
                    } else {
                        "Search friends…"
                    };
                    ui.add(
                        egui::TextEdit::singleline(&mut self.search)
                            .hint_text(hint)
                            .desired_width(280.0),
                    );
                } else if let Auth::SignedIn(s) = &auth {
                    let mine = self.soldier.persona().is_some_and(|p| p.id == s.persona_id);
                    if !mine && ui.button("← My soldier").clicked() {
                        self.soldier.open(crate::soldier::Persona {
                            id: s.persona_id.clone(),
                            name: s.persona_name.clone(),
                        });
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let crate::update::Stage::Available(r) = crate::update::stage() {
                        let b = egui::Button::new(RichText::new(format!("⬆ Update {}", r.version)).color(Color32::BLACK).strong()).fill(GOOD);
                        if ui.add(b).on_hover_text("A new version of BL Launcher is available; open Settings to install it").clicked() {
                            self.section = Section::Settings;
                        }
                    }
                    let gear = RichText::new("⚙").size(18.0).color(if self.section == Section::Settings { ACCENT } else { Color32::LIGHT_GRAY });
                    if ui.selectable_label(self.section == Section::Settings, gear).on_hover_text("Settings").clicked() {
                        self.section = if self.section == Section::Settings { Section::Servers } else { Section::Settings };
                    }
                    match &auth {
                        Auth::SignedIn(s) => {
                            if ui
                                .small_button("Sign out")
                                .on_hover_text("Forget this Battlelog session on this PC")
                                .clicked()
                            {
                                session::forget();
                                *self.auth.lock().unwrap() = Auth::SignedOut("Signed out".into());
                            }
                            let name = if s.persona_name.is_empty() { &s.username } else { &s.persona_name };
                            let r = ui.add(egui::Button::new(RichText::new(name).strong().color(GOOD)).frame(false));
                            if r.on_hover_text(format!("Signed in to Battlelog as {}\nClick to open your soldier", s.username)).clicked() {
                                self.soldier.open(crate::soldier::Persona { id: s.persona_id.clone(), name: s.persona_name.clone() });
                                self.section = Section::Soldier;
                            }
                            // Profile picture (gravatar), or the first letter.
                            let size = egui::vec2(26.0, 26.0);
                            match crate::friends::avatar_url(&s.gravatar).and_then(|u| self.images.get(&u)) {
                                Some(uri) => {
                                    ui.add(egui::Image::new(uri).fit_to_exact_size(size).corner_radius(13.0));
                                }
                                None => {
                                    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                                    ui.painter().circle_filled(rect.center(), 13.0, Color32::from_rgb(0x2a, 0x3a, 0x4a));
                                    let first = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
                                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, first, egui::FontId::proportional(13.0), Color32::WHITE);
                                }
                            }
                        }
                        Auth::Checking => {
                            ui.spinner();
                            ui.label(RichText::new("Checking session…").color(DIM));
                        }
                        Auth::SigningIn(status) => {
                            ui.spinner();
                            ui.label(RichText::new(status).color(DIM));
                        }
                        Auth::SignedOut(why) => {
                            if ui
                                .button(RichText::new("Sign in").color(ACCENT))
                                .on_hover_text(why)
                                .clicked()
                            {
                                self.sign_in(ctx);
                            }
                        }
                    }
                    if ui.button("Refresh").on_hover_text("Controller: Y").clicked() {
                        self.refresh_section(ctx);
                    }
                });
            });
        });

        let (status, joining, queued, in_game) = {
            let s = self.shared.lock().unwrap();
            (s.status.clone(), s.joining, s.queued, s.in_game.clone())
        };
        egui::Panel::bottom("status")
            .exact_size(34.0)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    if in_game.is_some() {
                        ui.label(RichText::new("●").color(GOOD));
                    } else if joining {
                        ui.spinner();
                    }
                    if let Some((t, c)) = &status {
                        ui.label(RichText::new(t).color(*c));
                    }
                    let online = *self.online.lock().unwrap();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if queued && ui.button(RichText::new("Leave queue").color(BAD)).clicked() {
                            self.shared.lock().unwrap().cancel.cancel();
                        }
                        // Players online (bflist.io); right to left, so VU first.
                        let mut hover = vec![];
                        for (i, (game, o)) in [("BF3", online[0]), ("VU", online[1])].into_iter().enumerate().rev() {
                            let Some((players, servers, coverage)) = o else { continue };
                            if i == 0 && online[1].is_some() {
                                ui.label(RichText::new("·").color(DIM));
                            }
                            let r = ui.label(RichText::new(format!("{game} {players}")).strong().color(if players > 0 { GOOD } else { DIM }));
                            hover.push((r, format!("{game}: {players} players on {servers} servers\nbflist.io sees about {:.0}% of {game} servers, so the real number is a bit higher.", coverage * 100.0)));
                        }
                        if online.iter().any(Option::is_some) {
                            ui.label(RichText::new("Online:").color(DIM));
                        }
                        for (r, t) in hover {
                            r.on_hover_text(t);
                        }
                    });
                });
            });

        if self.section == Section::Friends {
            self.friends_page(ui, ctx, signed_in, joining && in_game.is_none());
            return;
        }
        if self.section == Section::Settings {
            self.settings.show(ui, ctx);
            return;
        }
        if self.section == Section::Coop {
            self.coop_page(ui, ctx, signed_in, joining && in_game.is_none());
            return;
        }
        if self.section == Section::Private {
            let prefix = self.shared.lock().unwrap().prefix.clone();
            self.private.show(ui, ctx, &self.images, &prefix);
            return;
        }
        if self.section == Section::Soldier {
            if self.shared.lock().unwrap().prefix.is_empty() {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(300));
            }
            let prefix = self.shared.lock().unwrap().prefix.clone();
            let session = match &auth {
                Auth::SignedIn(s) => Some((**s).clone()),
                _ => None,
            };
            self.soldier.show(ui, ctx, &self.images, &prefix, session.as_ref());
            return;
        }

        if self.tab == Tab::Vu {
            self.visible.clear();
            let prefix = self.shared.lock().unwrap().prefix.clone();
            let mut new_tab = None;
            self.vu.show(ui, ctx, &self.images, &prefix, &self.search, |ui| tab_row(ui, Tab::Vu, &mut new_tab));
            if let Some(t) = new_tab {
                self.tab = t;
                self.refresh(ctx);
            }
            return;
        }

        let (servers, real, loading, error, prefix) = {
            let s = self.shared.lock().unwrap();
            (s.servers.clone(), s.real.clone(), s.loading, s.error.clone(), s.prefix.clone())
        };
        let shown = |s: &Server| real.get(&s.guid).copied().unwrap_or(s.players);
        let fake = |s: &Server| {
            let n = shown(s);
            n + 5 <= s.players && s.players as f32 > n as f32 * 1.3
        };
        // Pings for servers not measured yet (password-protected ones hide their address).
        {
            let mut asked = self.ping_asked.lock().unwrap();
            let new: Vec<String> = servers.iter().map(|s| s.ip.clone()).filter(|ip| !ip.is_empty() && asked.insert(ip.clone())).collect();
            if !new.is_empty() {
                let (pings, ctx) = (self.pings.clone(), ctx.clone());
                std::thread::spawn(move || {
                    for chunk in new.chunks(32) {
                        let got: Vec<(String, Option<u32>)> = std::thread::scope(|sc| {
                            let hs: Vec<_> = chunk.iter().map(|ip| sc.spawn(move || (ip.clone(), api::ping(ip)))).collect();
                            hs.into_iter().filter_map(|h| h.join().ok()).collect()
                        });
                        pings.lock().unwrap().extend(got);
                        ctx.request_repaint();
                    }
                });
            }
        }
        let pings = self.pings.lock().unwrap().clone();
        let ping_of = |s: &Server| -> Option<u32> { pings.get(&s.ip).copied().flatten() };
        let q = self.search.to_lowercase();
        let mut list: Vec<&Server> = servers.iter().filter(|s| q.is_empty() || s.name.to_lowercase().contains(&q)).collect();
        let (key, asc) = self.sort;
        list.sort_by(|a, b| {
            use std::cmp::Ordering;
            let o = match key {
                SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                SortKey::Map => data::map_name(&a.map).cmp(data::map_name(&b.map)),
                SortKey::Country => crate::countries::name(&a.country).cmp(&crate::countries::name(&b.country)),
                SortKey::Players => shown(a).cmp(&shown(b)),
                SortKey::Ping => match (ping_of(a), ping_of(b)) {
                    (Some(x), Some(y)) => x.cmp(&y),
                    // servers without a ping always go last
                    (Some(_), None) => return Ordering::Less,
                    (None, Some(_)) => return Ordering::Greater,
                    (None, None) => Ordering::Equal,
                },
            };
            let o = if asc { o } else { o.reverse() };
            o.then_with(|| a.name.cmp(&b.name))
        });
        self.visible = list.iter().map(|s| (s.guid.clone(), s.password)).collect();
        let favs = self.favs.lock().unwrap().clone();
        let preset_name = |p: u32| match p {
            1 => "Normal",
            2 => "Hardcore",
            4 => "Infantry Only",
            _ => "Custom",
        };

        // Server details (rotation, roster, message), loaded when a server is selected.
        if let Some(sel) = self.selected.clone() {
            let need = !self.details.lock().unwrap().contains_key(&sel);
            if need {
                self.details.lock().unwrap().insert(sel.clone(), None);
                let (details, ctx) = (self.details.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let d = api::server_detail(&session::http(), &sel);
                    details.lock().unwrap().insert(sel, Some(d));
                    ctx.request_repaint();
                });
            }
        }
        let mut open_soldier: Option<crate::soldier::Persona> = None;

        if let Some(sel) = self.selected.clone() {
            if let Some(s) = servers.iter().find(|s| s.guid == sel).cloned() {
                let detail = self.details.lock().unwrap().get(&sel).cloned().flatten();
                self.load_live(ctx);
                let live = self.live.lock().unwrap().servers.get(&sel.to_lowercase()).cloned().filter(|v| v["players"].as_array().is_some_and(|a| !a.is_empty()));
                egui::Panel::right("detail").exact_size(340.0).show(ui, |ui| {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        ui.add_space(8.0);
                        self.image(ui, &api::map_image(&prefix, &s.map, "992x164"), egui::vec2(316.0, 52.0));
                        ui.add_space(6.0);
                        ui.label(RichText::new(&s.name).strong().size(15.0));
                        ui.label(RichText::new(format!("{} · {}", data::mode_name(s.mode), data::map_name(&s.map))).color(DIM));
                        ui.add_space(6.0);
                        if s.password {
                            ui.add(egui::TextEdit::singleline(&mut self.password).password(true).hint_text("Server password").desired_width(316.0));
                        }
                        ui.horizontal(|ui| {
                            // While playing, joining another server is allowed (the game is closed first).
                            let can = matches!(auth, Auth::SignedIn(_)) && (!joining || in_game.is_some());
                            let btn = egui::Button::new(RichText::new("Join server").strong().color(Color32::BLACK)).fill(ACCENT).min_size(egui::vec2(266.0, 34.0));
                            if ui.add_enabled(can, btn).clicked() {
                                let pw = s.password.then(|| self.password.clone());
                                self.join(ctx, s.guid.clone(), pw);
                            }
                            if signed_in {
                                let fav = favs.contains(&s.guid);
                                let b = egui::Button::new(RichText::new(if fav { "★" } else { "☆" }).size(17.0).color(if fav { ACCENT } else { Color32::LIGHT_GRAY })).min_size(egui::vec2(40.0, 34.0));
                                if ui.add(b).on_hover_text(if fav { "Remove from favourites" } else { "Add to favourites" }).clicked() {
                                    self.toggle_fav(ctx, s.guid.clone());
                                }
                            }
                        });
                        if !matches!(auth, Auth::SignedIn(_)) {
                            ui.label(RichText::new("Sign in to join.").color(DIM));
                        } else {
                            ui.label(RichText::new("The game launches through the EA app; progress shows in the bar at the bottom.").size(11.0).color(DIM));
                        }
                        ui.add_space(6.0);
                        // Facts in two short lines: players · ping · country · expansion, then
                        // preset · ranked · PunkBuster · password · address.
                        let n = shown(&s);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let dot = |ui: &mut egui::Ui| ui.label(RichText::new("·").color(DIM));
                            ui.label(RichText::new(format!("{n} / {}", s.max)).strong()).on_hover_text("Players");
                            if s.queue > 0 {
                                ui.label(RichText::new(format!("+{} in queue", s.queue)).color(DIM));
                            }
                            if fake(&s) {
                                ui.label(RichText::new("!").strong().color(ACCENT)).on_hover_text(format!("Fake player count: the server claims {}", s.players));
                            }
                            if !s.ip.is_empty() {
                                dot(ui);
                                match pings.get(&s.ip) {
                                    Some(Some(ms)) => {
                                        let c = if *ms < 80 { GOOD } else if *ms < 150 { ACCENT } else { BAD };
                                        ui.label(RichText::new(format!("{ms} ms")).color(c));
                                    }
                                    Some(None) => {
                                        ui.label(RichText::new("no ping").color(DIM)).on_hover_text("The server doesn't answer pings");
                                    }
                                    None => {
                                        ui.label(RichText::new("… ms").color(DIM));
                                    }
                                }
                            }
                            if !s.country.is_empty() {
                                dot(ui);
                                let r = ui.horizontal(|ui| {
                                    if let Some(fl) = api::flag_image(&prefix, &s.country) {
                                        self.image(ui, &fl, egui::vec2(18.0, 12.0));
                                    }
                                    ui.label(s.country.to_uppercase());
                                });
                                r.response.on_hover_text(crate::countries::name(&s.country));
                            }
                            dot(ui);
                            if let Some(t) = api::expansion_tag(&prefix, s.expansion) {
                                self.image(ui, &t, egui::vec2(22.0, 13.0));
                            }
                            ui.label(api::expansion_name(s.expansion));
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let mut fts = vec![preset_name(s.preset), if s.ranked { "Ranked" } else { "Unranked" }];
                            if s.punkbuster {
                                fts.push("PunkBuster");
                            }
                            if s.password {
                                fts.push("Password");
                            }
                            ui.label(RichText::new(fts.join(" · ")).size(12.0).color(DIM));
                            if !s.ip.is_empty() {
                                let addr = format!("{}:{}", s.ip, s.port);
                                ui.label(RichText::new("·").size(12.0).color(DIM));
                                let r = ui.add(egui::Button::new(RichText::new(&addr).size(12.0).color(DIM)).frame(false));
                                if r.on_hover_text("Copy address").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                    ui.ctx().copy_text(addr);
                                }
                            }
                        });
                        if let Some(lv) = &live {
                            ui.add_space(4.0);
                            crate::vu_list::round_info(ui, lv);
                        }
                        match &detail {
                            None => {
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(RichText::new("Loading details…").color(DIM));
                                });
                            }
                            Some(Err(e)) => {
                                ui.colored_label(BAD, format!("Couldn't load details: {e}"));
                            }
                            Some(Ok(d)) => {
                                if !d.message.is_empty() {
                                    ui.add_space(6.0);
                                    egui::Frame::new().fill(Color32::from_rgb(0x1e, 0x29, 0x35)).corner_radius(4.0).inner_margin(8.0).show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(&d.message);
                                    });
                                }
                                if !d.desc.is_empty() {
                                    ui.add_space(4.0);
                                    ui.label(RichText::new(&d.desc).color(DIM).size(12.0));
                                }
                                if !d.rotation.is_empty() {
                                    ui.add_space(8.0);
                                    ui.label(RichText::new(format!("MAP ROTATION ({})", d.rotation.len())).strong().size(12.0).color(ACCENT));
                                    // Collapsed: the map being played and the next two (wrapping).
                                    let len = d.rotation.len();
                                    let cur = d.rotation.iter().position(|(m, mode)| *m == s.map && *mode == s.mode).unwrap_or(0);
                                    let rows: Vec<usize> = if self.rotation_all || len <= 3 { (0..len).collect() } else { (0..3).map(|k| (cur + k) % len).collect() };
                                    for i in rows {
                                        let (m, mode) = &d.rotation[i];
                                        let current = *m == s.map && *mode == s.mode;
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new(format!("{}.", i + 1)).size(11.0).color(DIM));
                                            self.image(ui, &api::map_image(&prefix, m, "30x21"), egui::vec2(30.0, 21.0));
                                            ui.label(RichText::new(data::map_name(m)).color(if current { ACCENT } else { Color32::WHITE }).strong());
                                            ui.label(RichText::new(data::mode_name(*mode)).size(11.0).color(DIM));
                                        });
                                    }
                                    if len > 3 {
                                        let t = if self.rotation_all { "Show less ▴".to_string() } else { format!("Show all {len} maps ▾") };
                                        if ui.add(egui::Button::new(RichText::new(t).size(11.0).color(ACCENT)).frame(false)).clicked() {
                                            self.rotation_all = !self.rotation_all;
                                        }
                                    }
                                }
                                if live.is_none() && !d.players.is_empty() {
                                    ui.add_space(8.0);
                                    ui.label(RichText::new(format!("PLAYERS ({})", d.players.len())).strong().size(12.0).color(ACCENT));
                                    // Two columns, alphabetical row by row (left, right, next line).
                                    let col_w = (ui.available_width() - 12.0) / 2.0;
                                    egui::Grid::new("roster").num_columns(2).spacing([12.0, 2.0]).min_col_width(col_w).max_col_width(col_w).show(ui, |ui| {
                                        for pair in d.players.chunks(2) {
                                            for p in pair {
                                                let text = if p.clan.is_empty() { p.name.clone() } else { format!("[{}] {}", p.clan, p.name) };
                                                let b = ui.add(egui::Button::new(RichText::new(text).size(12.0)).frame(false).truncate());
                                                if !p.persona_id.is_empty() && b.on_hover_text("Open soldier").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                                    open_soldier = Some(crate::soldier::Persona { id: p.persona_id.clone(), name: p.name.clone() });
                                                }
                                            }
                                            ui.end_row();
                                        }
                                    });
                                }
                            }
                        }
                        let roster: &[api::RosterLine] = match &detail {
                            Some(Ok(d)) => &d.players,
                            _ => &[],
                        };
                        if let Some(lv) = &live {
                            // Live scoreboard (bflist.io): team by team. Names open the
                            // soldier when Battlelog's roster has them.
                            ui.add_space(8.0);
                            let n = lv["players"].as_array().map_or(0, |a| a.len());
                            ui.label(RichText::new(format!("PLAYERS ({n})")).strong().size(12.0).color(ACCENT))
                                .on_hover_text("Live scores from bflist.io, refreshed every 30 seconds");
                            crate::vu_list::scoreboard(ui, lv, "bf3", false, |ui, p| {
                                let name = p["name"].as_str().unwrap_or("—");
                                let line = roster.iter().find(|r| r.name.eq_ignore_ascii_case(name) && !r.persona_id.is_empty());
                                let text = match line {
                                    Some(r) if !r.clan.is_empty() => format!("[{}] {name}", r.clan),
                                    _ => name.to_string(),
                                };
                                let hover = [p["rankLabel"].as_str(), p["squadLabel"].as_str().map(|s| format!("Squad {s}")).as_deref()]
                                    .into_iter()
                                    .flatten()
                                    .collect::<Vec<_>>()
                                    .join(" · ");
                                let b = ui.add(egui::Button::new(RichText::new(text).size(12.0)).frame(false).truncate());
                                let b = if hover.is_empty() { b } else { b.on_hover_text(hover) };
                                if let Some(r) = line {
                                    if b.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                        open_soldier = Some(crate::soldier::Persona { id: r.persona_id.clone(), name: r.name.clone() });
                                    }
                                }
                            });
                        }
                    });
                });
            }
        }
        if let Some(p) = open_soldier {
            self.soldier.open(p);
            self.section = Section::Soldier;
        }

        if self.tab == Tab::All {
            let regions = self.regions.lock().unwrap().clone();
            let prefix_for_flags = prefix.clone();
            let mut changed = false;
            egui::Panel::left("filters").exact_size(236.0).show(ui, |ui| {
                let images = &self.images;
                let picture = |ui: &mut egui::Ui, url: Option<String>, size: egui::Vec2| match url.and_then(|u| images.get(&u)) {
                    Some(uri) => {
                        ui.add(egui::Image::new(uri).max_size(size).maintain_aspect_ratio(true));
                    }
                    None => {
                        ui.allocate_exact_size(size, egui::Sense::hover());
                    }
                };
                let flag = |ui: &mut egui::Ui, cc: &str| picture(ui, api::flag_image(&prefix_for_flags, cc), egui::vec2(16.0, 11.0));
                let logo = |ui: &mut egui::Ui, id: u32| picture(ui, Some(api::expansion_logo(&prefix_for_flags, id)), egui::vec2(110.0, 22.0));
                changed = filters::panel(ui, &mut self.filters, &regions, &flag, &logo);
            });
            if changed {
                self.refresh(ctx);
            }
        }

        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                let mut new_tab = None;
                tab_row(ui, self.tab, &mut new_tab);
                if let Some(t) = new_tab {
                    self.tab = t;
                    self.refresh(ctx);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !servers.is_empty() {
                        let total: u32 = servers.iter().map(&shown).sum();
                        ui.label(RichText::new(format!("Showing {} of {} servers · {total} players online", list.len(), servers.len())).color(DIM).size(12.0));
                    }
                });
            });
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
                    let t = if !servers.is_empty() {
                        "No server matches this name."
                    } else {
                        match self.tab {
                            Tab::Favourites => "No favourite servers yet. Select a server and press the ☆ button.",
                            Tab::History => "You haven't played on any server yet.",
                            Tab::All => "No server matches these filters.",
                            Tab::Vu => "",
                        }
                    };
                    ui.label(RichText::new(t).color(DIM));
                });
                return;
            }
            let mut clicked: Option<(String, bool)> = None;
            let mut sort_by: Option<SortKey> = None;
            let mut table = TableBuilder::new(ui);
            if let Some(r) = self.scroll_row.take() {
                table = table.scroll_to_row(r, None);
            }
            table
                .striped(true)
                .sense(egui::Sense::click())
                .column(Column::exact(56.0))
                .column(Column::remainder().at_least(120.0).clip(true))
                .column(Column::exact(160.0).clip(true))
                .column(Column::exact(50.0))
                .column(Column::exact(70.0))
                .column(Column::exact(100.0))
                .column(Column::exact(58.0))
                .header(22.0, |mut h| {
                    for (t, k) in [("", None), ("SERVER", Some(SortKey::Name)), ("MAP / MODE", Some(SortKey::Map)), ("", Some(SortKey::Country)), ("", None), ("PLAYERS", Some(SortKey::Players)), ("PING", Some(SortKey::Ping))] {
                        h.col(|ui| {
                            let arrow = match k {
                                Some(k) if k == key => if asc { " ▲" } else { " ▼" },
                                _ => "",
                            };
                            let label = if t.is_empty() && k == Some(SortKey::Country) { "CC" } else { t };
                            let text = RichText::new(format!("{label}{arrow}")).color(if arrow.is_empty() { DIM } else { ACCENT }).size(11.0);
                            if let Some(k) = k {
                                if ui.add(egui::Button::new(text).frame(false)).on_hover_text("Sort").clicked() {
                                    sort_by = Some(k);
                                }
                            } else {
                                ui.label(text);
                            }
                        });
                    }
                })
                .body(|body| {
                    body.rows(42.0, list.len(), |mut row| {
                        let s = list[row.index()];
                        let n = shown(s);
                        row.set_selected(self.selected.as_deref() == Some(s.guid.as_str()));
                        row.col(|ui| self.image(ui, &api::map_image(&prefix, &s.map, "62x42"), egui::vec2(50.0, 34.0)));
                        row.col(|ui| {
                            ui.horizontal(|ui| {
                                ui.add(egui::Label::new(RichText::new(&s.name).strong()).truncate());
                                if favs.contains(&s.guid) {
                                    ui.label(RichText::new("★").color(ACCENT)).on_hover_text("Favourite");
                                }
                                if s.password {
                                    ui.label(RichText::new("Password").size(10.0).strong().color(ACCENT)).on_hover_text("Password protected");
                                }
                                if s.preset != 1 && s.preset != 2 {
                                    ui.label(RichText::new(preset_name(s.preset)).size(10.0).color(DIM));
                                }
                                if let Some(t) = api::expansion_tag(&prefix, s.expansion) {
                                    match self.images.get(&t) {
                                        Some(uri) => {
                                            ui.add(egui::Image::new(uri).max_size(egui::vec2(28.0, 14.0)).maintain_aspect_ratio(true)).on_hover_text(api::expansion_name(s.expansion));
                                        }
                                        None => {}
                                    }
                                }
                            });
                        });
                        row.col(|ui| {
                            ui.vertical(|ui| {
                                ui.label(data::map_name(&s.map));
                                ui.label(RichText::new(data::mode_name(s.mode)).color(DIM).size(12.0));
                            });
                        });
                        row.col(|ui| {
                            if !s.country.is_empty() {
                                let r = ui.horizontal(|ui| {
                                    if let Some(fl) = api::flag_image(&prefix, &s.country) {
                                        self.image(ui, &fl, egui::vec2(18.0, 12.0));
                                    }
                                    ui.label(RichText::new(s.country.to_uppercase()).size(11.0).color(DIM));
                                });
                                r.response.on_hover_text(crate::countries::name(&s.country));
                            }
                        });
                        row.col(|ui| {
                            let tag = |on: bool, t: &str| RichText::new(t).size(11.0).strong().color(if on { Color32::WHITE } else { Color32::from_gray(70) });
                            ui.horizontal(|ui| {
                                ui.label(tag(s.ranked, "R")).on_hover_text(if s.ranked { "Ranked" } else { "Unranked" });
                                ui.label(tag(s.punkbuster, "PB")).on_hover_text(if s.punkbuster { "PunkBuster" } else { "No PunkBuster" });
                                ui.label(tag(s.preset == 2, "HC")).on_hover_text(format!("Preset: {}", preset_name(s.preset)));
                            });
                        });
                        row.col(|ui| {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    if fake(s) {
                                        ui.label(RichText::new("!").strong().color(ACCENT))
                                            .on_hover_text(format!("Fake player count\nThe server claims {} players, but only {n} are connected.", s.players));
                                    }
                                    let full = s.max > 0 && n >= s.max;
                                    ui.label(RichText::new(format!("{n} / {}", s.max)).color(if full || fake(s) { ACCENT } else { Color32::WHITE }));
                                    if s.queue > 0 {
                                        ui.label(RichText::new(format!("+{}", s.queue)).size(11.0).color(DIM)).on_hover_text("Waiting in queue");
                                    }
                                });
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(80.0, 3.0), egui::Sense::hover());
                                ui.painter().rect_filled(rect, 1.5, Color32::from_gray(45));
                                let w = if s.max > 0 { (n as f32 / s.max as f32).min(1.0) } else { 0.0 };
                                ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() * w, 3.0)), 1.5, ACCENT);
                            });
                        });
                        row.col(|ui| {
                            if s.ip.is_empty() {
                                ui.label(RichText::new("—").color(DIM)).on_hover_text("Password-protected servers hide their address");
                            } else {
                                match pings.get(&s.ip) {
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
                                }
                            }
                        });
                        let r = row.response();
                        if r.clicked() {
                            clicked = Some((s.guid.clone(), false));
                        }
                        if r.double_clicked() {
                            clicked = Some((s.guid.clone(), true));
                        }
                    });
                });
            if let Some(k) = sort_by {
                self.sort = if self.sort.0 == k { (k, !self.sort.1) } else { (k, matches!(k, SortKey::Name | SortKey::Map | SortKey::Country | SortKey::Ping)) };
            }
            if let Some((g, join_now)) = clicked {
                if self.selected.as_deref() != Some(g.as_str()) {
                    self.password.clear();
                    // fresh details for a newly selected server
                    self.details.lock().unwrap().remove(&g);
                }
                self.selected = Some(g.clone());
                if join_now && !servers.iter().any(|s| s.guid == g && s.password) {
                    self.join(ctx, g, None);
                }
            }
        });
    }
}
