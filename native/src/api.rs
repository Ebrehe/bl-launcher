//! Public Battlelog data (no session needed) and the CDN prefix for images.

use serde_json::Value;

use crate::session::BASE;

#[derive(Clone, Debug, Default)]
pub struct Server {
    pub guid: String,
    pub name: String,
    pub map: String,
    pub mode: u32,
    pub players: u32,
    pub max: u32,
    pub queue: u32,
    pub country: String,
    pub punkbuster: bool,
    pub ranked: bool,
    pub preset: u32,
    pub password: bool,
    /// Battlelog expansion id (0 = base game, 512 Back to Karkand, …)
    pub expansion: u32,
    pub ip: String,
    pub port: u32,
}

fn get_json(http: &reqwest::blocking::Client, url: &str, ajax_nav: bool) -> Result<Value, String> {
    let mut req = http.get(url).header("X-Requested-With", "XMLHttpRequest");
    if ajax_nav {
        req = req.header("X-AjaxNavigation", "1");
    }
    req.send()
        .and_then(|r| r.json())
        .map_err(|e| format!("Couldn't reach Battlelog: {e}"))
}

fn num(v: &Value) -> u32 {
    v.as_u64()
        .map(|n| n as u32)
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        .unwrap_or(0)
}

fn truthy(v: &Value) -> bool {
    v.as_bool().unwrap_or_else(|| num(v) != 0)
}

fn parse_server(s: &Value) -> Server {
    Server {
        guid: s["guid"].as_str().unwrap_or_default().to_string(),
        name: s["name"].as_str().unwrap_or_default().to_string(),
        map: s["map"].as_str().unwrap_or_default().to_string(),
        mode: num(&s["mapMode"]),
        players: num(&s["slots"]["2"]["current"]),
        max: num(&s["slots"]["2"]["max"]),
        queue: num(&s["slots"]["1"]["current"]),
        country: s["country"].as_str().unwrap_or_default().to_string(),
        punkbuster: truthy(&s["punkbuster"]),
        ranked: truthy(&s["ranked"]),
        preset: num(&s["preset"]),
        password: truthy(&s["hasPassword"]),
        expansion: num(&s["gameExpansion"]),
        ip: s["ip"].as_str().unwrap_or_default().to_string(),
        port: num(&s["port"]),
    }
}

fn parse_list(list: &[Value]) -> Vec<Server> {
    list.iter()
        .map(parse_server)
        .filter(|s| !s.guid.is_empty())
        .collect()
}

/// The server browser with a filter query (filters.rs), up to 60 servers like Battlelog.
pub fn servers(http: &reqwest::blocking::Client, query: &str) -> Result<Vec<Server>, String> {
    let url = format!("{BASE}/bf3/servers/getAutoBrowseServers/?offset=0&count=60&{query}");
    let v = get_json(http, &url, false)?;
    Ok(parse_list(
        v["data"]
            .as_array()
            .ok_or("Battlelog returned no server list")?,
    ))
}

/// Region id → country codes for the region filter.
pub fn regions(http: &reqwest::blocking::Client) -> std::collections::BTreeMap<u32, Vec<String>> {
    let v = get_json(
        http,
        &format!("{BASE}/bf3/servers/getServerRegions/pc/"),
        false,
    )
    .unwrap_or(Value::Null);
    v["message"]
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, list)| {
                    Some((
                        k.parse().ok()?,
                        list.as_array()?
                            .iter()
                            .filter_map(|c| c.as_str().map(String::from))
                            .collect(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Favourites or history (needs the session): `kind` is "favourites" or "history".
pub fn session_servers(
    http: &reqwest::blocking::Client,
    cookie: &str,
    kind: &str,
) -> Result<Vec<Server>, String> {
    let v: Value = http
        .get(format!("{BASE}/bf3/servers/{kind}/pc/"))
        .header("Cookie", cookie)
        .header("X-Requested-With", "XMLHttpRequest")
        .header("X-AjaxNavigation", "1")
        .send()
        .and_then(|r| r.json())
        .map_err(|e| format!("Couldn't reach Battlelog: {e}"))?;
    let ctx = &v["context"];
    let list = [
        "servers",
        "favouriteServers",
        "historyServers",
        "serverList",
    ]
    .iter()
    .find_map(|k| ctx[*k].as_array())
    .cloned()
    .unwrap_or_default();
    Ok(parse_list(&list))
}

#[derive(Clone, Debug, Default)]
pub struct RosterLine {
    pub persona_id: String,
    pub name: String,
    pub clan: String,
}

#[derive(Clone, Debug, Default)]
pub struct Detail {
    pub message: String,
    pub desc: String,
    /// (map, mode)
    pub rotation: Vec<(String, u32)>,
    pub players: Vec<RosterLine>,
}

/// Text of a bit of Battlelog HTML (server messages can contain tags and entities).
pub fn plain_text(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&nbsp;", " ").trim().to_string()
}

/// Server page: message, description, map rotation and the players connected.
pub fn server_detail(http: &reqwest::blocking::Client, guid: &str) -> Result<Detail, String> {
    if guid.is_empty() || !guid.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Err("Invalid server id".into());
    }
    let v = get_json(http, &format!("{BASE}/bf3/servers/show/pc/{guid}/"), true)?;
    let srv = &v["context"]["server"];
    let ext = &srv["extendedInfo"];
    let id = |x: &Value| x.as_str().map(String::from).or_else(|| x.as_u64().map(|n| n.to_string())).unwrap_or_default();
    Ok(Detail {
        message: plain_text(ext["message"].as_str().unwrap_or("")),
        desc: plain_text(ext["desc"].as_str().unwrap_or("")),
        rotation: srv["maps"]["maps"].as_array().map(|l| l.iter().map(|m| (m["map"].as_str().unwrap_or("").to_string(), num(&m["mapMode"]))).collect()).unwrap_or_default(),
        players: v["context"]["players"]
            .as_array()
            .map(|l| {
                let mut list: Vec<RosterLine> = l
                    .iter()
                    .map(|p| {
                        let pe = &p["persona"];
                        RosterLine {
                            persona_id: if p["personaId"].is_null() { id(&pe["personaId"]) } else { id(&p["personaId"]) },
                            name: pe["personaName"].as_str().or(pe["user"]["username"].as_str()).unwrap_or("—").to_string(),
                            clan: pe["clanTag"].as_str().unwrap_or("").to_string(),
                        }
                    })
                    .collect();
                // Alphabetical by soldier name (clan tags left out), case-insensitive.
                list.sort_by_key(|p| p.name.to_lowercase());
                list
            })
            .unwrap_or_default(),
    })
}

/// Every server bflist.io sees for a game ("bf3", "vu"): live players with team, score,
/// kills, deaths and ping, which Battlelog no longer gives for BF3. bflist can't query every
/// server, so some are missing. Pages are a ~90 s snapshot, fetched all at once
/// (`cursor` + `after` = the last server's ip:port).
pub fn bflist_servers(game: &str) -> Result<Vec<Value>, String> {
    let http = reqwest::blocking::Client::builder()
        .user_agent(format!("BL-Launcher/{}", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let mut out: Vec<Value> = Vec::new();
    let mut next: Option<(String, String)> = None;
    for _ in 0..20 {
        let mut req = http.get(format!("https://api.bflist.io/v2/{game}/servers")).query(&[("perPage", "100")]);
        if let Some((cursor, after)) = &next {
            req = req.query(&[("cursor", cursor.as_str()), ("after", after.as_str())]);
        }
        let r = req.send().map_err(|e| format!("Couldn't reach bflist.io: {e}"))?;
        if !r.status().is_success() {
            return Err(format!("bflist.io answered {}", r.status()));
        }
        let v: Value = r.json().map_err(|e| e.to_string())?;
        let page = v["servers"].as_array().cloned().unwrap_or_default();
        let last = page.last().map(|s| format!("{}:{}", s["ip"].as_str().unwrap_or(""), s["port"].as_u64().unwrap_or(0)));
        out.extend(page);
        match (v["hasMore"].as_bool(), v["cursor"].as_str(), last) {
            (Some(true), Some(c), Some(l)) => next = Some((c.to_string(), l)),
            _ => break,
        }
    }
    Ok(out)
}

/// Players and servers bflist.io sees for a game right now, and the share of known servers it
/// can see (`coverage`, 0..1).
pub fn bflist_livestats(game: &str) -> Option<(u64, u64, f64)> {
    let v: Value = reqwest::blocking::Client::builder()
        .user_agent(format!("BL-Launcher/{}", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .ok()?
        .get(format!("https://api.bflist.io/v2/{game}/livestats"))
        .send()
        .ok()?
        .json()
        .ok()?;
    Some((v["players"].as_u64()?, v["servers"].as_u64()?, v["coverage"].as_f64().unwrap_or(1.0)))
}

/// ICMP round trip in ms (None: no reply).
pub fn ping(ip: &str) -> Option<u32> {
    let addr: std::net::IpAddr = ip.parse().ok()?;
    let opts = ping_rs::PingOptions { ttl: 128, dont_fragment: true };
    ping_rs::send_ping(&addr, std::time::Duration::from_millis(1200), &[0u8; 16], Some(&opts)).ok().map(|r| r.rtt)
}

pub fn expansion_name(id: u32) -> &'static str {
    match id {
        512 => "Back to Karkand",
        1024 => "Premium",
        2048 => "Close Quarters",
        4096 => "Armored Kill",
        8192 => "Aftermath",
        16384 => "End Game",
        _ => "Battlefield 3",
    }
}

/// Small pack badge (e.g. "CQ") shown next to server names; the base game has none.
pub fn expansion_tag(prefix: &str, id: u32) -> Option<String> {
    (id > 0).then(|| format!("{prefix}/public/common/tags/expansion/{id}.gif"))
}

/// The pack's logo (filter panel, assignment headings).
pub fn expansion_logo(prefix: &str, id: u32) -> String {
    if id == 1024 {
        format!("{prefix}/public/base/shared/header-menu-premium.png")
    } else {
        format!("{prefix}/public/serverguide/bf3/filter-{id}.png")
    }
}

/// Players actually connected (the roster on the server page; some servers inflate the list's count).
pub fn real_players(http: &reqwest::blocking::Client, guid: &str) -> Option<u32> {
    let v = get_json(http, &format!("{BASE}/bf3/servers/show/pc/{guid}/"), true).ok()?;
    v["context"]["players"].as_array().map(|p| p.len() as u32)
}

pub fn static_prefix(http: &reqwest::blocking::Client) -> String {
    const FALLBACK: &str = "https://cdn.battlelog.com/bl-cdn/cdnprefix/develop-20260605";
    let Ok(v) = get_json(http, &format!("{BASE}/bf3/servers/"), true) else {
        return FALLBACK.into();
    };
    let p = v
        .pointer("/globalContext/staticPrefix")
        .and_then(Value::as_str)
        .unwrap_or("");
    let safe = p.starts_with("//cdn.battlelog.com/")
        && p.len() < 200
        && p.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c));
    if safe {
        format!("https:{p}")
    } else {
        FALLBACK.into()
    }
}

pub fn map_image(prefix: &str, map: &str, size: &str) -> String {
    format!(
        "{prefix}/public/base/bf3/map_images/{size}/{}.jpg",
        map.to_ascii_lowercase()
    )
}

pub fn flag_image(prefix: &str, cc: &str) -> Option<String> {
    (cc.len() == 2 && cc.chars().all(|c| c.is_ascii_alphabetic())).then(|| {
        format!(
            "{prefix}/public/common/flags/{}.gif",
            cc.to_ascii_lowercase()
        )
    })
}
