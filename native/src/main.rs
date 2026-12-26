#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! BL Launcher (native): egui window, Battlelog over plain HTTP; a WebView only while signing in.

mod api;
mod bots;
mod conpty;
mod app;
mod countries;
mod data;
mod filters;
mod friends;
mod gamepad;
mod game;
mod gear;
mod images;
mod instance;
mod join;
mod login;
mod session;
mod private_page;
mod settings_page;
mod single;
mod soldier;
mod soldier_page;
mod steam;
mod tools;
mod update;
mod vu;
mod vu_list;
mod window;
mod wine;

fn main() -> Result<(), String> {
    // Started by Steam (launch option): pass game starts through, open the launcher for Play.
    if let Some(code) = steam::handle_args() {
        std::process::exit(code);
    }
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--login") {
        login::run(args.iter().any(|a| a == "--silent"));
    }
    // Instance selection for scripts/helpers: --instance <id>, --dir <folder>, --prefix <path>.
    let arg_value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str);
    if let Some(id) = arg_value("--instance") {
        let _ = instance::select(id);
    } else if let Some(dir) = arg_value("--dir") {
        let _ = instance::set_manual_dir(dir);
    } else if let Some(prefix) = arg_value("--prefix") {
        let _ = instance::select_prefix(prefix);
    }
    update::after_start(&args);
    if !single::acquire() {
        return Ok(());
    }
    steam::after_start();
    let options = window::Options {
        title: "BL Launcher".into(),
        size: (1320.0, 820.0),
        min_size: (960.0, 560.0),
    };
    let r = window::run(options, |ctx| {
        egui_extras::install_image_loaders(ctx);
        app::App::new(ctx)
    });
    // The window closed: stop the private server and the Steam tunnels with it.
    vu::vu().stop_all();
    r
}
