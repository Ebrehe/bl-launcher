#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

mod bots;
mod bridge;
mod conpty;
mod imgcache;
mod perf;
mod stats;
mod steam;
mod tools;
mod vu;

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{
    AppHandle, Emitter, Manager, State, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};

const BASE: &str = "https://battlelog.battlefield.com/bf3";
const BATTLELOG_HOST: &str = "battlelog.battlefield.com";
/// EA'nın kullanıcı adı/şifre formu. Sessiz giriş başarısız olursa pencere burada kalır.
const EA_SIGNIN_HOST: &str = "signin.ea.com";
const PAGE: usize = 60;
/// EA App'in yerel API'si; Battlelog oyunu bunun üzerinden başlatır.
const EA_LOCAL: &str = "http://127.0.0.1:3215";
const EA_REGISTRY_KEY: &str = r"SOFTWARE\Electronic Arts\EA Desktop";
/// EA App'in açılıp hazır olması için beklenecek en uzun süre.
const EA_START_TIMEOUT: Duration = Duration::from_secs(120);
/// API yanıt veriyor ama giriş tamamlanmadıysa bu kadar bekleyip yine de devam ederiz;
/// gerisini Battlelog'un kendi uyarısı halleder.
const EA_LOGIN_GRACE: Duration = Duration::from_secs(40);
const MAIN_WINDOW: &str = "main";
const SESSION_WINDOW: &str = "battlelog";
/// Battlelog oturum penceresine her sayfa yüklemesinde enjekte edilir.
const SESSION_JS: &str = include_str!("session.js");

struct Http(reqwest::Client);

/// Yerel EA App API'si için vekil sunucu kullanmayan ayrı istemci.
struct LocalHttp(reqwest::Client);

/// Gizli Battlelog oturum penceresinin durumu. Pencere yalnızca aşağıdaki
/// bayraklardan biri açıkken görünür.
#[derive(Default)]
struct Session {
    /// Kullanıcı pencereyi launcher'dan kendisi açtı.
    user_opened: AtomicBool,
    /// Sessiz giriş olmadı, EA giriş formu bekliyor.
    needs_login: AtomicBool,
    /// Katılma sırasında Battlelog kullanıcıdan bir şey istiyor (şifre vb.).
    attention: AtomicBool,
    /// Ana pencereye gönderilen son giriş durumu.
    login: Mutex<Value>,
    /// Hesabın sahip olduğu BF3 paketleri (Battlelog'un userGameExpansions anahtarları).
    expansions: Mutex<Value>,
    /// Battlelog'un alt katılma çubuğunun (unified game manager) son durumu.
    ugm: Mutex<Value>,
    /// Gravatar of the signed-in user (shown in the top bar).
    avatar: Mutex<Value>,
    /// Ana pencereye gönderilen son EA App durumu.
    ea: Mutex<Value>,
    /// EA App'i en son ne zaman başlattık (art arda iki kez başlatmamak için).
    ea_spawned: Mutex<Option<Instant>>,
}

async fn get_json(http: &reqwest::Client, url: &str, ajax_nav: bool) -> Result<Value, String> {
    let mut req = http.get(url).header("X-Requested-With", "XMLHttpRequest");
    if ajax_nav {
        req = req.header("X-AjaxNavigation", "1");
    }
    let res = req.send().await.map_err(|e| format!("Couldn't reach Battlelog: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("Battlelog returned {}", res.status()));
    }
    res.json::<Value>()
        .await
        .map_err(|e| format!("Couldn't read Battlelog's reply: {e}"))
}

fn check_guid(guid: &str) -> Result<(), String> {
    let ok = guid.len() == 36 && guid.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    if ok {
        Ok(())
    } else {
        Err("Invalid server id".into())
    }
}

/// Battlelog sunucu tarayıcısının filtreleri (arayüzdeki `Filters.payload()` ile aynı biçim).
/// Boş liste ya da `None` "farketmez" demektir ve sorguya eklenmez.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Filters {
    /// Boş slot sayısı: 16 dolu, 1 = 1-5, 2 = 6-10, 4 = 10+, 8 boş sunucu.
    slots: Vec<u32>,
    gameexpansions: Vec<u32>,
    gamepresets: Vec<u32>,
    game_size: Vec<u32>,
    gamemodes: Vec<u32>,
    maps: Vec<String>,
    countries: Vec<String>,
    premium: Option<bool>,
    ranked: Option<bool>,
    map_rotation: Option<bool>,
    mode_rotation: Option<bool>,
    password: Option<bool>,
    /// Gelişmiş ayarlar: (anahtar, en az, en çok).
    settings: Vec<(String, i32, i32)>,
}

impl Filters {
    /// Battlelog'un filtre formunun ürettiği sorguyu kurar. Metin alanları yalnızca
    /// beklenen karakterleri içeriyorsa kabul edilir, böylece sorguya başka parametre sızamaz.
    fn query(&self) -> Result<String, String> {
        fn token(s: &str, max: usize) -> bool {
            !s.is_empty() && s.len() <= max && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        }
        let mut q = vec!["filtered=1".to_string(), "expand=1".to_string()];

        let lists = [
            ("slots", &self.slots),
            ("gameexpansions", &self.gameexpansions),
            ("gamepresets", &self.gamepresets),
            ("gameSize", &self.game_size),
            ("gamemodes", &self.gamemodes),
        ];
        for (name, values) in lists {
            q.extend(values.iter().take(64).map(|v| format!("{name}={v}")));
        }

        for map in self.maps.iter().take(64) {
            if !token(map, 32) {
                return Err("Invalid map filter".into());
            }
            q.push(format!("maps={map}"));
        }

        let flags = [
            ("premium", self.premium),
            ("ranked", self.ranked),
            ("mapRotation", self.map_rotation),
            ("modeRotation", self.mode_rotation),
            ("password", self.password),
        ];
        for (name, value) in flags {
            if let Some(on) = value {
                q.push(format!("{name}={}", u8::from(on)));
            }
        }

        if !self.countries.is_empty() {
            if !self.countries.iter().all(|c| c.len() == 2 && token(c, 2)) {
                return Err("Invalid country filter".into());
            }
            q.push("useLocation=1".into());
            q.push(format!("country={}", self.countries.join("%7C")));
        }

        if !self.settings.is_empty() {
            if !self.settings.iter().all(|(key, ..)| token(key, 8)) {
                return Err("Invalid advanced settings filter".into());
            }
            let parts: Vec<String> = self
                .settings
                .iter()
                .take(32)
                .map(|(key, min, max)| format!("{key},{min},{max}"))
                .collect();
            q.push("useAdvanced=1".into());
            q.push(format!("settings={}", parts.join("%7C")));
        }
        Ok(q.join("&"))
    }
}

#[tauri::command]
async fn list_servers(http: State<'_, Http>, filters: Filters) -> Result<Vec<Value>, String> {
    let query = filters.query()?;
    let mut all = Vec::new();
    let mut seen = HashSet::new();
    for page in 0..30 {
        let url = format!(
            "{BASE}/servers/getAutoBrowseServers/?offset={}&count={PAGE}&{query}",
            page * PAGE
        );
        let body = get_json(&http.0, &url, false).await?;
        let items = body
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let got = items.len();
        for s in items {
            let guid = s.get("guid").and_then(Value::as_str).unwrap_or("").to_string();
            if !guid.is_empty() && seen.insert(guid) {
                all.push(s);
            }
        }
        if got < PAGE {
            break;
        }
    }
    Ok(all)
}

/// Sunucusu olan bölgeler ve ülkeleri: `{ "bölgeKimliği": ["ülke kodu", ...] }`.
#[tauri::command]
async fn server_regions(http: State<'_, Http>) -> Result<Value, String> {
    let body = get_json(&http.0, &format!("{BASE}/servers/getServerRegions/pc/"), false).await?;
    Ok(body.get("message").cloned().unwrap_or_else(|| json!({})))
}

/// Battlelog'un görsel CDN'inin sürümlü ön eki (harita resimleri, paket rozetleri).
/// Sürüm zamanla değiştiği için sayfadan okunur; okunamazsa bilinen son değer kullanılır.
#[tauri::command]
async fn static_prefix(http: State<'_, Http>) -> Result<String, String> {
    const FALLBACK: &str = "https://cdn.battlelog.com/bl-cdn/cdnprefix/develop-20260605";
    let Ok(body) = get_json(&http.0, &format!("{BASE}/servers/"), true).await else {
        return Ok(FALLBACK.into());
    };
    let prefix = body
        .pointer("/globalContext/staticPrefix")
        .and_then(Value::as_str)
        .unwrap_or("");
    let safe = prefix.starts_with("//cdn.battlelog.com/")
        && prefix.len() < 200
        && prefix.chars().all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c));
    Ok(if safe { format!("https:{prefix}") } else { FALLBACK.into() })
}

#[tauri::command]
async fn server_detail(http: State<'_, Http>, guid: String) -> Result<Value, String> {
    check_guid(&guid)?;
    let body = get_json(&http.0, &format!("{BASE}/servers/show/pc/{guid}/"), true).await?;
    let ctx = body.get("context").ok_or("Server info not found")?;
    Ok(json!({
        "server": ctx.get("server"),
        "players": ctx.get("players"),
    }))
}

fn ping_once(ip: &str) -> Option<u32> {
    let addr: IpAddr = ip.parse().ok()?;
    let opts = ping_rs::PingOptions { ttl: 128, dont_fragment: true };
    ping_rs::send_ping(&addr, Duration::from_millis(1200), &[0u8; 16], Some(&opts))
        .ok()
        .map(|r| r.rtt)
}

/// ICMP ile gecikme ölçer; yanıt vermeyen sunucular için `null` döner.
#[tauri::command]
async fn ping_servers(ips: Vec<String>) -> HashMap<String, Option<u32>> {
    let uniq: Vec<String> = ips
        .into_iter()
        .collect::<HashSet<_>>()
        .into_iter()
        .take(256)
        .collect();
    tauri::async_runtime::spawn_blocking(move || {
        std::thread::scope(|scope| {
            let handles: Vec<_> = uniq
                .iter()
                .map(|ip| scope.spawn(move || (ip.clone(), ping_once(ip))))
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        })
    })
    .await
    .unwrap_or_default()
}

/* ---------- EA App ---------- */

#[derive(Clone, Copy, PartialEq)]
enum EaState {
    /// Yerel API yanıt vermiyor: EA App kapalı ya da henüz açılıyor.
    Down,
    /// API açık ama EA App'e giriş tamamlanmamış.
    NotLoggedIn,
    Ready,
}

/// Battlelog'un kendi denetimiyle aynı: var olmayan bir oyunu sorar. EA App açık ve
/// giriş yapılmışsa "OFFERS_NOT_FOUND" hatası döner; giriş yoksa 403 döner.
/// API yalnızca Battlelog kaynağından (Origin) gelen isteklere yanıt verir.
async fn ea_state(http: &reqwest::Client) -> EaState {
    let res = http
        .get(format!("{EA_LOCAL}/game/status?masterTitleId=000000"))
        .header("Origin", format!("https://{BATTLELOG_HOST}"))
        .timeout(Duration::from_secs(3))
        .send()
        .await;
    let Ok(res) = res else { return EaState::Down };
    let forbidden = res.status() == reqwest::StatusCode::FORBIDDEN;
    let body = res.text().await.unwrap_or_default();
    if !forbidden && body.contains("OFFERS_NOT_FOUND") {
        EaState::Ready
    } else {
        EaState::NotLoggedIn
    }
}

fn ea_launcher_path() -> Option<PathBuf> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};
    let hklm = winreg::RegKey::predef(HKEY_LOCAL_MACHINE);
    for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        let Ok(key) = hklm.open_subkey_with_flags(EA_REGISTRY_KEY, KEY_READ | view) else {
            continue;
        };
        for name in ["LauncherAppPath", "ClientPath"] {
            if let Ok(path) = key.get_value::<String, _>(name) {
                let path = PathBuf::from(path);
                if path.is_file() {
                    return Some(path);
                }
            }
        }
    }
    None
}

fn set_ea(app: &AppHandle, state: &str) {
    let payload = json!({ "kind": "ea", "state": state });
    *app.state::<Session>().ea.lock().unwrap() = payload.clone();
    let _ = app.emit_to(MAIN_WINDOW, "session", payload);
}

/// EA App'i başlatır; son `EA_START_TIMEOUT` içinde zaten başlattıysak yeniden başlatmaz.
fn spawn_ea_app(app: &AppHandle) -> Result<(), String> {
    let session = app.state::<Session>();
    let mut spawned = session.ea_spawned.lock().unwrap();
    if spawned.is_some_and(|t| t.elapsed() < EA_START_TIMEOUT) {
        return Ok(());
    }
    let Some(path) = ea_launcher_path() else {
        set_ea(app, "missing");
        return Err("EA app not found; make sure it is installed.".into());
    };
    std::process::Command::new(path)
        .spawn()
        .map_err(|e| format!("Couldn't start the EA app: {e}"))?;
    *spawned = Some(Instant::now());
    Ok(())
}

/// EA App kapalıysa başlatır ve yerel API'si hazır olana kadar bekler.
async fn ensure_ea_app(app: &AppHandle) -> Result<(), String> {
    let http = app.state::<LocalHttp>().0.clone();
    match ea_state(&http).await {
        EaState::Ready => {
            set_ea(app, "ready");
            return Ok(());
        }
        EaState::Down => spawn_ea_app(app)?,
        EaState::NotLoggedIn => {}
    }
    set_ea(app, "starting");

    let started = Instant::now();
    let mut api_up_since: Option<Instant> = None;
    while started.elapsed() < EA_START_TIMEOUT {
        tokio::time::sleep(Duration::from_secs(1)).await;
        match ea_state(&http).await {
            EaState::Ready => {
                set_ea(app, "ready");
                return Ok(());
            }
            EaState::NotLoggedIn => {
                let since = *api_up_since.get_or_insert_with(Instant::now);
                if since.elapsed() > EA_LOGIN_GRACE {
                    set_ea(app, "login");
                    return Ok(());
                }
            }
            EaState::Down => {}
        }
    }
    set_ea(app, "timeout");
    Err("The EA app didn’t start in time; open it manually and try again.".into())
}

/* ---------- Battlelog oturum penceresi ---------- */

fn session_host(win: &WebviewWindow) -> Option<String> {
    win.url().ok()?.host_str().map(str::to_owned)
}

fn sync_visibility(app: &AppHandle) {
    let s = app.state::<Session>();
    let want = (s.user_opened.load(Ordering::SeqCst)
        || s.needs_login.load(Ordering::SeqCst)
        || s.attention.load(Ordering::SeqCst))
        // Debug builds only: a test copy started with BL_HIDE_SESSION never shows the sign-in window.
        && !(cfg!(debug_assertions) && std::env::var_os("BL_HIDE_SESSION").is_some());
    let Some(win) = app.get_webview_window(SESSION_WINDOW) else { return };
    let visible = win.is_visible().unwrap_or(false);
    if want && !visible {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    } else if !want && visible {
        let _ = win.hide();
    }
}

fn set_login(app: &AppHandle, payload: Value) {
    *app.state::<Session>().login.lock().unwrap() = payload.clone();
    let _ = app.emit_to(MAIN_WINDOW, "session", payload);
}

/// Sessiz giriş çalışmadıysa pencere EA'nın giriş formunda kalır; o zaman gösteririz.
/// Yönlendirme zincirinde forma kısa süre uğranabildiği için biraz bekleyip yeniden bakarız.
fn watch_ea_signin(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(2500));
        let Some(win) = app.get_webview_window(SESSION_WINDOW) else { return };
        if session_host(&win).as_deref() == Some(EA_SIGNIN_HOST) {
            app.state::<Session>().needs_login.store(true, Ordering::SeqCst);
            set_login(&app, json!({ "kind": "login_required" }));
            sync_visibility(&app);
        }
    });
}

fn create_session_window(app: &AppHandle) -> tauri::Result<()> {
    let nav_app = app.clone();
    let url: Url = format!("{BASE}/").parse().expect("battlelog adresi");
    WebviewWindowBuilder::new(app, SESSION_WINDOW, WebviewUrl::External(url))
        .title("Battlelog oturumu")
        .inner_size(1180.0, 800.0)
        .visible(false)
        .initialization_script(SESSION_JS)
        .on_navigation(move |url| {
            if url.host_str() == Some(EA_SIGNIN_HOST) {
                watch_ea_signin(nav_app.clone());
            }
            true
        })
        .build()?;
    trim_session_webview(app);
    Ok(())
}

/// The hidden Battlelog window only needs the site's scripts (session, joining); its images,
/// videos and fonts are most of its memory. While nobody looks at it those requests are
/// answered with an empty 403, and WebView2 is asked to keep the page's memory low. When the
/// window is shown (sign-in, Battlelog asking something, the user opening it) it loads normally.
fn trim_session_webview(app: &AppHandle) {
    let Some(win) = app.get_webview_window(SESSION_WINDOW) else { return };
    perf::set_memory_low(&win, true);
    let state_app = app.clone();
    let _ = win.with_webview(move |wv| unsafe {
        use webview2_com::Microsoft::Web::WebView2::Win32::*;
        use windows_core::Interface;
        let Ok(core) = wv.controller().CoreWebView2() else { return };
        let blocked = [COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT];
        for ctx in blocked {
            let _ = core.AddWebResourceRequestedFilter(windows_core::w!("*"), ctx);
        }
        let Ok(env) = core.cast::<ICoreWebView2_2>().and_then(|c| c.Environment()) else { return };
        let handler = webview2_com::WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            // Tauri's own filters (IPC) raise this event too: only touch our resource types.
            let mut ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
            args.ResourceContext(&mut ctx)?;
            if !blocked.contains(&ctx) {
                return Ok(());
            }
            let s = state_app.state::<Session>();
            let shown = s.user_opened.load(Ordering::SeqCst) || s.needs_login.load(Ordering::SeqCst) || s.attention.load(Ordering::SeqCst);
            if !shown {
                let resp = env.CreateWebResourceResponse(None::<&windows::Win32::System::Com::IStream>, 403, windows_core::w!("Blocked"), windows_core::w!(""))?;
                args.SetResponse(&resp)?;
            }
            Ok(())
        }));
        let mut token = 0i64;
        let _ = core.add_WebResourceRequested(&handler, &mut token);
    });
}

fn clip(s: Option<String>, max: usize) -> Option<String> {
    s.map(|s| s.chars().take(max).collect())
}

/// Oturum penceresindeki betiğin durum bildirimi. Battlelog sayfasının çağırabildiği
/// tek komut budur (bkz. capabilities/session.json), bu yüzden girdiler kısıtlıdır.
#[tauri::command]
async fn session_report(
    app: AppHandle,
    window: WebviewWindow,
    kind: String,
    state: Option<String>,
    text: Option<String>,
) -> Result<(), String> {
    if window.label() != SESSION_WINDOW {
        return Err("session window only".into());
    }
    let session = app.state::<Session>();
    // Alt çubuğun durumu (ugm) JSON olarak gelir, daha uzun olabilir.
    let limit = if kind == "ugm" { 4000 } else { 300 };
    let payload = json!({ "kind": kind, "state": clip(state, 64), "text": clip(text, limit) });
    match kind.as_str() {
        "logged_in" => {
            session.needs_login.store(false, Ordering::SeqCst);
            set_login(&app, payload);
        }
        "logging_in" | "logged_out" => set_login(&app, payload),
        "avatar" => {
            *session.avatar.lock().unwrap() = payload.clone();
            let _ = app.emit_to(MAIN_WINDOW, "session", payload);
        }
        "expansions" => {
            *session.expansions.lock().unwrap() = payload.clone();
            let _ = app.emit_to(MAIN_WINDOW, "session", payload);
        }
        "attention" => {
            session.attention.store(true, Ordering::SeqCst);
            let _ = app.emit_to(MAIN_WINDOW, "session", payload);
        }
        "attention_clear" => session.attention.store(false, Ordering::SeqCst),
        "ugm" => {
            *session.ugm.lock().unwrap() = payload.clone();
            let _ = app.emit_to(MAIN_WINDOW, "session", payload);
        }
        "join" | "notice" => {
            let _ = app.emit_to(MAIN_WINDOW, "session", payload);
        }
        _ => return Err("bilinmeyen bildirim".into()),
    }
    sync_visibility(&app);
    Ok(())
}

/// Ana pencere açılırken son giriş ve EA App durumunu sorar (olaylar kaçırılmış olabilir).
#[tauri::command]
fn session_state(session: State<'_, Session>) -> Vec<Value> {
    vec![
        session.login.lock().unwrap().clone(),
        session.expansions.lock().unwrap().clone(),
        session.ugm.lock().unwrap().clone(),
        session.avatar.lock().unwrap().clone(),
        session.ea.lock().unwrap().clone(),
    ]
}

/// Sunucuya katılma, gizli oturum penceresinde Battlelog'un kendi akışıyla yapılır:
/// slot rezervasyonu, giriş belirteci ve EA App üzerinden oyunun başlatılması.
/// Players actually connected, from each server's roster. Some servers inflate the player
/// count Battlelog lists (`slots`) to climb the list; the roster on the server page is real.
#[tauri::command]
async fn real_player_counts(http: State<'_, Http>, guids: Vec<String>) -> Result<HashMap<String, usize>, String> {
    let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(6));
    let tasks: Vec<_> = guids
        .into_iter()
        .filter(|g| check_guid(g).is_ok())
        .take(100)
        .map(|g| {
            let (http, sem) = (http.0.clone(), sem.clone());
            tauri::async_runtime::spawn(async move {
                let _permit = sem.acquire_owned().await.ok()?;
                let body = get_json(&http, &format!("{BASE}/servers/show/pc/{g}/"), true).await.ok()?;
                let n = body["context"]["players"].as_array()?.len();
                Some((g, n))
            })
        })
        .collect();
    let mut out = HashMap::new();
    for t in tasks {
        if let Ok(Some((g, n))) = t.await {
            out.insert(g, n);
        }
    }
    Ok(out)
}

#[tauri::command]
async fn join_server(
    app: AppHandle,
    http: State<'_, Http>,
    guid: String,
    password: Option<String>,
    friend_persona_id: Option<String>,
    game_dir: Option<String>,
) -> Result<Option<String>, String> {
    check_guid(&guid)?;
    // Arkadaşın yanına katılırken onun persona kimliği verilir (aynı takım/manga).
    let friend = match friend_persona_id {
        Some(id) if !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()) => format!("'{id}'"),
        Some(_) => return Err("Invalid friend id".into()),
        None => "null".into(),
    };
    if password.as_ref().is_some_and(|p| p.chars().count() > 64) {
        return Err("Password too long".into());
    }
    let win = app
        .get_webview_window(SESSION_WINDOW)
        .ok_or("Battlelog session not ready")?;
    if session_host(&win).as_deref() != Some(BATTLELOG_HOST) {
        app.state::<Session>().user_opened.store(true, Ordering::SeqCst);
        sync_visibility(&app);
        return Err("Sign in to Battlelog first; the session window was opened.".into());
    }
    // hudfix off for PunkBuster servers (the game doesn't start with it there), on otherwise.
    let note = tools::hudfix_for_server(&app, &http.0, &guid, &game_dir).await?;
    ensure_ea_app(&app).await?;
    // guid yalnızca onaltılık rakam ve tire içerir (check_guid); şifre JSON dizgesi olarak gömülür.
    let password = serde_json::to_string(&password).map_err(|e| e.to_string())?;
    win.eval(&format!(
        "window.__blJoin ? window.__blJoin('{guid}', {password}, {friend}) : (location.href = '{BASE}/#bljoin={guid}')"
    ))
    .map_err(|e| e.to_string())?;
    Ok(note)
}

/// Görünmez konsol penceresiyle bir Windows komutu çalıştırır.
fn run_hidden(program: &str, args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

/// Whether a process with this exe name is running.
fn process_running(exe: &str) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("IMAGENAME eq {exe}"), "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains(&exe.to_ascii_lowercase()))
}

/// Whether the game (or the EA launcher starting it) is running; used by the join watchdog.
#[tauri::command]
async fn game_starting() -> bool {
    tauri::async_runtime::spawn_blocking(|| ["bf3.exe", "BF3WebHelper.exe", "EASteamLauncher.exe"].iter().any(|e| process_running(e)))
        .await
        .unwrap_or(false)
}

/// "You are already running another Battlelog game" hatasının otomatik düzeltmesi.
/// Bu hata EA App'te takılı kalan bir başlatma isteğinden ya da arkada asılı kalan
/// bir oyun sürecinden gelir. Önce oyun süreçleri ve başlatma isteği temizlenir;
/// `restart_ea` verilirse EA App de kapatılıp yeniden açılır.
#[tauri::command]
async fn fix_another_game(app: AppHandle, restart_ea: bool) -> Result<Vec<String>, String> {
    let mut done = Vec::new();
    // Asılı kalmış Battlefield süreçleri (oyun gerçekten açıksa da kapanır; hata zaten onu söylüyor)
    for exe in ["bf3.exe", "bf4.exe", "bfh.exe", "BF3WebHelper.exe"] {
        if run_hidden("taskkill", &["/F", "/T", "/IM", exe]) {
            done.push(format!("{exe} closed"));
        }
    }
    // The EA app's Steam launcher stays alive a few seconds after the game exits and ignores
    // new launch requests until it has shut down; a join sent before that hangs at "Initializing".
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline && ["EASteamLauncher.exe", "bf3.exe", "BF3WebHelper.exe"].iter().any(|e| process_running(e)) {
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    // Battlelog'un kendi "oyunu kapat" çağrısı (EA App'in yardımcı servisi)
    let http = app.state::<LocalHttp>().0.clone();
    let _ = http
        .get("http://127.0.0.1:4219/killgame")
        .header("Origin", format!("https://{BATTLELOG_HOST}"))
        .timeout(Duration::from_secs(2))
        .send()
        .await;
    if restart_ea {
        set_ea(&app, "restarting");
        run_hidden("taskkill", &["/F", "/T", "/IM", "EADesktop.exe"]);
        tokio::time::sleep(Duration::from_secs(3)).await;
        *app.state::<Session>().ea_spawned.lock().unwrap() = None;
        ensure_ea_app(&app).await?;
        done.push("EA app restarted".into());
    }
    // Battlelog'un hatada kalan katılma durumunu sıfırla
    if let Some(win) = app.get_webview_window(SESSION_WINDOW) {
        let _ = win.eval(
            "(function () { try { var r = document.getElementById('ugm-reset'); if (r) r.click();              if (window.unifiedgamemanager) unifiedgamemanager.resetUgm();              if (window.gamemanager && gamemanager.clearLaunchState) gamemanager.clearLaunchState(2); } catch (e) {} })()",
        );
    }
    Ok(done)
}

/// Kampanyayı başlatır / kaldığı yerden sürdürür (sitedeki "Play campaign").
#[tauri::command]
async fn start_campaign(app: AppHandle) -> Result<(), String> {
    let win = app.get_webview_window(SESSION_WINDOW).ok_or("Battlelog session not ready")?;
    ensure_ea_app(&app).await?;
    win.eval("window.__blCampaign && window.__blCampaign()").map_err(|e| e.to_string())
}

/// Herkese açık co-op eşleşmesi başlatır. level: "any" ya da COOP_00x; difficulty: EASY/NORMAL/HARD.
#[tauri::command]
async fn start_coop(app: AppHandle, level: String, difficulty: String) -> Result<(), String> {
    if level != "any" && !bridge::COOP_MISSIONS.contains(&level.as_str()) {
        return Err("Invalid mission".into());
    }
    if !["EASY", "NORMAL", "HARD"].contains(&difficulty.as_str()) {
        return Err("Invalid difficulty".into());
    }
    let win = app.get_webview_window(SESSION_WINDOW).ok_or("Battlelog session not ready")?;
    ensure_ea_app(&app).await?;
    // Değerler yukarıda sabit listelerle denetlendi.
    win.eval(&format!("window.__blCoop && window.__blCoop('{level}', '{difficulty}')"))
        .map_err(|e| e.to_string())
}

/// Alt çubuktaki düğmeler: Battlelog'un kendi çubuğundaki aynı düğmeye tıklar.
#[tauri::command]
async fn ugm_action(app: AppHandle, action: String) -> Result<(), String> {
    let id = match action.as_str() {
        "close" => "ugm-close",
        "reset" => "ugm-reset",
        "reconnect" => "ugm-reconnect",
        "goto_game" => "ugm-launch-game",
        "leave_queue" => "ugm-leave-queue",
        _ => return Err("Unknown action".into()),
    };
    let win = app.get_webview_window(SESSION_WINDOW).ok_or("Battlelog session not ready")?;
    win.eval(&format!("(function () {{ var b = document.getElementById('{id}'); if (b) b.click(); }})()"))
        .map_err(|e| e.to_string())
}

/// Dolu sunucu için girilen sıradan çıkar.
#[tauri::command]
async fn leave_queue(app: AppHandle) -> Result<(), String> {
    let win = app
        .get_webview_window(SESSION_WINDOW)
        .ok_or("Battlelog session not ready")?;
    win.eval("window.__blLeaveQueue && window.__blLeaveQueue()")
        .map_err(|e| e.to_string())
}

/// Komut `async` olmalı: Windows'ta eşzamanlı komuttan pencere işlemleri kilitlenebilir.
#[tauri::command]
async fn open_battlelog(app: AppHandle) -> Result<(), String> {
    if app.get_webview_window(SESSION_WINDOW).is_none() {
        create_session_window(&app).map_err(|e| e.to_string())?;
    }
    app.state::<Session>().user_opened.store(true, Ordering::SeqCst);
    sync_visibility(&app);
    Ok(())
}

fn main() {
    // Started by Steam ("Play" or a game start through Steam): see steam.rs.
    if let Some(code) = steam::handle_args() {
        std::process::exit(code);
    }
    // WebView2 switches from the saved settings (no GPU process by default): see perf.rs.
    perf::apply_browser_args();
    let http = reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) BLLauncher/0.1")
        .timeout(Duration::from_secs(15))
        .build()
        .expect("http istemcisi");

    let mut builder = tauri::Builder::default();
    // A second start (e.g. "Play" in Steam while the launcher is open) brings this one forward.
    // Debug test copies started with BL_HIDE_SESSION may run next to the user's launcher.
    if !(cfg!(debug_assertions) && std::env::var_os("BL_HIDE_SESSION").is_some()) {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window(MAIN_WINDOW) {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }));
    }
    builder
        .register_asynchronous_uri_scheme_protocol(imgcache::SCHEME, |ctx, request, responder| {
            imgcache::handle(ctx.app_handle(), request, responder)
        })
        .manage(Http(http))
        .manage(LocalHttp(
            reqwest::Client::builder().no_proxy().build().expect("yerel http istemcisi"),
        ))
        .manage(Session::default())
        .manage(bridge::Bridge::default())
        .manage(vu::Vu::default())
        .setup(|app| {
            create_session_window(app.handle())?;
            // EA App'i baştan açarız ki ilk katılmada beklenmesin.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let _ = ensure_ea_app(&handle).await;
            });
            Ok(())
        })
        .on_window_event(|window, event| match (window.label(), event) {
            // Oturum penceresi kapatılmaz, gizlenir; böylece giriş açık kalır.
            (SESSION_WINDOW, WindowEvent::CloseRequested { api, .. }) => {
                api.prevent_close();
                let session = window.state::<Session>();
                session.user_opened.store(false, Ordering::SeqCst);
                session.needs_login.store(false, Ordering::SeqCst);
                session.attention.store(false, Ordering::SeqCst);
                let _ = window.hide();
            }
            // Gizli pencere uygulamayı açık tutmasın.
            // Minimized: let WebView2 drop caches; back to normal when restored.
            (MAIN_WINDOW, WindowEvent::Resized(_)) => {
                if let Some(w) = window.app_handle().get_webview_window(MAIN_WINDOW) {
                    perf::set_memory_low(&w, w.is_minimized().unwrap_or(false));
                }
            }
            (MAIN_WINDOW, WindowEvent::Destroyed) => {
                // A private server / Steam tunnel never outlives the launcher.
                window.state::<vu::Vu>().stop_all();
                window.app_handle().exit(0)
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            list_servers,
            server_regions,
            static_prefix,
            server_detail,
            real_player_counts,
            ping_servers,
            join_server,
            leave_queue,
            ugm_action,
            start_campaign,
            start_coop,
            bridge::coop_missions,
            bridge::search_players,
            bridge::user_personas,
            imgcache::image_cache_info,
            imgcache::clear_image_cache,
            fix_another_game,
            game_starting,
            open_battlelog,
            session_state,
            session_report,
            bridge::session_reply,
            bridge::favourite_servers,
            bridge::history_servers,
            bridge::toggle_favourite,
            bridge::friends,
            bridge::friend_action,
            stats::soldier_overview,
            stats::soldier_weapons,
            stats::soldier_vehicles,
            stats::soldier_unlocks,
            stats::soldier_awards,
            stats::soldier_assignments,
            stats::soldier_dogtags,
            stats::soldier_loadout,
            bridge::save_dogtags,
            bridge::use_loadout,
            bridge::game_activity,
            stats::bf3_strings,
            tools::game_tools_status,
            tools::hudfix_latest,
            tools::hudfix_install,
            tools::hudfix_uninstall,
            tools::hudfix_prepare,
            tools::fix_ea_license,
            vu::vu_status,
            vu::vu_host_start,
            vu::vu_set_guid,
            vu::vu_host_stop,
            vu::vu_friends,
            vu::vu_public_servers,
            bots::vu_bots_status,
            steam::steam_launch_status,
            perf::perf_settings,
            perf::set_hardware_acceleration,
            steam::steam_launch_setup,
            bots::vu_bots_install,
            vu::vu_join,
            vu::vu_join_stop,
            vu::vu_join_own,
            vu::vu_open_instance,
            tools::pb_install,
            tools::pb_setup,
            tools::open_game_folder
        ])
        .run(tauri::generate_context!())
        .expect("failed to start the app");
}
