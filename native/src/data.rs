//! Generated from ui/data.js (map and game mode names). Do not edit by hand.

pub const MAPS: &[(&str, &str)] = &[
    ("MP_001", "Grand Bazaar"),
    ("MP_003", "Tehran Highway"),
    ("MP_007", "Caspian Border"),
    ("MP_011", "Seine Crossing"),
    ("MP_012", "Operation Firestorm"),
    ("MP_013", "Damavand Peak"),
    ("MP_017", "Noshahr Canals"),
    ("MP_018", "Kharg Island"),
    ("MP_Subway", "Operation Métro"),
    ("XP1_001", "Strike at Karkand"),
    ("XP1_002", "Gulf of Oman"),
    ("XP1_003", "Sharqi Peninsula"),
    ("XP1_004", "Wake Island"),
    ("XP2_Factory", "Scrapmetal"),
    ("XP2_Office", "Operation 925"),
    ("XP2_Palace", "Donya Fortress"),
    ("XP2_Skybar", "Ziba Tower"),
    ("XP3_Alborz", "Alborz Mountains"),
    ("XP3_Desert", "Bandar Desert"),
    ("XP3_Shield", "Armored Shield"),
    ("XP3_Valley", "Death Valley"),
    ("XP4_FD", "Markaz Monolith"),
    ("XP4_Parl", "Azadi Palace"),
    ("XP4_Quake", "Epicenter"),
    ("XP4_Rubble", "Talah Market"),
    ("XP5_001", "Operation Riverside"),
    ("XP5_002", "Nebandan Flats"),
    ("XP5_003", "Kiasar Railroad"),
    ("XP5_004", "Sabalan Pipeline"),
];

pub const MODES: &[(u32, &str)] = &[
    (64, "Conquest Large"),
    (1, "Conquest"),
    (128, "Conquest Assault Large"),
    (256, "Conquest Assault"),
    (2, "Rush"),
    (4, "Squad Rush"),
    (8, "Squad Deathmatch"),
    (32, "Team Deathmatch"),
    (2048, "TDM Close Quarters"),
    (512, "Gun Master"),
    (1024, "Domination"),
    (131072, "Tank Superiority"),
    (4194304, "Scavenger"),
    (524288, "Capture the Flag"),
    (8388608, "Air Superiority"),
];

pub fn map_name(id: &str) -> &str {
    MAPS.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(id))
        .map(|(_, v)| *v)
        .unwrap_or(id)
}

pub fn mode_name(id: u32) -> &'static str {
    MODES
        .iter()
        .find(|(k, _)| *k == id)
        .map(|(_, v)| *v)
        .unwrap_or("Custom")
}
