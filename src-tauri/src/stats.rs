//! Asker istatistikleri. Battlelog bunları herkese açık sunar, oturum gerekmez.
//! Yanıtlar çok büyük (silahlar ~2,6 MB) olduğu için arayüze yalnızca gereken alanlar gider.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::{json, Map, Value};
use tauri::State;

use crate::{get_json, static_prefix, Http, BASE};

fn check_persona(id: &str) -> Result<(), String> {
    if !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()) {
        Ok(())
    } else {
        Err("Invalid soldier id".into())
    }
}

async fn populate(http: &reqwest::Client, path: &str) -> Result<Value, String> {
    let body = get_json(http, &format!("{BASE}/{path}"), false).await?;
    if body.get("type").and_then(Value::as_str) != Some("success") {
        return Err("Battlelog returned no stats for this soldier".into());
    }
    body.get("data")
        .cloned()
        .ok_or_else(|| "Battlelog's reply has no data".to_string())
}

/// `src` nesnesinden yalnızca `keys` alanlarını kopyalar.
fn pick(src: &Value, keys: &[&str]) -> Value {
    let mut out = Map::new();
    for &k in keys {
        if let Some(v) = src.get(k) {
            out.insert(k.to_string(), v.clone());
        }
    }
    Value::Object(out)
}

const WEAPON_KEYS: &[&str] = &[
    "name", "slug", "category", "kit", "kills", "headshots", "shotsFired", "shotsHit",
    "accuracy", "timeEquipped", "serviceStars", "serviceStarsProgress",
];

fn weapon(w: &Value) -> Value {
    let mut v = pick(w, WEAPON_KEYS);
    if let (Some(obj), Some(img)) = (v.as_object_mut(), w.pointer("/weapon/image")) {
        obj.insert("image".into(), img.clone());
    }
    v
}

/// Genel bakış: rütbe, temel istatistikler, sınıflar, en çok kullanılan silahlar.
#[tauri::command]
pub async fn soldier_overview(http: State<'_, Http>, persona_id: String) -> Result<Value, String> {
    check_persona(&persona_id)?;
    let d = populate(&http.0, &format!("overviewPopulateStats/{persona_id}/None/1/")).await?;
    let top: Vec<Value> = d
        .get("topStats")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(weapon).collect())
        .unwrap_or_default();
    Ok(json!({
        "personaId": d.get("personaId"),
        "user": d.get("user").map(|u| pick(u, &["username", "userId", "gravatarMd5"])),
        "stats": d.get("overviewStats"),
        "currentRank": d.get("currentRankNeeded"),
        "nextRank": d.get("rankNeeded"),
        "topWeapons": top,
        "banned": d.get("isPersonaBanned"),
    }))
}

/// `gadgetsLocale[kategori][kimlik]` → { name, desc, image } (adlar çeviri anahtarıdır).
fn locale(d: &Value, category: &str, id: &str) -> Value {
    let Some(e) = d.get("gadgetsLocale").and_then(|l| l.get(category)).and_then(|c| c.get(id)) else {
        return json!({});
    };
    json!({ "name": e.get("name"), "desc": e.get("desc"), "image": e.get("image") })
}

fn set(v: &mut Value, key: &str, value: Value) {
    if let Some(o) = v.as_object_mut() {
        o.insert(key.to_string(), value);
    }
}

fn array<'a>(v: Option<&'a Value>) -> impl Iterator<Item = &'a Value> {
    v.and_then(Value::as_array).into_iter().flatten()
}

/// Bir öğenin tüm açılma koşulları (`requirements`). Battlelog bunlardan herhangi biri
/// sağlanınca öğeyi açar; tamamlanma alanları çoğu zaman boş geldiği için arayüz hesaplar.
fn requirements(item: &Value) -> Vec<Value> {
    array(item.get("requirements"))
        .map(|r| {
            json!({
                "type": r.get("unlockType"), "bucket": r.get("bucket"), "license": r.get("license"),
                "code": r.get("codeNeeded"), "needed": r.get("valueNeeded"),
            })
        })
        .collect()
}

/// Bir kilidin açılma koşulu (Battlelog'un `unlockedBy` alanı).
fn unlocked_by(u: &Value) -> Value {
    let by = u.get("unlockedBy").cloned().unwrap_or(Value::Null);
    json!({
        "completion": by.get("completion"),
        "actual": by.get("actualValue"),
        "needed": by.get("valueNeeded"),
        "done": by.get("completed"),
        "type": by.get("unlockType"),
        "code": by.get("codeNeeded"),
        "license": by.get("license"),
        "award": by.pointer("/award/code"),
    })
}

/// Silahlar, eklentileri ve ekipmanlar.
#[tauri::command]
pub async fn soldier_weapons(http: State<'_, Http>, persona_id: String) -> Result<Value, String> {
    check_persona(&persona_id)?;
    let d = populate(&http.0, &format!("weaponsPopulateStats/{persona_id}/1/stats/")).await?;

    let weapons: Vec<Value> = array(d.get("mainWeaponStats"))
        .map(|w| {
            let mut v = weapon(w);
            let guid = w.get("guid").and_then(Value::as_str).unwrap_or("");
            let info = locale(&d, "weapons", guid);
            // Eklentiler: çoğu silahla öldürme sayısına bağlıdır (codeNeeded "c_<kod>__kwa_g").
            let attachments: Vec<Value> = array(w.pointer("/weapon/unlocks"))
                .map(|u| {
                    let id = u.get("unlockId").and_then(Value::as_str).unwrap_or("");
                    let req = u.pointer("/requirements/0").cloned().unwrap_or(Value::Null);
                    let mut a = locale(&d, "weaponaccessory", id);
                    set(&mut a, "id", json!(id));
                    set(&mut a, "type", req.get("unlockType").cloned().unwrap_or(Value::Null));
                    set(&mut a, "code", req.get("codeNeeded").cloned().unwrap_or(Value::Null));
                    set(&mut a, "needed", req.get("valueNeeded").cloned().unwrap_or(Value::Null));
                    set(&mut a, "reqs", json!(requirements(u)));
                    a
                })
                .collect();
            set(&mut v, "guid", json!(guid));
            set(&mut v, "nameSID", info.get("name").cloned().unwrap_or(Value::Null));
            set(&mut v, "descSID", info.get("desc").cloned().unwrap_or(Value::Null));
            set(&mut v, "bigImage", info.get("image").cloned().unwrap_or(Value::Null));
            set(&mut v, "weaponData", w.pointer("/weapon/weaponData").cloned().unwrap_or(Value::Null));
            set(&mut v, "attachments", json!(attachments));
            v
        })
        .collect();

    let gadgets: Vec<Value> = array(d.get("mainItemStats"))
        .map(|i| {
            let mut g = pick(i, &["nameSID", "image", "kit", "performances", "slug", "guid"]);
            let guid = i.get("guid").and_then(Value::as_str).unwrap_or("");
            set(&mut g, "descSID", locale(&d, "kititems", guid).get("desc").cloned().unwrap_or(Value::Null));
            g
        })
        .collect();

    Ok(json!({
        "weapons": weapons,
        "gadgets": gadgets,
        "kitProgress": d.get("unlockProgressionAmount"),
        "specProgress": d.get("unlockSpecializationProgressionAmount"),
        // Sitedeki "Unlock Progression": sınıf puanıyla açılan silah ve ekipmanlar
        "kitUnlocks": d.get("weaponGadgetUnlocks").and_then(Value::as_object).map(|m| {
            m.iter()
                .map(|(kit, list)| (kit.clone(), json!(array(Some(list)).filter_map(|u| resolve_unlock(&d, u)).collect::<Vec<_>>())))
                .collect::<Map<String, Value>>()
        }),
        "specUnlocks": array(d.get("unlockSpecializations")).filter_map(|u| resolve_unlock(&d, u)).collect::<Vec<_>>(),
    }))
}

/// Araçlar ve donanımları.
#[tauri::command]
pub async fn soldier_vehicles(http: State<'_, Http>, persona_id: String) -> Result<Value, String> {
    check_persona(&persona_id)?;
    let d = populate(&http.0, &format!("vehiclesPopulateStats/{persona_id}/1/")).await?;
    let keys = ["name", "slug", "guid", "category", "kills", "timeIn", "destroyXinY", "serviceStars", "serviceStarsProgress"];
    let vehicles: Vec<Value> = array(d.get("mainVehicleStats"))
        .map(|v| {
            let mut out = pick(v, &keys);
            let guid = v.get("guid").and_then(Value::as_str).unwrap_or("");
            let info = locale(&d, "vehicles", guid);
            let unlocks: Vec<Value> = array(v.get("unlocks"))
                .map(|u| {
                    let id = u.get("unlockId").and_then(Value::as_str).unwrap_or("");
                    let mut a = locale(&d, "vehicleunlocks", id);
                    set(&mut a, "id", json!(id));
                    set(&mut a, "by", unlocked_by(u));
                    a
                })
                .collect();
            set(&mut out, "nameSID", info.get("name").cloned().unwrap_or(Value::Null));
            set(&mut out, "descSID", info.get("desc").cloned().unwrap_or(Value::Null));
            set(&mut out, "image", info.get("image").cloned().unwrap_or(Value::Null));
            set(&mut out, "unlocks", json!(unlocks));
            out
        })
        .collect();
    // Sitedeki araç "Unlock Progression": kategori puanıyla açılan donanımlar
    let category_unlocks: Map<String, Value> = d
        .get("unlockProgression")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(cat, list)| {
                    let items: Vec<Value> = array(Some(list))
                        .map(|u| {
                            let id = u.get("unlockId").and_then(Value::as_str).unwrap_or("");
                            let mut a = locale(&d, "vehicleunlocks", id);
                            set(&mut a, "id", json!(id));
                            set(&mut a, "by", unlocked_by(u));
                            a
                        })
                        .collect();
                    (cat.clone(), json!(items))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(json!({
        "vehicles": vehicles,
        "categoryProgress": d.get("unlockProgressionAmount"),
        "categoryUnlocks": category_unlocks,
    }))
}

/// Yaklaşan kilitler (sitedeki "Unlocks" sayfası): en yakın kilitler ve ilerlemeleri.
#[tauri::command]
pub async fn soldier_unlocks(http: State<'_, Http>, persona_id: String) -> Result<Value, String> {
    check_persona(&persona_id)?;
    let d = populate(&http.0, &format!("upcomingUnlocksPopulateStats/{persona_id}/1/0/")).await?;
    let unlocks: Vec<Value> = array(d.get("unlocks")).filter_map(|item| resolve_unlock(&d, item)).collect();
    Ok(json!({ "unlocks": unlocks }))
}

/// Battlelog'un kilit kaydı türüne göre tek bir alt nesne doldurur; ad ve görsel
/// yanıttaki `gadgetsLocale` sözlüğünden bulunur.
fn resolve_unlock(d: &Value, item: &Value) -> Option<Value> {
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
    let (kind, cat, sub) = KINDS
        .iter()
        .find_map(|(k, c)| item.get(*k).filter(|v| v.is_object()).map(|v| (*k, *c, v)))?;
    let id = sub.get("unlockId").and_then(Value::as_str).unwrap_or("");
    let mut info = if cat.is_empty() { json!({}) } else { locale(d, cat, id) };
    // Eklentinin ait olduğu silah ya da araç
    let parent = item
        .get("parentId")
        .and_then(Value::as_str)
        .map(|p| {
            let w = locale(d, "weapons", p);
            if w.get("name").is_some_and(|n| !n.is_null()) { w } else { locale(d, "vehicles", p) }
        })
        .unwrap_or(Value::Null);
    set(&mut info, "kind", json!(kind));
    set(&mut info, "id", json!(id));
    set(&mut info, "kit", item.get("kit").cloned().unwrap_or(Value::Null));
    set(&mut info, "by", unlocked_by(sub));
    set(&mut info, "parent", parent);
    Some(info)
}

fn check_name(name: &str) -> Result<(), String> {
    let ok = !name.is_empty()
        && name.len() <= 32
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c));
    if ok { Ok(()) } else { Err("Invalid soldier name".into()) }
}

/// Kurdeleler ve madalyalar.
#[tauri::command]
pub async fn soldier_awards(http: State<'_, Http>, persona_id: String) -> Result<Value, String> {
    check_persona(&persona_id)?;
    let d = populate(&http.0, &format!("awardsPopulateStats/{persona_id}/1/")).await?;
    let award = |a: &Value| {
        json!({
            "code": a.pointer("/award/code").or_else(|| a.get("unlockId")),
            "nameSID": a.pointer("/award/stringID"),
            "descSID": a.pointer("/award/descriptionID"),
            "image": a.pointer("/award/imageName"),
            "times": a.get("timesTaken"),
            "progress": a.get("unlocked"),
            "actual": a.get("actualValue"),
            "needed": a.get("valueNeeded"),
            "unit": a.get("valueNeededUnit"),
            "timestamp": a.get("timestamp"),
            "kit": a.get("kit"),
        })
    };
    let group = |name: &str| -> Vec<Value> { array(d.pointer(&format!("/awards/{name}"))).map(award).collect() };
    Ok(json!({
        "ribbons": group("AwardGroup_Ribbons"),
        "medals": group("AwardGroup_Medals"),
        "upcoming": array(d.get("upcomingAwards")).map(award).collect::<Vec<_>>(),
    }))
}

/// Görevler (Assignments): genişleme paketlerine göre görev zincirleri ve ilerleme.
#[tauri::command]
pub async fn soldier_assignments(
    http: State<'_, Http>,
    persona_id: String,
    persona_name: String,
    user_id: String,
) -> Result<Value, String> {
    check_persona(&persona_id)?;
    check_persona(&user_id)?;
    check_name(&persona_name)?;
    let d = populate(&http.0, &format!("soldier/missionsPopulateStats/{persona_name}/{persona_id}/{user_id}/1/")).await?;
    let mission = |m: &Value| {
        let criteria: Vec<Value> = array(m.get("criterias"))
            .map(|c| {
                json!({
                    "descSID": c.get("descriptionID"),
                    "needed": c.get("completionValue"),
                    "actual": c.get("actualValue"),
                    "completion": c.get("completion"),
                    "unit": c.get("unit"),
                })
            })
            .collect();
        let rewards: Vec<Value> = array(m.get("upcomingUnlocks")).filter_map(|u| resolve_unlock(&d, u)).collect();
        json!({
            "code": m.get("code"),
            "nameSID": m.get("stringID"),
            "descSID": m.get("descriptionID"),
            "image": m.get("imageName"),
            "completion": m.get("completion"),
            "active": m.get("active"),
            "kit": m.get("kit"),
            "license": m.get("license"),
            "criteria": criteria,
            "rewards": rewards,
            // Bu görevden önce bitirilmesi gereken görevler
            "deps": array(m.get("unlockDependencies")).filter_map(|x| x.pointer("/award/code").cloned()).collect::<Vec<_>>(),
        })
    };
    let mut trees: Vec<Value> = d
        .get("missionTrees")
        .and_then(Value::as_object)
        .map(|t| {
            t.iter()
                .map(|(exp, tree)| {
                    let mut lines: Vec<Value> = array(tree.get("missionLines"))
                        .map(|l| json!(array(l.get("missions")).map(&mission).collect::<Vec<_>>()))
                        .collect();
                    // Bazı paketlerde (Premium, Armored Kill…) zincir yok; görevler tek liste.
                    if lines.is_empty() {
                        let mut all: Vec<(&String, &Value)> = tree
                            .get("missions")
                            .and_then(Value::as_object)
                            .map(|m| m.iter().collect())
                            .unwrap_or_default();
                        all.sort_by(|a, b| a.0.cmp(b.0));
                        lines.push(json!(all.into_iter().map(|(_, m)| mission(m)).collect::<Vec<_>>()));
                    }
                    json!({
                        "expansion": exp,
                        "count": tree.get("count"),
                        "layout": tree.get("layout"),
                        "completed": tree.get("completedCount"),
                        "lines": lines,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    trees.sort_by_key(|t| t.get("expansion").and_then(Value::as_str).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0));
    Ok(json!({ "trees": trees }))
}

/// Künyeler: takılı sol/sağ künye, açılmış künyeler, toplanan düşman künyeleri.
#[tauri::command]
pub async fn soldier_dogtags(
    http: State<'_, Http>,
    persona_id: String,
    persona_name: String,
    user_id: String,
) -> Result<Value, String> {
    check_persona(&persona_id)?;
    check_persona(&user_id)?;
    check_name(&persona_name)?;
    let d = populate(&http.0, &format!("soldier/dogtagsPopulateStats/{persona_name}/{persona_id}/{user_id}/1/0/")).await?;
    Ok(pick(&d, &["basic", "advanced", "unlockedDogTagsIndices", "seenDogTags", "dogtagStats", "personaClanTag"]))
}

/// Loadout: mevcut seçimler ve seçilebilecek her şey (sitedeki "Loadout" sekmesi).
/// Kilit durumu Battlelog'daki gibi: `startedWith` ya da `unlockCompletion >= 100`;
/// bu alanlar boş geldiğinde arayüz silah/kilit istatistikleriyle tamamlar.
#[tauri::command]
pub async fn soldier_loadout(
    http: State<'_, Http>,
    persona_id: String,
    persona_name: String,
    user_id: String,
) -> Result<Value, String> {
    check_persona(&persona_id)?;
    check_persona(&user_id)?;
    check_name(&persona_name)?;
    let d = populate(&http.0, &format!("soldier/loadoutPopulateStats/{persona_name}/{persona_id}/{user_id}/1/")).await?;
    // Bir öğenin açılma yolları (herhangi biri yeterli: öldürme, görev, paket lisansı…)
    let req = |item: &Value| json!(requirements(item));
    let weapons: Vec<Value> = d
        .pointer("/bf3stats/weapons")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter(|(_, w)| w.get("slot").and_then(Value::as_str).is_some_and(|s| !s.is_empty()))
                .map(|(guid, w)| {
                    let accessories: Vec<Value> = array(w.get("unlocks"))
                        .map(|u| {
                            let id = u.get("unlockId").and_then(Value::as_str).unwrap_or("");
                            let mut a = locale(&d, "weaponaccessory", id);
                            set(&mut a, "id", json!(id));
                            set(&mut a, "slot", u.get("slot").cloned().unwrap_or(Value::Null));
                            set(&mut a, "completion", u.get("unlockCompletion").cloned().unwrap_or(Value::Null));
                            set(&mut a, "req", req(u));
                            a
                        })
                        .collect();
                    json!({
                        "guid": guid, "name": w.get("name"), "nameSID": w.get("nameSID"), "image": w.get("image"),
                        "slot": w.get("slot"), "kit": w.get("kit"), "category": w.get("category"),
                        "startedWith": w.get("startedWith"), "completion": w.get("unlockCompletion"), "req": req(w),
                        "accessories": accessories,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let kititems: Map<String, Value> = d
        .get("kititemsAvailable")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(kit, items)| {
                    let list: Vec<Value> = items
                        .as_object()
                        .map(|o| {
                            o.iter()
                                .map(|(guid, i)| {
                                    let info = locale(&d, "kititems", guid);
                                    json!({
                                        "guid": guid, "slug": i.get("slug"), "image": i.get("image"), "slot": i.get("slot"),
                                        "nameSID": info.get("name"), "descSID": info.get("desc"),
                                        "startedWith": i.get("startedWith"), "completion": i.get("unlockCompletion"), "req": req(i),
                                    })
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    (kit.clone(), json!(list))
                })
                .collect()
        })
        .unwrap_or_default();
    let specs: Vec<Value> = array(d.get("soldierspecializationsAvailable"))
        .map(|s| {
            let guid = s.get("guid").and_then(Value::as_str).unwrap_or("");
            let info = locale(&d, "soldierspecializations", guid);
            json!({ "guid": guid, "image": s.get("image"), "slug": s.get("slug"), "nameSID": info.get("name"), "descSID": info.get("desc"), "completion": s.get("unlockCompletion") })
        })
        .collect();
    let vehicle_unlocks: Map<String, Value> = d
        .get("vehicleunlocksAvailable")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(cat, slots)| {
                    let slots: Map<String, Value> = slots
                        .as_object()
                        .map(|o| {
                            o.iter()
                                .map(|(slot, list)| {
                                    let items: Vec<Value> = array(Some(list))
                                        .map(|u| {
                                            let id = u.get("unlockId").and_then(Value::as_str).unwrap_or("");
                                            let mut a = locale(&d, "vehicleunlocks", id);
                                            set(&mut a, "id", json!(id));
                                            set(&mut a, "completion", u.get("unlockCompletion").cloned().unwrap_or(Value::Null));
                                            a
                                        })
                                        .collect();
                                    (slot.clone(), json!(items))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    (cat.clone(), json!(slots))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(json!({
        "current": d.get("currentLoadouts"),
        "kits": d.pointer("/loadouts/kits"),
        "vehicleCategories": d.pointer("/loadouts/vehicles"),
        "weapons": weapons,
        "kititems": kititems,
        "specs": specs,
        "vehicleUnlocks": vehicle_unlocks,
    }))
}

/* ---------- Battlelog çevirileri (rütbe ve ekipman adları) ---------- */

static STRINGS: OnceLock<HashMap<String, String>> = OnceLock::new();

/// `t['ANAHTAR']="değer";` satırlarını ayrıştırır; yalnızca istenen ön ekleri tutar.
fn parse_strings(js: &str, prefixes: &[&str]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut rest = js;
    while let Some(i) = rest.find("t['") {
        rest = &rest[i + 3..];
        let Some(key_end) = rest.find("']=\"") else { break };
        let key = &rest[..key_end];
        rest = &rest[key_end + 4..];
        // değerin sonu: kaçışsız ilk tırnak
        let mut end = None;
        let mut escaped = false;
        for (j, c) in rest.char_indices() {
            match c {
                '\\' if !escaped => escaped = true,
                '"' if !escaped => { end = Some(j); break; }
                _ => escaped = false,
            }
        }
        let Some(end) = end else { break };
        if prefixes.iter().any(|p| key.starts_with(p)) {
            out.insert(key.to_string(), rest[..end].replace("\\\"", "\"").replace("\\'", "'"));
        }
        rest = &rest[end..];
    }
    out
}

#[tauri::command]
pub async fn bf3_strings(http: State<'_, Http>) -> Result<HashMap<String, String>, String> {
    if let Some(s) = STRINGS.get() {
        return Ok(s.clone());
    }
    let prefix = static_prefix(http.clone()).await?;
    let js = http
        .0
        .get(format!("{prefix}/public/dynamic/bf3/en_US.js"))
        .send()
        .await
        .map_err(|e| format!("Couldn't load Battlelog strings: {e}"))?
        .text()
        .await
        .map_err(|e| e.to_string())?;
    let map = parse_strings(&js, &["BF3_ID_P_", "BF3_ID_DT_", "BF3_ID_XP", "BF3_ID_PRE"]);
    if map.is_empty() {
        return Err("Couldn't read Battlelog strings".into());
    }
    Ok(STRINGS.get_or_init(|| map).clone())
}

#[cfg(test)]
mod tests {
    use super::parse_strings;

    #[test]
    fn parses_translation_lines() {
        let js = r#"(function(t) {
t['BF3_ID_P_RANK08_NAME']="LANCE CORPORAL 3 STAR";
t['OTHER']="x";
t['BF3_ID_P_INAME_SOFLAM']="SOF\"LAM";
})"#;
        let m = parse_strings(js, &["BF3_ID_P_"]);
        assert_eq!(m.len(), 2);
        assert_eq!(m["BF3_ID_P_RANK08_NAME"], "LANCE CORPORAL 3 STAR");
        assert_eq!(m["BF3_ID_P_INAME_SOFLAM"], "SOF\"LAM");
    }
}
