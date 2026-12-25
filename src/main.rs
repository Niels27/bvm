// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod blur;
mod config;
mod devices;
mod shortcuts;
mod spatial;
mod update;
mod win;

use std::io::Write;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};

/// The full name, for the window, tray tooltips and the exe's description.
pub const TITLE: &str = "BVM - Better Volume Mixer";

/// Appends a line to %APPDATA%\BVM\bvm.log (trimmed when it passes 256 KB).
pub fn log(msg: &str) {
    let path = config::dir().join("bvm.log");
    let _ = std::fs::create_dir_all(config::dir());
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
        let _ = std::fs::remove_file(&path);
    }
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "[{secs}] {msg}");
    }
    #[cfg(debug_assertions)]
    eprintln!("{msg}");
}

fn main() {
    // Started by an update: let the old version finish closing before claiming the single instance.
    let args: Vec<String> = std::env::args().collect();
    if let Some(pid) = args.iter().position(|a| a == update::AFTER_UPDATE_ARG).and_then(|i| args.get(i + 1)?.parse().ok()) {
        update::wait_for_exit(pid);
    }
    if !win::claim_single_instance() {
        return; // shortcut: a second launch just exits; it could signal the running one to open instead.
    }
    let start_visible = !std::env::args().any(|a| a == "--hidden");
    if let Ok(exe) = std::env::current_exe() {
        update::clean_up(&exe);
    }
    config::migrate_from_sam();
    win::migrate_autostart();

    let shared = Arc::new(audio::Shared {
        config: Mutex::new(config::load()),
        snapshot: Mutex::default(),
        icons: Mutex::default(),
        levels: Mutex::default(),
        notice: Mutex::default(),
        visible: AtomicBool::new(false),
        ctx: OnceLock::new(),
    });
    let (tx, rx) = std::sync::mpsc::channel();
    audio::spawn(shared.clone(), rx);

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_decorations(false)
            // Can only be asked for up front; the Opacity setting decides how much shows through.
            .with_transparent(true)
            .with_taskbar(false)
            .with_always_on_top()
            .with_resizable(false)
            .with_active(false)
            // eframe shows the window after its first frame; keep that frame off-screen.
            .with_position([-32000.0, -32000.0])
            .with_inner_size([app::WIDTH, 300.0]),
        ..Default::default()
    };
    let app_shared = shared.clone();
    let result = eframe::run_native(
        TITLE,
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, app_shared, tx, start_visible)?))),
    );
    if let Err(e) = result {
        log(&format!("window failed: {e}"));
    }
    config::save(&shared.config.lock().unwrap());
}

