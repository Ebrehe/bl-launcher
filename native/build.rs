//! Embeds bl-tunnel.exe and steam_api64.dll (see src/vu.rs).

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

/// The exe's icon (Explorer, taskbar, shortcuts); the window icon is set in window.rs.
fn embed_icon() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico");
    if let Err(e) = res.compile() {
        println!("cargo:warning=icon not embedded: {e}");
    }
}

fn main() {
    embed_tunnel();
    embed_icon();
}
