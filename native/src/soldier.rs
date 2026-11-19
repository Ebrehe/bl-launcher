//! Soldier stats (public, no session): overview, weapons, vehicles, awards, assignments, plus
//! Battlelog's translation file for rank / item / award names. Same endpoints as the Tauri
//! launcher's `stats.rs`; replies are large, only the fields shown are kept.

use std::collections::HashMap;

use serde_json::Value;

use crate::session::BASE;

pub type Http = reqwest::blocking::Client;

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit())
}

fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 32
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
}

fn populate(http: &Http, path: &str) -> Result<Value, String> {
    let v: Value = http
        .get(format!("{BASE}/bf3/{path}"))
        .header("X-Requested-With", "XMLHttpRequest")
        .send()
        .and_then(|r| r.json())
        .map_err(|e| format!("Couldn't reach Battlelog: {e}"))?;
    if v["type"].as_str() != Some("success") {
        return Err("Battlelog returned no stats for this soldier".into());
    }
    Ok(v["data"].clone())
}

/// 1234567 → "1,234,567"
pub fn thousands(n: f64) -> String {
    let d = format!("{}", n.abs().round() as u64);
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn f(v: &Value) -> f64 {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        .unwrap_or(0.0)
}

fn s(v: &Value) -> String {
    v.as_str()
        .map(String::from)
        .or_else(|| v.as_u64().map(|n| n.to_string()))
        .unwrap_or_default()
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

#[derive(Clone, Debug, Default)]
pub struct Persona {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub struct Weapon {
    pub guid: String,
    pub name: String,
    pub name_sid: String,
    pub category: String,
    pub kills: f64,
    pub headshots: f64,
    pub shots_fired: f64,
    pub shots_hit: f64,
    pub time: f64,
    pub stars: f64,
    pub stars_progress: f64,
    pub image: String,
    pub kit: String,
    pub slug: String,
    pub desc_sid: String,
    /// 512x308 picture name (without the faction suffix)
    pub big_image: String,
    pub fire_modes: Vec<&'static str>,
    pub rate_of_fire: f64,
    pub ammo: String,
    pub range: String,
    pub attachments: Vec<Attachment>,
}

/// A weapon attachment and what unlocks it (mostly kills with the weapon).
#[derive(Clone, Debug, Default)]
pub struct Attachment {
    pub id: String,
    pub name_sid: String,
    pub desc_sid: String,
    pub image: String,
    /// unlock type of the first requirement: weapon (kills) / award / license / bucket / rank
    pub kind: String,
    pub needed: f64,
    pub completion: f64,
}

/// One entry of Battlelog's "Unlock Progression" (class score, vehicle score, specializations).
#[derive(Clone, Debug, Default)]
pub struct Prog {
    pub name_sid: String,
    pub desc_sid: String,
    pub image: String,
    pub kind: String,
    pub actual: f64,
    pub needed: f64,
    pub completion: f64,
    pub done: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Gadget {
    pub name_sid: String,
    pub name: String,
    pub desc_sid: String,
    pub image: String,
    /// (stat, label) e.g. (12, "Kills")
    pub performance: Vec<(f64, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct WeaponStats {
    pub list: Vec<Weapon>,
    pub gadgets: Vec<Gadget>,
    /// kit id ("1", "2", "32", "8", "64") → unlocks
    pub kit_unlocks: Vec<(String, Vec<Prog>)>,
    pub spec_unlocks: Vec<Prog>,
}

fn prog(d: &Value, item: &Value) -> Option<Prog> {
    const KINDS: &[(&str, &str)] = &[
        ("weaponAddonUnlock", "weaponaccessory"),
        ("weaponUnlock", "weapons"),
        ("kitItemUnlock", "kititems"),
        ("vehicleAddonUnlock", "vehicleunlocks"),
        ("soldierSpecializationUnlock", "soldierspecializations"),
        ("appearanceUnlock", "appearance"),
    ];
    // Either a typed wrapper ({weaponUnlock: {...}}) or the unlock itself (vehicle upgrades).
    let (cat, sub) = KINDS.iter().find_map(|(k, c)| item[*k].is_object().then(|| (*c, &item[*k]))).unwrap_or(("vehicleunlocks", item));
    let id = s(&sub["unlockId"]);
    if id.is_empty() {
        return None;
    }
    let l = &d["gadgetsLocale"][cat][&id];
    let by = &sub["unlockedBy"];
    let completion = f(&by["completion"]).max(f(&sub["unlockCompletion"]));
    Some(Prog {
        name_sid: s(&l["name"]).or_if_empty(|| id.clone()),
        desc_sid: s(&l["desc"]),
        image: s(&l["image"]),
        kind: s(&by["unlockType"]),
        actual: f(&by["actualValue"]),
        needed: f(&by["valueNeeded"]),
        completion,
        done: by["completed"].as_bool().unwrap_or(false) || completion >= 100.0,
    })
}

fn weapon(w: &Value, locale: &Value) -> Weapon {
    let guid = s(&w["guid"]);
    Weapon {
        guid: guid.clone(),
        name: s(&w["name"]),
        name_sid: s(&locale["weapons"][&guid]["name"]),
        category: s(&w["category"]),
        kills: f(&w["kills"]),
        headshots: f(&w["headshots"]),
        shots_fired: f(&w["shotsFired"]),
        shots_hit: f(&w["shotsHit"]),
        time: f(&w["timeEquipped"]),
        stars: f(&w["serviceStars"]),
        stars_progress: f(&w["serviceStarsProgress"]),
        image: s(&w["weapon"]["image"]).or_if_empty(|| s(&locale["weapons"][&guid]["image"])),
        kit: s(&w["kit"]),
        slug: s(&w["slug"]),
        desc_sid: s(&locale["weapons"][&guid]["desc"]),
        big_image: s(&locale["weapons"][&guid]["image"]),
        fire_modes: {
            let wd = &w["weapon"]["weaponData"];
            [("fireModeAuto", "Auto"), ("fireModeBurst", "Burst"), ("fireModeSingle", "Single")].iter().filter(|(k, _)| wd[*k].as_bool().unwrap_or(false) || f(&wd[*k]) > 0.0).map(|(_, l)| *l).collect()
        },
        rate_of_fire: f(&w["weapon"]["weaponData"]["rateOfFire"]),
        ammo: s(&w["weapon"]["weaponData"]["ammo"]),
        range: s(&w["weapon"]["weaponData"]["range"]),
        attachments: arr(&w["weapon"]["unlocks"])
            .iter()
            .map(|u| {
                let id = s(&u["unlockId"]);
                let l = &locale["weaponaccessory"][&id];
                let req = &u["requirements"][0];
                Attachment {
                    name_sid: s(&l["name"]),
                    desc_sid: s(&l["desc"]),
                    image: s(&l["image"]),
                    kind: s(&req["unlockType"]),
                    needed: f(&req["valueNeeded"]),
                    completion: f(&u["unlockCompletion"]),
                    id,
                }
            })
            .collect(),
    }
}

trait OrIfEmpty {
    fn or_if_empty(self, f: impl FnOnce() -> String) -> String;
}
impl OrIfEmpty for String {
    fn or_if_empty(self, f: impl FnOnce() -> String) -> String {
        if self.is_empty() {
            f()
        } else {
            self
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Overview {
    pub stats: Value,
    pub cur_rank: Value,
    pub next_rank: Value,
    pub top: Vec<Weapon>,
    pub user_id: String,
    pub banned: bool,
}

pub fn overview(http: &Http, p: &Persona) -> Result<Overview, String> {
    if !valid_id(&p.id) {
        return Err("Invalid soldier id".into());
    }
    let d = populate(http, &format!("overviewPopulateStats/{}/None/1/", p.id))?;
    Ok(Overview {
        stats: d["overviewStats"].clone(),
        cur_rank: d["currentRankNeeded"].clone(),
        next_rank: d["rankNeeded"].clone(),
        top: arr(&d["topStats"])
            .iter()
            .map(|w| weapon(w, &Value::Null))
            .collect(),
        user_id: s(&d["user"]["userId"]),
        banned: d["isPersonaBanned"].as_bool().unwrap_or(false),
    })
}

pub fn weapons(http: &Http, p: &Persona) -> Result<WeaponStats, String> {
    let d = populate(http, &format!("weaponsPopulateStats/{}/1/stats/", p.id))?;
    let locale = &d["gadgetsLocale"];
    let mut list: Vec<Weapon> = arr(&d["mainWeaponStats"])
        .iter()
        .map(|w| weapon(w, locale))
        .collect();
    // Gadgets with kills (grenades, C4, mines…) are in mainItemStats.
    for i in arr(&d["mainItemStats"]) {
        let kills = f(&i["kills"]);
        if kills > 0.0 {
            list.push(Weapon {
                guid: s(&i["guid"]),
                name: s(&i["name"]),
                name_sid: s(&i["nameSID"]),
                category: "Gadgets".into(),
                kills,
                time: f(&i["timeEquipped"]),
                stars: f(&i["serviceStars"]),
                stars_progress: f(&i["serviceStarsProgress"]),
                image: s(&i["image"]),
                ..Default::default()
            });
        }
    }
    list.sort_by(|a, b| b.kills.total_cmp(&a.kills));
    let gadgets = arr(&d["mainItemStats"])
        .iter()
        .map(|i| Gadget {
            name_sid: s(&i["nameSID"]),
            name: s(&i["slug"]),
            desc_sid: s(&locale["kititems"][&s(&i["guid"])]["desc"]),
            image: s(&i["image"]),
            performance: arr(&i["performances"]).iter().map(|p| (f(&p["stat"]), s(&p["name"]))).filter(|(n, _)| *n > 0.0).collect(),
        })
        .filter(|g| !g.performance.is_empty())
        .collect();
    let mut kit_unlocks: Vec<(String, Vec<Prog>)> = d["weaponGadgetUnlocks"]
        .as_object()
        .map(|m| m.iter().map(|(k, l)| (k.clone(), arr(l).iter().filter_map(|u| prog(&d, u)).collect())).collect())
        .unwrap_or_default();
    let order = |k: &str| ["1", "2", "32", "8", "64"].iter().position(|x| *x == k).unwrap_or(9);
    kit_unlocks.sort_by_key(|(k, _)| order(k));
    let spec_unlocks = arr(&d["unlockSpecializations"]).iter().filter_map(|u| prog(&d, u)).collect();
    Ok(WeaponStats { list, gadgets, kit_unlocks, spec_unlocks })
}

#[derive(Clone, Debug, Default)]
pub struct Vehicle {
    pub guid: String,
    pub desc_sid: String,
    pub unlocks: Vec<Prog>,
    pub name: String,
    pub name_sid: String,
    pub category: String,
    pub kills: f64,
    pub time: f64,
    pub destroyed: f64,
    pub stars: f64,
    pub stars_progress: f64,
    pub image: String,
}

#[derive(Clone, Debug, Default)]
pub struct VehicleStats {
    pub list: Vec<Vehicle>,
    /// vehicle category → upgrades unlocked by category score
    pub cat_unlocks: Vec<(String, Vec<Prog>)>,
}

pub fn vehicles(http: &Http, p: &Persona) -> Result<VehicleStats, String> {
    let d = populate(http, &format!("vehiclesPopulateStats/{}/1/", p.id))?;
    let locale = &d["gadgetsLocale"]["vehicles"];
    let mut list: Vec<Vehicle> = arr(&d["mainVehicleStats"])
        .iter()
        .map(|v| {
            let guid = s(&v["guid"]);
            Vehicle {
                guid: guid.clone(),
                desc_sid: s(&locale[&guid]["desc"]),
                unlocks: arr(&v["unlocks"]).iter().filter_map(|u| prog(&d, u)).collect(),
                name: s(&v["name"]).trim_start_matches("Vehicle ").to_string(),
                name_sid: s(&locale[&guid]["name"]),
                category: s(&v["category"]).trim_start_matches("Vehicle ").to_string(),
                kills: f(&v["kills"]),
                time: f(&v["timeIn"]),
                destroyed: f(&v["destroyXinY"]),
                stars: f(&v["serviceStars"]),
                stars_progress: f(&v["serviceStarsProgress"]),
                image: s(&locale[&guid]["image"]),
            }
        })
        .collect();
    list.sort_by(|a, b| b.kills.total_cmp(&a.kills).then(b.time.total_cmp(&a.time)));
    let mut cat_unlocks: Vec<(String, Vec<Prog>)> = d["unlockProgression"]
        .as_object()
        .map(|m| m.iter().map(|(k, l)| (k.trim_start_matches("Vehicle ").to_string(), arr(l).iter().filter_map(|u| prog(&d, u)).collect::<Vec<_>>())).filter(|(_, l)| !l.is_empty()).collect())
        .unwrap_or_default();
    cat_unlocks.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(VehicleStats { list, cat_unlocks })
}

#[derive(Clone, Debug, Default)]
pub struct Award {
    pub code: String,
    pub name_sid: String,
    pub desc_sid: String,
    pub image: String,
    pub times: f64,
    pub actual: f64,
    pub needed: f64,
    pub medal: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Awards {
    pub ribbons: Vec<Award>,
    pub medals: Vec<Award>,
    /// Battlelog's "coming up" (closest awards)
    pub upcoming: Vec<Award>,
}

pub fn awards(http: &Http, p: &Persona) -> Result<Awards, String> {
    let d = populate(http, &format!("awardsPopulateStats/{}/1/", p.id))?;
    let award = |a: &Value, medal: bool| Award {
        code: s(&a["award"]["code"]).or_if_empty(|| s(&a["unlockId"])),
        name_sid: s(&a["award"]["stringID"]),
        desc_sid: s(&a["award"]["descriptionID"]),
        image: s(&a["award"]["imageName"]),
        times: f(&a["timesTaken"]),
        actual: f(&a["actualValue"]),
        needed: f(&a["valueNeeded"]),
        medal,
    };
    let group = |name: &str, medal: bool| {
        let mut l: Vec<Award> = arr(&d["awards"][name])
            .iter()
            .map(|a| award(a, medal))
            .collect();
        l.sort_by(|a, b| {
            b.times
                .total_cmp(&a.times)
                .then((b.actual / b.needed.max(1.0)).total_cmp(&(a.actual / a.needed.max(1.0))))
        });
        l
    };
    Ok(Awards {
        ribbons: group("AwardGroup_Ribbons", false),
        medals: group("AwardGroup_Medals", true),
        upcoming: arr(&d["upcomingAwards"]).iter().map(|a| {
            let code = s(&a["award"]["code"]).or_if_empty(|| s(&a["unlockId"]));
            award(a, code.starts_with('m'))
        }).collect(),
    })
}

#[derive(Clone, Debug, Default)]
pub struct Criterion {
    pub desc_sid: String,
    pub actual: f64,
    pub needed: f64,
    pub hours: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Mission {
    pub desc_sid: String,
    pub rewards: Vec<Prog>,
    pub code: String,
    pub name_sid: String,
    pub image: String,
    pub completion: f64,
    pub criteria: Vec<Criterion>,
}

#[derive(Clone, Debug, Default)]
pub struct Tree {
    pub expansion: u32,
    pub missions: Vec<Mission>,
}

pub fn assignments(http: &Http, p: &Persona, user_id: &str) -> Result<Vec<Tree>, String> {
    if !valid_id(user_id) || !valid_name(&p.name) {
        return Err("Invalid soldier".into());
    }
    let d = populate(
        http,
        &format!(
            "soldier/missionsPopulateStats/{}/{}/{user_id}/1/",
            p.name, p.id
        ),
    )?;
    let mission = |m: &Value| Mission {
        desc_sid: s(&m["descriptionID"]),
        rewards: arr(&m["upcomingUnlocks"]).iter().filter_map(|u| prog(&d, u)).collect(),
        code: s(&m["code"]),
        name_sid: s(&m["stringID"]),
        image: s(&m["imageName"]),
        completion: f(&m["completion"]),
        criteria: arr(&m["criterias"])
            .iter()
            .map(|c| Criterion {
                desc_sid: s(&c["descriptionID"]),
                actual: f(&c["actualValue"]),
                needed: f(&c["completionValue"]),
                hours: c["unit"].as_str() == Some("time_hours"),
            })
            .collect(),
    };
    let mut trees: Vec<Tree> = d["missionTrees"]
        .as_object()
        .map(|t| {
            t.iter()
                .map(|(exp, tree)| {
                    let mut missions: Vec<Mission> = arr(&tree["missionLines"])
                        .iter()
                        .flat_map(|l| arr(&l["missions"]).iter().map(mission))
                        .collect();
                    if missions.is_empty() {
                        let mut all: Vec<(&String, &Value)> = tree["missions"]
                            .as_object()
                            .map(|m| m.iter().collect())
                            .unwrap_or_default();
                        all.sort_by(|a, b| a.0.cmp(b.0));
                        missions = all.into_iter().map(|(_, m)| mission(m)).collect();
                    }
                    Tree {
                        expansion: exp.parse().unwrap_or(0),
                        missions,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    trees.sort_by_key(|t| t.expansion);
    Ok(trees)
}

/// BF3 PC soldiers of a Battlelog user (`/bf3/user/<name>/` page context).
pub fn personas(http: &Http, cookie: Option<&str>, username: &str) -> Result<Vec<Persona>, String> {
    if username.is_empty()
        || username.len() > 40
        || !username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
    {
        return Err("Invalid user name".into());
    }
    let mut req = http
        .get(format!("{BASE}/bf3/user/{username}/"))
        .header("X-Requested-With", "XMLHttpRequest")
        .header("X-AjaxNavigation", "1");
    if let Some(c) = cookie {
        req = req.header("Cookie", c);
    }
    let v: Value = req
        .send()
        .and_then(|r| r.json())
        .map_err(|e| format!("Couldn't reach Battlelog: {e}"))?;
    let list: Vec<Persona> = arr(&v["context"]["profilePersonas"])
        .iter()
        .filter(|p| {
            let mask = p["games"]["1"]
                .as_u64()
                .or_else(|| p["games"]["1"].as_str().and_then(|s| s.parse().ok()))
                .unwrap_or(0);
            p["namespace"].as_str() == Some("cem_ea_id") && mask & 2 != 0
        })
        .map(|p| Persona {
            id: s(&p["personaId"]),
            name: s(&p["personaName"]),
        })
        .filter(|p| valid_id(&p.id))
        .collect();
    if list.is_empty() {
        Err(format!("{username} has no Battlefield 3 PC soldier"))
    } else {
        Ok(list)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Upcoming {
    pub kind: String,
    pub name_sid: String,
    pub image: String,
    pub kit: String,
    pub parent_sid: String,
    pub parent_image: String,
    pub by: String,
    pub actual: f64,
    pub needed: f64,
    pub completion: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Unlocks {
    pub upcoming: Vec<Upcoming>,
    /// (kit key: assault/engineer/support/recon/general, taken, total)
    pub kits: Vec<(String, f64, f64)>,
    pub specs: (f64, f64),
    /// (vehicle category, taken, total)
    pub vehicles: Vec<(String, f64, f64)>,
}

/// Battlelog's Unlocks page: the nearest unlocks plus class / vehicle progress.
pub fn unlocks(http: &Http, p: &Persona) -> Result<Unlocks, String> {
    const KINDS: &[(&str, &str)] = &[
        ("weaponAddonUnlock", "weaponaccessory"),
        ("weaponUnlock", "weapons"),
        ("kitItemUnlock", "kititems"),
        ("vehicleAddonUnlock", "vehicleunlocks"),
        ("soldierSpecializationUnlock", "soldierspecializations"),
        ("appearanceUnlock", "appearance"),
        ("campaignWeaponUnlock", "weapons"),
        ("dogTagUnlock", ""),
        ("battlepackUnlock", ""),
    ];
    let d = populate(http, &format!("upcomingUnlocksPopulateStats/{}/1/0/", p.id))?;
    let loc = &d["gadgetsLocale"];
    let mut upcoming: Vec<Upcoming> = arr(&d["unlocks"])
        .iter()
        .filter_map(|item| {
            let (kind, cat, sub) = KINDS.iter().find_map(|(k, c)| item[*k].is_object().then(|| (*k, *c, &item[*k])))?;
            let id = s(&sub["unlockId"]);
            let l = if cat.is_empty() { &Value::Null } else { &loc[cat][&id] };
            let parent = s(&item["parentId"]);
            let pl = if loc["weapons"][&parent].is_object() { &loc["weapons"][&parent] } else { &loc["vehicles"][&parent] };
            let by = &sub["unlockedBy"];
            Some(Upcoming {
                kind: kind.to_string(),
                name_sid: s(&l["name"]).or_if_empty(|| id.clone()),
                image: s(&l["image"]),
                kit: s(&item["kit"]),
                parent_sid: s(&pl["name"]),
                parent_image: s(&pl["image"]),
                by: s(&by["unlockType"]),
                actual: f(&by["actualValue"]),
                needed: f(&by["valueNeeded"]),
                completion: f(&by["completion"]),
            })
        })
        .collect();
    upcoming.sort_by(|a, b| b.completion.total_cmp(&a.completion));
    let pair = |v: &Value| (f(&v["taken"]), f(&v["total"]));
    let w = populate(http, &format!("weaponsPopulateStats/{}/1/stats/", p.id)).unwrap_or(Value::Null);
    let kits = ["assault", "engineer", "support", "recon", "general"]
        .iter()
        .filter(|k| w["unlockProgressionAmount"][**k].is_object())
        .map(|k| {
            let (t, n) = pair(&w["unlockProgressionAmount"][*k]);
            (k.to_string(), t, n)
        })
        .collect();
    let specs = pair(&w["unlockSpecializationProgressionAmount"]);
    let v = populate(http, &format!("vehiclesPopulateStats/{}/1/", p.id)).unwrap_or(Value::Null);
    let mut vehicles: Vec<(String, f64, f64)> = v["unlockProgressionAmount"]
        .as_object()
        .map(|o| o.iter().map(|(k, x)| (k.trim_start_matches("Vehicle ").to_string(), f(&x["taken"]), f(&x["total"]))).collect())
        .unwrap_or_default();
    vehicles.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(Unlocks { upcoming, kits, specs, vehicles })
}

#[derive(Clone, Debug, Default)]
pub struct Found {
    pub persona: Persona,
    pub username: String,
    pub clan: String,
    pub gravatar: String,
}

/// Battlelog's "find soldiers by name" (needs the session): BF3 PC soldiers only.
pub fn search(http: &Http, session: &crate::session::Session, query: &str) -> Result<Vec<Found>, String> {
    let q = query.trim();
    if q.is_empty() || q.len() > 32 || !q.chars().all(|c| c.is_ascii_alphanumeric() || " _-.".contains(c)) {
        return Err("Use letters, digits, spaces, _ - or . (up to 32)".into());
    }
    let v: Value = http
        .post(format!("{BASE}/bf3/search/getMatches/"))
        .header("Cookie", &session.cookie)
        .header("X-Requested-With", "XMLHttpRequest")
        .form(&[("name", q), ("post-check-sum", session.checksum.as_str())])
        .send()
        .and_then(|r| r.json())
        .map_err(|e| format!("Couldn't reach Battlelog: {e}"))?;
    Ok(arr(&v["data"]["matches"])
        .iter()
        .filter(|p| {
            let mask = p["games"]["1"].as_u64().or_else(|| p["games"]["1"].as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
            p["namespace"].as_str() == Some("cem_ea_id") && mask & 2 != 0
        })
        .map(|p| Found {
            persona: Persona { id: s(&p["personaId"]), name: s(&p["personaName"]) },
            username: s(&p["user"]["username"]),
            clan: s(&p["clanTag"]),
            gravatar: s(&p["user"]["gravatarMd5"]),
        })
        .filter(|f| valid_id(&f.persona.id))
        .collect())
}

/* ---------- translations and images ---------- */

/// `t['KEY']="value";` lines of Battlelog's en_US.js, only keys with the given prefixes.
pub fn parse_strings(js: &str, prefixes: &[&str]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut rest = js;
    while let Some(i) = rest.find("t['") {
        rest = &rest[i + 3..];
        let Some(key_end) = rest.find("']=\"") else {
            break;
        };
        let key = &rest[..key_end];
        rest = &rest[key_end + 4..];
        let mut end = None;
        let mut escaped = false;
        for (j, c) in rest.char_indices() {
            match c {
                '\\' if !escaped => escaped = true,
                '"' if !escaped => {
                    end = Some(j);
                    break;
                }
                _ => escaped = false,
            }
        }
        let Some(end) = end else { break };
        if prefixes.iter().any(|p| key.starts_with(p)) {
            out.insert(
                key.to_string(),
                rest[..end].replace("\\\"", "\"").replace("\\'", "'"),
            );
        }
        rest = &rest[end..];
    }
    out
}

pub fn strings(http: &Http, prefix: &str) -> HashMap<String, String> {
    http.get(format!("{prefix}/public/dynamic/bf3/en_US.js"))
        .send()
        .and_then(|r| r.text())
        .map(|js| {
            parse_strings(
                &js,
                &[
                    "BF3_ID_P_",
                    "BF3_ID_DT_",
                    "BF3_ID_XP",
                    "BF3_ID_PRE",
                    "BF3_ID_WEAPON",
                    "BF3_ID_VEHICLE",
                ],
            )
        })
        .unwrap_or_default()
}

fn safe(name: &str) -> bool {
    !name.is_empty()
        && name.len() < 100
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
}

/// Weapon / gadget / vehicle picture: sizes 79x43, 90x54, 147x88, 512x308.
pub fn item_image(prefix: &str, image: &str, size: &str) -> Option<String> {
    safe(image).then(|| format!("{prefix}/public/profile/bf3/stats/items_{size}/{image}.png"))
}

pub fn award_image(prefix: &str, a: &Award) -> Option<String> {
    safe(&a.image).then(|| {
        format!(
            "{prefix}/public/profile/bf3/stats/{}/s/{}.png",
            if a.medal { "medals" } else { "ribbons" },
            a.image
        )
    })
}

pub fn mission_image(prefix: &str, expansion: u32, image: &str) -> Option<String> {
    safe(image).then(|| format!("{prefix}/public/profile/bf3/assignments/{expansion}/{image}.jpg"))
}

pub fn portrait(prefix: &str, kit: &str, size: &str) -> String {
    format!("{prefix}/public/profile/bf3/soldier/{size}/bf3-us-{kit}.png")
}

pub fn kit_icon(prefix: &str, kit: &str) -> String {
    format!("{prefix}/public/profile/bf3/kit-icon-{kit}.png")
}

/// Rank picture (64, 128 or 256 px) from the hash table Battlelog's script uses (ui/ranks.js).
pub fn rank_image(rank: u32, size: u32) -> Option<String> {
    static HASHES: std::sync::OnceLock<HashMap<String, Vec<String>>> = std::sync::OnceLock::new();
    let table = HASHES.get_or_init(|| {
        let js = include_str!("../../ui/ranks.js");
        let start = js.find('{').unwrap_or(0);
        let end = js.rfind('}').map(|e| e + 1).unwrap_or(js.len());
        serde_json::from_str(&js[start..end]).unwrap_or_default()
    });
    let key = if rank < 46 {
        format!("r{rank}")
    } else if rank <= 145 {
        format!("ss{}", rank - 45)
    } else {
        "ss100".into()
    };
    let idx = match size {
        64 => 1,
        128 => 2,
        _ => 3,
    };
    let hash = table.get(&key)?.get(idx)?;
    Some(format!(
        "https://d34ymitoc1pg7m.cloudfront.net/bf3/ranks/{size}x{size}/{key}-{hash}.png"
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn strings_and_ranks() {
        let m = super::parse_strings(
            "t['BF3_ID_P_RANK08_NAME']=\"LANCE \\\"X\\\"\";t['OTHER']=\"x\";",
            &["BF3_ID_P_"],
        );
        assert_eq!(m.len(), 1);
        assert_eq!(m["BF3_ID_P_RANK08_NAME"], "LANCE \"X\"");
        assert!(super::rank_image(10, 128)
            .unwrap()
            .contains("/128x128/r10-"));
        assert!(super::rank_image(50, 64).unwrap().contains("/ss5-"));
    }
}
