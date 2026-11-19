//! Dog tags and loadout: reading (public), saving (session: POST /bf3/user/savedogtag/ and
//! /bf3/soldier/loadout/use/, both with post-check-sum).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{json, Map, Value};

use crate::session::{Session, BASE};
use crate::soldier::{f, Http, Persona};

fn s(v: &Value) -> String {
    v.as_str().map(String::from).or_else(|| v.as_u64().map(|n| n.to_string())).unwrap_or_default()
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn populate(http: &Http, path: &str) -> Result<Value, String> {
    let v: Value = http
        .get(format!("{BASE}/bf3/{path}"))
        .header("X-Requested-With", "XMLHttpRequest")
        .send()
        .and_then(|r| r.json())
        .map_err(|e| format!("Couldn't reach Battlelog: {e}"))?;
    if v["type"].as_str() != Some("success") {
        return Err("Battlelog returned nothing for this soldier".into());
    }
    Ok(v["data"].clone())
}

fn post(http: &Http, session: &Session, path: &str, form: &[(&str, &str)]) -> Result<Value, String> {
    let mut fields: Vec<(&str, &str)> = form.to_vec();
    fields.push(("post-check-sum", &session.checksum));
    let r = http
        .post(format!("{BASE}{path}"))
        .header("Cookie", &session.cookie)
        .header("X-Requested-With", "XMLHttpRequest")
        .form(&fields)
        .send()
        .map_err(|e| e.to_string())?;
    let status = r.status();
    let body: Value = r.json().unwrap_or(Value::Null);
    if !status.is_success() || body["type"].as_str() == Some("error") {
        return Err(body["message"].as_str().map(String::from).unwrap_or_else(|| format!("Battlelog returned {status}")));
    }
    Ok(body)
}

fn valid_ids(p: &Persona, user_id: &str) -> Result<(), String> {
    let id = |x: &str| !x.is_empty() && x.len() <= 20 && x.bytes().all(|b| b.is_ascii_digit());
    let name = !p.name.is_empty() && p.name.len() <= 32 && p.name.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c));
    if id(&p.id) && id(user_id) && name { Ok(()) } else { Err("Invalid soldier".into()) }
}

/* ---------- dog tags ---------- */

#[derive(Clone, Debug, Default)]
pub struct TagInfo {
    pub name_sid: String,
    pub desc_sid: String,
    pub image: String,
    pub category: String,
    pub hidden: bool,
}

pub struct Catalog {
    /// slot ("basic" = left, "advanced" = right) → index → tag
    pub tags: HashMap<&'static str, BTreeMap<u32, TagInfo>>,
    hashes: HashMap<String, Vec<String>>,
}

/// Battlelog's dog tag catalogue and image hashes, extracted to ui/dogtags.js.
pub fn catalog() -> &'static Catalog {
    static C: std::sync::OnceLock<Catalog> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        let js = include_str!("../../ui/dogtags.js");
        let object = |name: &str| -> Value {
            let Some(i) = js.find(&format!("const {name} = ")) else { return Value::Null };
            let rest = &js[i + name.len() + 9..];
            let end = rest.find("};").map(|e| e + 1).unwrap_or(rest.len());
            serde_json::from_str(&rest[..end]).unwrap_or(Value::Null)
        };
        let tags = object("DOGTAGS");
        let mut out = HashMap::new();
        for slot in ["basic", "advanced"] {
            let m: BTreeMap<u32, TagInfo> = tags[slot]
                .as_object()
                .map(|o| {
                    o.iter()
                        .filter_map(|(k, t)| {
                            Some((k.parse().ok()?, TagInfo { name_sid: s(&t["n"]), desc_sid: s(&t["d"]), image: s(&t["i"]), category: s(&t["c"]), hidden: t["h"].as_bool().unwrap_or(false) || f(&t["h"]) > 0.0 }))
                        })
                        .collect()
                })
                .unwrap_or_default();
            out.insert(slot, m);
        }
        let hashes = serde_json::from_value(object("DOGTAG_HASHES")).unwrap_or_default();
        Catalog { tags: out, hashes }
    })
}

/// Dog tag picture; `size` 56, 61, 128 or 256 (px wide).
pub fn dogtag_image(image: &str, size: u32) -> Option<String> {
    let c = catalog();
    let name = if c.hashes.contains_key(image) { image } else { "dta001" };
    let (dim, idx) = match size {
        56 => ("56x32", 0),
        61 => ("61x42", 1),
        128 => ("128x74", 2),
        _ => ("256x148", 3),
    };
    let hash = c.hashes.get(name)?.get(idx)?;
    Some(format!("https://d34ymitoc1pg7m.cloudfront.net/bf3/dogtags/{dim}/{name}-{hash}.png"))
}

#[derive(Clone, Debug, Default)]
pub struct SeenTag {
    pub name: String,
    pub clan: String,
    pub image: String,
    pub count: f64,
    pub time: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Dogtags {
    pub basic: u32,
    pub advanced: u32,
    pub unlocked_basic: BTreeSet<u32>,
    pub unlocked_advanced: BTreeSet<u32>,
    pub clan: String,
    pub seen: Vec<SeenTag>,
}

pub fn dogtags(http: &Http, p: &Persona, user_id: &str) -> Result<Dogtags, String> {
    valid_ids(p, user_id)?;
    let d = populate(http, &format!("soldier/dogtagsPopulateStats/{}/{}/{user_id}/1/0/", p.name, p.id))?;
    let set = |slot: &str| arr(&d["unlockedDogTagsIndices"][slot]).iter().filter_map(Value::as_u64).map(|n| n as u32).collect();
    let mut seen = Vec::new();
    for slot in ["basic", "advanced"] {
        if let Some(o) = d["seenDogTags"][slot].as_object() {
            for t in o.values() {
                let advanced = t["isAdvanced"].as_bool().unwrap_or(slot == "advanced");
                let image = catalog().tags[if advanced { "advanced" } else { "basic" }].get(&(f(&t["index"]) as u32)).map(|x| x.image.clone()).unwrap_or_default();
                seen.push(SeenTag { name: s(&t["name"]), clan: s(&t["clanTag"]), image, count: f(&t["counter"]), time: f(&t["timestamp"]) });
            }
        }
    }
    seen.sort_by(|a, b| b.time.total_cmp(&a.time));
    Ok(Dogtags {
        basic: f(&d["basic"]["index"]) as u32,
        advanced: f(&d["advanced"]["index"]) as u32,
        unlocked_basic: set("basic"),
        unlocked_advanced: set("advanced"),
        clan: s(&d["personaClanTag"]),
        seen,
    })
}

pub fn save_dogtags(http: &Http, session: &Session, p: &Persona, clan: &str, basic: u32, advanced: u32) -> Result<(), String> {
    if clan.len() > 4 || !clan.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("Invalid clan tag".into());
    }
    valid_ids(p, "1")?;
    let (b, a) = (basic.to_string(), advanced.to_string());
    post(http, session, "/bf3/user/savedogtag/", &[("personaId", &p.id), ("platform", "pc"), ("tag", clan), ("persona", &p.name), ("basic", &b), ("advanced", &a)])?;
    Ok(())
}

/* ---------- loadout ---------- */

#[derive(Clone, Debug, Default)]
pub struct Req {
    pub kind: String,
    pub code: String,
    pub license: String,
    pub needed: f64,
}

fn reqs(item: &Value) -> Vec<Req> {
    arr(&item["requirements"])
        .iter()
        .map(|r| Req { kind: s(&r["unlockType"]), code: s(&r["codeNeeded"]), license: s(&r["license"]), needed: f(&r["valueNeeded"]) })
        .collect()
}

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub guid: String,
    pub name: String,
    pub name_sid: String,
    pub desc_sid: String,
    pub image: String,
    /// ID_M_SOLDIER_PRIMARY / SECONDARY / GADGET1 / GADGET2 (empty: any gadget slot)
    pub slot: String,
    pub kit: String,
    pub started_with: bool,
    pub completion: f64,
    pub reqs: Vec<Req>,
    pub accessories: Vec<Accessory>,
}

#[derive(Clone, Debug, Default)]
pub struct Accessory {
    pub id: String,
    pub slot: String,
    pub name_sid: String,
    pub desc_sid: String,
    pub image: String,
    pub completion: f64,
    pub reqs: Vec<Req>,
}

#[derive(Clone, Debug, Default)]
pub struct VehicleUnlock {
    pub id: String,
    pub name_sid: String,
    pub image: String,
    pub completion: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Loadout {
    /// kit id → slot → guid (or 0) as Battlelog stores it
    pub kits: Map<String, Value>,
    /// weapon guid → accessory slot → unlock id
    pub accessories: Map<String, Value>,
    /// vehicle category → slot → unlock id (or 0 = default)
    pub vehicles: Map<String, Value>,
    pub kit_order: Vec<String>,
    pub vehicle_order: Vec<String>,
    pub weapons: Vec<Item>,
    /// kit id → gadgets
    pub kititems: BTreeMap<String, Vec<Item>>,
    pub specs: Vec<Item>,
    /// category → slot → options
    pub vehicle_unlocks: BTreeMap<String, BTreeMap<String, Vec<VehicleUnlock>>>,
    /// Packs the account owns (userGameExpansions: 512, 1024, …)
    pub expansions: BTreeSet<u32>,
}

pub fn loadout(http: &Http, session: &Session, p: &Persona, user_id: &str) -> Result<Loadout, String> {
    valid_ids(p, user_id)?;
    let d = populate(http, &format!("soldier/loadoutPopulateStats/{}/{}/{user_id}/1/", p.name, p.id))?;
    let loc = &d["gadgetsLocale"];
    let c = &d["currentLoadouts"];
    let obj = |v: &Value| v.as_object().cloned().unwrap_or_default();
    // accessories come as [[guid, {slot: id}], …] (or an object)
    let accessories: Map<String, Value> = match &c["accessories"] {
        Value::Array(list) => list.iter().filter_map(|e| Some((e.get(0)?.as_str()?.to_string(), if e[1].is_object() { e[1].clone() } else { json!({}) }))).collect(),
        Value::Object(o) => o.clone(),
        _ => Map::new(),
    };
    let weapons = d["bf3stats"]["weapons"]
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(_, w)| w["slot"].as_str().is_some_and(|s| !s.is_empty()))
                .map(|(guid, w)| Item {
                    guid: guid.clone(),
                    name: s(&w["name"]),
                    name_sid: s(&w["nameSID"]),
                    desc_sid: String::new(),
                    image: s(&w["image"]),
                    slot: s(&w["slot"]),
                    kit: s(&w["kit"]),
                    started_with: w["startedWith"].as_bool().unwrap_or(false),
                    completion: f(&w["unlockCompletion"]),
                    reqs: reqs(w),
                    accessories: arr(&w["unlocks"])
                        .iter()
                        .map(|u| {
                            let id = s(&u["unlockId"]);
                            let l = &loc["weaponaccessory"][&id];
                            Accessory { slot: s(&u["slot"]), name_sid: s(&l["name"]), desc_sid: s(&l["desc"]), image: s(&l["image"]), completion: f(&u["unlockCompletion"]), reqs: reqs(u), id }
                        })
                        .filter(|a| !a.slot.is_empty())
                        .collect(),
                })
                .collect()
        })
        .unwrap_or_default();
    let item = |guid: &str, i: &Value, cat: &str| {
        let l = &loc[cat][guid];
        Item {
            guid: guid.to_string(),
            name: s(&i["slug"]),
            name_sid: s(&l["name"]),
            desc_sid: s(&l["desc"]),
            image: s(&i["image"]),
            slot: s(&i["slot"]),
            kit: s(&i["kit"]),
            started_with: i["startedWith"].as_bool().unwrap_or(false),
            completion: f(&i["unlockCompletion"]),
            reqs: reqs(i),
            accessories: vec![],
        }
    };
    let kititems = d["kititemsAvailable"]
        .as_object()
        .map(|m| m.iter().map(|(kit, items)| (kit.clone(), items.as_object().map(|o| o.iter().map(|(g, i)| item(g, i, "kititems")).collect()).unwrap_or_default())).collect())
        .unwrap_or_default();
    let specs = arr(&d["soldierspecializationsAvailable"]).iter().map(|x| item(&s(&x["guid"]), x, "soldierspecializations")).collect();
    let vehicle_unlocks = d["vehicleunlocksAvailable"]
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(cat, slots)| {
                    let slots = slots
                        .as_object()
                        .map(|o| {
                            o.iter()
                                .map(|(slot, list)| {
                                    let items = arr(list)
                                        .iter()
                                        .map(|u| {
                                            let id = s(&u["unlockId"]);
                                            let l = &loc["vehicleunlocks"][&id];
                                            VehicleUnlock { name_sid: s(&l["name"]), image: s(&l["image"]), completion: f(&u["unlockCompletion"]), id }
                                        })
                                        .collect();
                                    (slot.clone(), items)
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    (cat.clone(), slots)
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Loadout {
        kits: obj(&c["kits"]),
        accessories,
        vehicles: obj(&c["vehicles"]),
        kit_order: arr(&d["loadouts"]["kits"]).iter().map(s).collect(),
        vehicle_order: arr(&d["loadouts"]["vehicles"]).iter().map(s).collect(),
        weapons,
        kititems,
        specs,
        vehicle_unlocks,
        expansions: expansions(http, session),
    })
}

/// The account's packs, from the profile page (`userGameExpansions`).
fn expansions(http: &Http, session: &Session) -> BTreeSet<u32> {
    let name = &session.username;
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c)) {
        return BTreeSet::new();
    }
    let v: Value = http
        .get(format!("{BASE}/bf3/user/{name}/"))
        .header("Cookie", &session.cookie)
        .header("X-Requested-With", "XMLHttpRequest")
        .header("X-AjaxNavigation", "1")
        .send()
        .and_then(|r| r.json())
        .unwrap_or(Value::Null);
    let e = &v["context"]["userGameExpansions"];
    let mut out: BTreeSet<u32> = e.as_object().map(|o| o.keys().filter_map(|k| k.parse().ok()).collect()).unwrap_or_default();
    // Some accounts list them as an array instead.
    out.extend(arr(e).iter().filter_map(|x| x.as_u64().or_else(|| x.as_str()?.parse().ok())).map(|n| n as u32));
    out.retain(|n| *n <= 16384);
    out
}

pub fn use_loadout(http: &Http, session: &Session, kits: &Map<String, Value>, accessories: &Map<String, Value>, vehicles: &Map<String, Value>) -> Result<(), String> {
    let text = json!({ "items": { "kits": kits }, "accessories": accessories, "vehicles": vehicles }).to_string();
    if text.len() > 200_000 {
        return Err("Invalid loadout".into());
    }
    post(http, session, "/bf3/soldier/loadout/use/", &[("loadout", &text)])?;
    Ok(())
}

/// Battlelog's licenseToExpansion table.
pub fn license_pack(license: &str) -> Option<u32> {
    Some(match license {
        "b2k" => 512,
        "premium" | "premium_xp4" | "xp2_ks" | "xp3_ks" | "xp4_ks" | "xp5_ks" => 1024,
        "xp2" => 2048,
        "xp3" => 4096,
        "xp4" => 8192,
        "xp5" => 16384,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn dogtag_catalog() {
        let c = super::catalog();
        assert!(c.tags["basic"].len() > 100 && c.tags["advanced"].len() > 100);
        assert_eq!(c.tags["basic"][&0].image, "defaulttag_left");
        assert!(super::dogtag_image("dtb091", 128).unwrap().contains("/128x74/dtb091-"));
    }
}
