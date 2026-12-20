#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod app;
mod config;
mod engine;
mod platform;
mod screens;
mod supercell;
mod theme;
mod tgws;
mod tunnel;
mod widgets;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--headless") {
        if let Err(error) = app::run_headless(&args) {
            eprintln!("Ошибка: {error}");
            std::process::exit(1);
        }
    } else if let Err(error) = app::run_gui() {
        eprintln!("Ошибка окна: {error}");
        std::process::exit(1);
    }
}
