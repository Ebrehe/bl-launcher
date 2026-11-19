//! Kullanıcının Battlelog oturumuyla yapılan istekler.
//!
//! Oturum çerezleri yalnızca gizli Battlelog penceresinde bulunur, bu yüzden istek o
//! sayfanın içinden (`session.js` içindeki `__blFetch`) yapılır ve yanıt `session_reply`
//! komutuyla buraya döner. Favoriler, geçmiş ve giriş gerektiren diğer bölümler bunu kullanır.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tokio::sync::oneshot;

use crate::{check_guid, session_host, BATTLELOG_HOST, SESSION_WINDOW};

const TIMEOUT: Duration = Duration::from_secs(20);
const NOT_READY: &str = "Battlelog session not ready; try again once signed in.";

type Reply = Result<Value, String>;

#[derive(Default)]
pub struct Bridge {
    next: AtomicU64,
    pending: Mutex<HashMap<u64, oneshot::Sender<Reply>>>,
}

/// Yalnızca Battlelog'un BF3 bölümündeki sade yollara izin verilir.
fn safe_path(path: &str) -> bool {
    path.starts_with("/bf3/")
        && path.len() < 200
        && path.chars().all(|c| c.is_ascii_alphanumeric() || "/_-".contains(c))
}

/// Oturum penceresinde bir Battlelog isteği yapar ve JSON yanıtını döndürür.
/// POST isteklerine Battlelog'un `post-check-sum` alanını sayfadaki betik ekler.
pub async fn call(app: &AppHandle, method: &str, path: &str, form: &[(&str, &str)]) -> Reply {
    if !safe_path(path) {
        return Err("Invalid Battlelog path".into());
    }
    let win = app.get_webview_window(SESSION_WINDOW).ok_or(NOT_READY)?;
    if session_host(&win).as_deref() != Some(BATTLELOG_HOST) {
        return Err(NOT_READY.into());
    }

    let bridge = app.state::<Bridge>();
    let id = bridge.next.fetch_add(1, Ordering::SeqCst);
    let (tx, rx) = oneshot::channel();
    bridge.pending.lock().unwrap().insert(id, tx);

    let form: HashMap<&str, &str> = form.iter().copied().collect();
    // Argümanlar JSON olarak gömülür; yol yukarıda denetlendi.
    let args = json!([id, method, path, form]).to_string();
    let script = format!(
        "(function (a) {{ if (window.__blFetch) window.__blFetch.apply(null, a); \
         else window.__TAURI_INTERNALS__.invoke('session_reply', \
         {{ id: a[0], ok: false, status: 0, body: 'not_ready' }}); }})({args})"
    );
    if let Err(e) = win.eval(&script) {
        bridge.pending.lock().unwrap().remove(&id);
        return Err(e.to_string());
    }

    match tokio::time::timeout(TIMEOUT, rx).await {
        Ok(Ok(reply)) => reply,
        _ => {
            bridge.pending.lock().unwrap().remove(&id);
            Err("Battlelog didn't answer in time".into())
        }
    }
}

/// Oturum penceresindeki betiğin yanıtı. Yalnızca o pencere çağırabilir.
#[tauri::command]
pub fn session_reply(
    window: WebviewWindow,
    bridge: State<'_, Bridge>,
    id: u64,
    ok: bool,
    status: u16,
    body: String,
) -> Result<(), String> {
    if window.label() != SESSION_WINDOW {
        return Err("session window only".into());
    }
    let Some(tx) = bridge.pending.lock().unwrap().remove(&id) else {
        return Ok(()); // zaman aşımına uğramış istek
    };
    let reply = match body.as_str() {
        "not_ready" | "not_logged_in" => Err(NOT_READY.into()),
        _ if !ok => Err(format!("Battlelog returned {status}")),
        // Form gönderimleri JSON yerine sayfa döndürür; başarılıysa içerik önemli değil.
        _ => Ok(serde_json::from_str(&body).unwrap_or(Value::Null)),
    };
    let _ = tx.send(reply);
    Ok(())
}

/// Battlelog sayfasının veri kısmı (`context`).
async fn page_context(app: &AppHandle, path: &str) -> Reply {
    let body = call(app, "GET", path, &[]).await?;
    body.get("context")
        .cloned()
        .ok_or_else(|| "Battlelog's reply has no data".to_string())
}

async fn server_list(app: &AppHandle, path: &str) -> Reply {
    let ctx = page_context(app, path).await?;
    Ok(ctx.get("servers").cloned().unwrap_or_else(|| json!([])))
}

/// Hesaba kayıtlı favori sunucular (sitedeki "Favorites" sekmesi).
#[tauri::command]
pub async fn favourite_servers(app: AppHandle) -> Reply {
    server_list(&app, "/bf3/servers/favourites/pc/").await
}

/// Son oynanan sunucular (sitedeki "History" sekmesi).
#[tauri::command]
pub async fn history_servers(app: AppHandle) -> Reply {
    server_list(&app, "/bf3/servers/history/pc/").await
}

/// Sunucuyu favorilere ekler ya da çıkarır; yeni durumu döndürür (true = favoride).
#[tauri::command]
pub async fn toggle_favourite(app: AppHandle, guid: String) -> Result<bool, String> {
    check_guid(&guid)?;
    let body = call(
        &app,
        "POST",
        "/bf3/gameserverbookmark/toggleFavourite/",
        &[("guid", &guid)],
    )
    .await?;
    match body.get("message").and_then(Value::as_str) {
        Some("GAMESERVERBOOKMARK_ADDED") => Ok(true),
        Some("GAMESERVERBOOKMARK_REMOVED") => Ok(false),
        _ => Err("Couldn't update the favourite, try again.".into()),
    }
}

/* ---------- arkadaşlar ---------- */

fn check_numeric_id(id: &str) -> Result<(), String> {
    if !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()) {
        Ok(())
    } else {
        Err("Invalid user id".into())
    }
}

/// Arkadaş listesi (varlık bilgisiyle) ve gelen arkadaşlık istekleri.
/// Battlelog'un sağdaki arkadaş panelini dolduran yanıt; sohbet kısmı kullanılmaz.
#[tauri::command]
pub async fn friends(app: AppHandle) -> Reply {
    let body = call(&app, "GET", "/bf3/comcenter/initComcenter/", &[]).await?;
    let ctx = body
        .pointer("/data/context")
        .ok_or("Battlelog's reply has no friends list")?;
    Ok(json!({
        "friends": ctx.get("friendscomcenter").cloned().unwrap_or_else(|| json!([])),
        "requests": ctx.get("friendrequests").cloned().unwrap_or_else(|| json!([])),
    }))
}

/// Arkadaşlık isteğini kabul et / reddet ya da arkadaşlıktan çıkar.
#[tauri::command]
pub async fn friend_action(app: AppHandle, action: String, user_id: String) -> Result<(), String> {
    check_numeric_id(&user_id)?;
    let verb = match action.as_str() {
        "accept" => "acceptFriendship",
        "decline" => "declineFriendship",
        "remove" => "removeFriend",
        _ => return Err("Unknown action".into()),
    };
    call(&app, "POST", &format!("/bf3/friend/{verb}/{user_id}/"), &[]).await?;
    Ok(())
}

/* ---------- künyeler, loadout, oyun etkinliği ---------- */

fn check_persona_name(name: &str) -> Result<(), String> {
    let ok = !name.is_empty() && name.len() <= 32 && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c));
    if ok { Ok(()) } else { Err("Invalid soldier name".into()) }
}

/// Takılı sol (basic) ve sağ (advanced) künyeyi değiştirir (sitedeki profil düzenleme formu).
#[tauri::command]
pub async fn save_dogtags(
    app: AppHandle,
    persona_id: String,
    persona_name: String,
    clan_tag: String,
    basic: u32,
    advanced: u32,
) -> Result<(), String> {
    check_numeric_id(&persona_id)?;
    check_persona_name(&persona_name)?;
    if clan_tag.len() > 4 || !clan_tag.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("Invalid clan tag".into());
    }
    let (basic, advanced) = (basic.to_string(), advanced.to_string());
    call(
        &app,
        "POST",
        "/bf3/user/savedogtag/",
        &[
            ("personaId", &persona_id),
            ("platform", "pc"),
            ("tag", &clan_tag),
            ("persona", &persona_name),
            ("basic", &basic),
            ("advanced", &advanced),
        ],
    )
    .await?;
    Ok(())
}

/// Loadout'u uygular (sitedeki "Use this loadout"). `loadout` Battlelog'un
/// { items: { kits }, accessories, vehicles } biçimindeki JSON'u.
#[tauri::command]
pub async fn use_loadout(app: AppHandle, loadout: Value) -> Result<(), String> {
    let ok = loadout.get("items").and_then(|i| i.get("kits")).is_some_and(Value::is_object)
        && loadout.get("accessories").is_some_and(Value::is_object)
        && loadout.get("vehicles").is_some_and(Value::is_object);
    let text = loadout.to_string();
    if !ok || text.len() > 200_000 {
        return Err("Invalid loadout".into());
    }
    let body = call(&app, "POST", "/bf3/soldier/loadout/use/", &[("loadout", &text)]).await?;
    if body.get("type").and_then(Value::as_str) == Some("error") {
        return Err("Battlelog rejected the loadout".into());
    }
    Ok(())
}

/// Askerin oyun etkinliği (sitedeki "Game Activity").
#[tauri::command]
pub async fn game_activity(app: AppHandle, persona_id: String, persona_name: String) -> Reply {
    check_numeric_id(&persona_id)?;
    check_persona_name(&persona_name)?;
    let ctx = page_context(&app, &format!("/bf3/soldier/{persona_name}/activity/{persona_id}/pc/")).await?;
    Ok(ctx.get("activitystream").cloned().unwrap_or_else(|| json!([])))
}

/* ---------- co-op ---------- */

/// BF3'ün 6 co-op görevi (Battlelog'un coop.coopmissions tablosu).
pub const COOP_MISSIONS: &[&str] = &["COOP_002", "COOP_003", "COOP_006", "COOP_007", "COOP_009", "COOP_010"];

/// Co-op görevleri: hangileri açık, hangi zorluklarda bitirilmiş, arkadaş sıralaması.
#[tauri::command]
pub async fn coop_missions(app: AppHandle, persona_id: String) -> Reply {
    check_numeric_id(&persona_id)?;
    let unlocked = call(&app, "GET", &format!("/bf3/coop/unlockedmissions/{persona_id}"), &[])
        .await
        .ok()
        .and_then(|b| b.pointer("/data/unlockedMissions").cloned())
        .unwrap_or(Value::Null);
    let mut missions = serde_json::Map::new();
    for id in COOP_MISSIONS {
        let data = call(&app, "GET", &format!("/bf3/coop/getMissionData/{persona_id}/{id}/"), &[])
            .await
            .ok()
            .and_then(|b| b.get("data").cloned())
            .unwrap_or(Value::Null);
        let board: Vec<Value> = data
            .get("friendsLeaderboard")
            .and_then(Value::as_array)
            .map(|l| {
                l.iter()
                    .take(10)
                    .map(|e| json!({ "name": e.pointer("/persona/personaName"), "clanTag": e.pointer("/persona/clanTag"), "score": e.get("score") }))
                    .collect()
            })
            .unwrap_or_default();
        missions.insert(
            id.to_string(),
            json!({ "completed": data.get("completedDifficulties"), "leaderboard": board }),
        );
    }
    Ok(json!({ "unlocked": unlocked, "missions": missions }))
}

/* ---------- player search and profiles ---------- */

/// Whether a Battlelog persona is a PC Battlefield 3 soldier (`games` = {platform: game bitmask}).
fn is_pc_bf3(p: &Value) -> bool {
    let pc = p.get("namespace").and_then(Value::as_str) == Some("cem_ea_id");
    let mask = p
        .pointer("/games/1")
        .and_then(|v| v.as_str().map(|s| s.parse::<u64>().unwrap_or(0)).or_else(|| v.as_u64()))
        .unwrap_or(0);
    pc && mask & 2 != 0
}

fn persona_summary(p: &Value) -> Value {
    json!({
        "personaId": p.get("personaId"),
        "personaName": p.get("personaName"),
        "clanTag": p.get("clanTag"),
        "username": p.pointer("/user/username"),
        "userId": p.get("userId").or_else(|| p.pointer("/user/userId")),
        "gravatarMd5": p.pointer("/user/gravatarMd5"),
        "presence": p.pointer("/user/presence"),
    })
}

fn check_search_text(q: &str) -> Result<(), String> {
    let ok = !q.trim().is_empty() && q.len() <= 32 && q.chars().all(|c| c.is_ascii_alphanumeric() || " _-.".contains(c));
    if ok { Ok(()) } else { Err("Invalid search text".into()) }
}

/// Finds Battlefield 3 PC soldiers by name (Battlelog's "Find soldiers by name").
#[tauri::command]
pub async fn search_players(app: AppHandle, query: String) -> Reply {
    check_search_text(&query)?;
    let body = call(&app, "POST", "/bf3/search/getMatches/", &[("name", query.trim())]).await?;
    let list: Vec<Value> = body
        .pointer("/data/matches")
        .and_then(Value::as_array)
        .map(|m| m.iter().filter(|p| is_pc_bf3(p)).map(persona_summary).collect())
        .unwrap_or_default();
    Ok(json!(list))
}

/// BF3 PC soldiers of a Battlelog user (used to open a friend's soldier page).
#[tauri::command]
pub async fn user_personas(app: AppHandle, username: String) -> Reply {
    check_search_text(&username)?;
    if username.contains(' ') {
        return Err("Invalid user name".into());
    }
    let ctx = page_context(&app, &format!("/bf3/user/{username}/")).await?;
    let list: Vec<Value> = ctx
        .get("profilePersonas")
        .and_then(Value::as_array)
        .map(|m| m.iter().filter(|p| is_pc_bf3(p)).map(persona_summary).collect())
        .unwrap_or_default();
    Ok(json!(list))
}
