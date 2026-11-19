//! Server browser filters: the same query Battlelog's filter form builds (and the Tauri
//! launcher's `Filters::query`), kept on disk between runs, and the left filter panel.

use std::collections::{BTreeMap, BTreeSet};

use egui::{Color32, RichText};
use serde::{Deserialize, Serialize};

use crate::data;

pub const FREE_SLOTS: &[(u32, &str)] = &[
    (16, "Full"),
    (1, "1-5"),
    (2, "6-10"),
    (4, "10+"),
    (8, "Empty"),
];
pub const PRESETS: &[(u32, &str)] = &[(1, "Normal"), (2, "Hardcore"), (4, "Infantry Only")];
pub const EXPANSIONS: &[(u32, &str)] = &[
    (0, "Battlefield 3"),
    (512, "Back to Karkand"),
    (2048, "Close Quarters"),
    (4096, "Armored Kill"),
    (8192, "Aftermath"),
    (16384, "End Game"),
];
pub const GAME_SIZES: &[(u32, &str)] = &[
    (16, "16"),
    (24, "24"),
    (32, "32"),
    (48, "48"),
    (64, "64"),
    (0, "Other"),
];
pub const REGIONS: &[(u32, &str)] = &[
    (16, "Europe"),
    (1, "North America"),
    (32, "Asia"),
    (2, "South America"),
    (64, "Oceania"),
    (8, "Africa"),
    (4, "Antarctica"),
];
const MAP_GROUPS: &[(&str, &str)] = &[
    ("MP_", "Battlefield 3"),
    ("XP1_", "Back to Karkand"),
    ("XP2_", "Close Quarters"),
    ("XP3_", "Armored Kill"),
    ("XP4_", "Aftermath"),
    ("XP5_", "End Game"),
];

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Filters {
    pub slots: BTreeSet<u32>,
    pub expansions: BTreeSet<u32>,
    pub presets: BTreeSet<u32>,
    pub sizes: BTreeSet<u32>,
    pub modes: BTreeSet<u32>,
    pub maps: BTreeSet<String>,
    pub countries: BTreeSet<String>,
    pub premium: Option<bool>,
    pub ranked: Option<bool>,
    pub password: Option<bool>,
}

impl Default for Filters {
    fn default() -> Self {
        Filters {
            // Everything except empty servers, like Battlelog.
            slots: [16, 1, 2, 4].into_iter().collect(),
            expansions: BTreeSet::new(),
            presets: BTreeSet::new(),
            sizes: BTreeSet::new(),
            modes: BTreeSet::new(),
            maps: BTreeSet::new(),
            countries: BTreeSet::new(),
            premium: None,
            ranked: None,
            password: None,
        }
    }
}

fn file() -> std::path::PathBuf {
    crate::session::data_dir().join("filters.json")
}

impl Filters {
    pub fn load() -> Self {
        std::fs::read_to_string(file())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(crate::session::data_dir());
        let _ = std::fs::write(file(), serde_json::to_string(self).unwrap_or_default());
    }

    /// Query string for getAutoBrowseServers (only safe tokens get in).
    pub fn query(&self) -> String {
        let token = |s: &str, max: usize| {
            !s.is_empty()
                && s.len() <= max
                && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        };
        let mut q = vec!["filtered=1".to_string(), "expand=1".to_string()];
        for (name, set) in [
            ("slots", &self.slots),
            ("gameexpansions", &self.expansions),
            ("gamepresets", &self.presets),
            ("gameSize", &self.sizes),
            ("gamemodes", &self.modes),
        ] {
            q.extend(set.iter().map(|v| format!("{name}={v}")));
        }
        q.extend(
            self.maps
                .iter()
                .filter(|m| token(m, 32))
                .map(|m| format!("maps={m}")),
        );
        for (name, v) in [
            ("premium", self.premium),
            ("ranked", self.ranked),
            ("password", self.password),
        ] {
            if let Some(on) = v {
                q.push(format!("{name}={}", u8::from(on)));
            }
        }
        let cc: Vec<&String> = self
            .countries
            .iter()
            .filter(|c| c.len() == 2 && token(c, 2))
            .collect();
        if !cc.is_empty() {
            q.push("useLocation=1".into());
            q.push(format!(
                "country={}",
                cc.iter()
                    .map(|c| c.as_str())
                    .collect::<Vec<_>>()
                    .join("%7C")
            ));
        }
        q.join("&")
    }

    fn count(&self) -> usize {
        let slots = if self.slots == Filters::default().slots {
            0
        } else {
            1
        };
        slots
            + [
                self.expansions.len(),
                self.presets.len(),
                self.sizes.len(),
                self.modes.len(),
                self.maps.len(),
                self.countries.len(),
            ]
            .iter()
            .filter(|n| **n > 0)
            .count()
            + [self.premium, self.ranked, self.password]
                .iter()
                .filter(|v| v.is_some())
                .count()
    }
}

fn check_set<T: Ord + Clone>(
    ui: &mut egui::Ui,
    set: &mut BTreeSet<T>,
    value: T,
    label: &str,
) -> bool {
    let mut on = set.contains(&value);
    if ui.checkbox(&mut on, label).changed() {
        if on {
            set.insert(value);
        } else {
            set.remove(&value);
        }
        return true;
    }
    false
}

fn group<R>(
    ui: &mut egui::Ui,
    title: &str,
    active: usize,
    open: bool,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let text = if active > 0 {
        RichText::new(format!("{title}  ({active})")).color(Color32::from_rgb(0xf0, 0xa0, 0x30))
    } else {
        RichText::new(title)
    };
    egui::CollapsingHeader::new(text.size(12.0).strong())
        .id_salt(title)
        .default_open(open)
        .show(ui, body)
        .body_returned
}

fn tri(ui: &mut egui::Ui, label: &str, v: &mut Option<bool>) -> bool {
    let before = *v;
    ui.horizontal(|ui| {
        ui.label(label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            egui::ComboBox::from_id_salt(label)
                .width(70.0)
                .selected_text(match v {
                    None => "Any",
                    Some(true) => "Yes",
                    Some(false) => "No",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(v, None, "Any");
                    ui.selectable_value(v, Some(true), "Yes");
                    ui.selectable_value(v, Some(false), "No");
                });
        });
    });
    before != *v
}

/// The filter panel. `regions`: region id → country codes (from Battlelog). Returns true when
/// something changed (the list is then reloaded).
pub fn panel(
    ui: &mut egui::Ui,
    f: &mut Filters,
    regions: &BTreeMap<u32, Vec<String>>,
    flag: &dyn Fn(&mut egui::Ui, &str),
    logo: &dyn Fn(&mut egui::Ui, u32),
) -> bool {
    let mut changed = false;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(4.0);
            changed |= group(
                ui,
                "FREE SLOTS",
                usize::from(f.slots != Filters::default().slots),
                true,
                |ui| {
                    FREE_SLOTS
                        .iter()
                        .fold(false, |c, (id, l)| check_set(ui, &mut f.slots, *id, l) | c)
                },
            )
            .unwrap_or(false);
            changed |= group(ui, "PRESET", f.presets.len(), true, |ui| {
                PRESETS.iter().fold(false, |c, (id, l)| {
                    check_set(ui, &mut f.presets, *id, l) | c
                })
            })
            .unwrap_or(false);
            changed |= group(ui, "MODE", f.modes.len(), false, |ui| {
                data::MODES
                    .iter()
                    .fold(false, |c, (id, l)| check_set(ui, &mut f.modes, *id, l) | c)
            })
            .unwrap_or(false);
            changed |= group(ui, "MAP", f.maps.len(), false, |ui| {
                let mut c = false;
                for (prefix, name) in MAP_GROUPS {
                    ui.label(
                        RichText::new(*name)
                            .size(11.0)
                            .color(Color32::from_rgb(0x84, 0x96, 0xa6)),
                    );
                    for (id, label) in data::MAPS.iter().filter(|(id, _)| id.starts_with(prefix)) {
                        c |= check_set(ui, &mut f.maps, id.to_string(), label);
                    }
                }
                c
            })
            .unwrap_or(false);
            changed |= group(ui, "GAME / EXPANSION", f.expansions.len(), false, |ui| {
                // Battlelog's pack logos next to the check boxes (the base game has its own too).
                EXPANSIONS.iter().fold(false, |c, (id, l)| {
                    ui.horizontal(|ui| {
                        let ch = check_set(ui, &mut f.expansions, *id, "");
                        let _ = l;
                        logo(ui, *id);
                        ch
                    })
                    .inner
                        | c
                })
            })
            .unwrap_or(false);
            changed |= group(ui, "GAME SIZE", f.sizes.len(), false, |ui| {
                ui.horizontal_wrapped(|ui| {
                    GAME_SIZES
                        .iter()
                        .fold(false, |c, (id, l)| check_set(ui, &mut f.sizes, *id, l) | c)
                })
                .inner
            })
            .unwrap_or(false);
            let details = [f.premium, f.ranked, f.password]
                .iter()
                .filter(|v| v.is_some())
                .count();
            changed |= group(ui, "DETAILS", details, false, |ui| {
                tri(ui, "Premium", &mut f.premium)
                    | tri(ui, "Ranked", &mut f.ranked)
                    | tri(ui, "Password", &mut f.password)
            })
            .unwrap_or(false);
            changed |= group(ui, "REGION", f.countries.len(), false, |ui| {
                if regions.is_empty() {
                    ui.label(RichText::new("Loading regions…").color(Color32::GRAY));
                    return false;
                }
                let mut c = false;
                for (rid, rname) in REGIONS {
                    let Some(list) = regions.get(rid).filter(|l| !l.is_empty()) else {
                        continue;
                    };
                    let all = list.iter().all(|cc| f.countries.contains(cc));
                    let mut on = all;
                    if ui
                        .checkbox(&mut on, RichText::new(*rname).strong())
                        .changed()
                    {
                        for cc in list {
                            if on {
                                f.countries.insert(cc.clone());
                            } else {
                                f.countries.remove(cc);
                            }
                        }
                        c = true;
                    }
                    ui.indent(rname, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for cc in list {
                                let mut on = f.countries.contains(cc);
                                ui.horizontal(|ui| {
                                    if ui.checkbox(&mut on, "").changed() {
                                        if on {
                                            f.countries.insert(cc.clone());
                                        } else {
                                            f.countries.remove(cc);
                                        }
                                        c = true;
                                    }
                                    flag(ui, cc);
                                    ui.label(RichText::new(cc.to_uppercase()).size(11.0));
                                });
                            }
                        });
                    });
                }
                c
            })
            .unwrap_or(false);
            ui.add_space(8.0);
            if f.count() > 0 && ui.button("Reset filters").clicked() {
                *f = Filters::default();
                changed = true;
            }
        });
    if changed {
        f.save();
    }
    changed
}

#[cfg(test)]
mod tests {
    #[test]
    fn query_matches_battlelog() {
        let mut f = super::Filters::default();
        f.maps.insert("MP_Subway".into());
        f.maps.insert("bad&x=1".into());
        f.countries.insert("de".into());
        f.countries.insert("ru".into());
        f.ranked = Some(true);
        let q = f.query();
        assert!(q.starts_with("filtered=1&expand=1&slots=1&slots=2&slots=4&slots=16"));
        assert!(q.contains("maps=MP_Subway") && !q.contains("bad"));
        assert!(q.contains("ranked=1") && q.ends_with("useLocation=1&country=de%7Cru"));
    }
}
