/// The Steam tunnel and its DLL are embedded in the launcher (single exe; see src/vu.rs).
/// Build the `tunnel` crate first (`cargo build --release` in ../tunnel); without it the
/// launcher still builds, with empty files and the Private page reporting the tunnel missing.
fn embed_tunnel() {
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let tunnel = std::path::Path::new("../tunnel/target/release");
    let dll = std::fs::read_dir(std::env::var("USERPROFILE").unwrap_or_default() + r"\.cargo\registry\src")
        .ok()
        .and_then(|mut it| it.next())
        .and_then(|e| e.ok())
        .map(|e| e.path().join(r"steamworks-sys-0.13.0\lib\steam\redistributable_bin\win64\steam_api64.dll"));
    for (env, src) in [
        ("BL_TUNNEL_EXE", Some(tunnel.join("bl-tunnel.exe"))),
        ("BL_STEAM_DLL", tunnel.join("steam_api64.dll").is_file().then(|| tunnel.join("steam_api64.dll")).or(dll)),
    ] {
        let path = match src {
            Some(p) if p.is_file() => {
                println!("cargo:rerun-if-changed={}", p.display());
                std::fs::canonicalize(&p).unwrap()
            }
            _ => {
                let empty = out.join(format!("{env}.empty"));
                std::fs::write(&empty, b"").unwrap();
                println!("cargo:warning={env}: not found, building without the Steam tunnel");
                empty
            }
        };
        println!("cargo:rustc-env={env}={}", path.display());
    }
}

fn main() {
    embed_tunnel();
    // Komutları tek tek izin verilebilir yapar; böylece Battlelog sayfası yalnızca
    // `session_report` çağırabilir (bkz. capabilities/).
    const COMMANDS: &[&str] = &[
        "list_servers",
        "server_regions",
        "static_prefix",
        "server_detail",
        "real_player_counts",
        "ping_servers",
        "join_server",
        "leave_queue",
        "ugm_action",
        "start_campaign",
        "start_coop",
        "coop_missions",
        "search_players",
        "user_personas",
        "image_cache_info",
        "clear_image_cache",
        "fix_another_game",
        "game_starting",
        "open_battlelog",
        "session_state",
        "session_report",
        "session_reply",
        "favourite_servers",
        "history_servers",
        "toggle_favourite",
        "friends",
        "friend_action",
        "soldier_overview",
        "soldier_weapons",
        "soldier_vehicles",
        "soldier_unlocks",
        "soldier_awards",
        "soldier_assignments",
        "soldier_dogtags",
        "soldier_loadout",
        "save_dogtags",
        "use_loadout",
        "game_activity",
        "bf3_strings",
        "game_tools_status",
        "hudfix_latest",
        "hudfix_install",
        "hudfix_uninstall",
        "hudfix_prepare",
        "fix_ea_license",
        "vu_status",
        "vu_host_start",
        "vu_set_guid",
        "vu_host_stop",
        "vu_friends",
        "vu_public_servers",
        "vu_bots_status",
        "steam_launch_status",
        "perf_settings",
        "set_hardware_acceleration",
        "steam_launch_setup",
        "vu_bots_install",
        "vu_join",
        "vu_join_stop",
        "vu_join_own",
        "vu_open_instance",
        "pb_install",
        "pb_setup",
        "open_game_folder",
    ];
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("tauri build");
}
