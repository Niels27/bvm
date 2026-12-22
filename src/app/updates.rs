//! When to look for a new release, and how the panel offers and installs it.

use super::{Overlay, accent, quit, round, strong, text_dim, text_link, theme};
use crate::{config, update};
use eframe::egui::{self, RichText};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const DAY_SECS: u64 = 24 * 60 * 60;

pub struct Updates {
    state: Mutex<update::State>,
    /// The answer to the last thing the user asked for.
    status: Mutex<Option<String>>,
    busy: AtomicBool,
    /// A downloaded and verified exe, waiting for the UI thread to swap it in.
    ready: Mutex<Option<PathBuf>>,
    /// The important-release prompt was answered this session, and its "don't remind me" box.
    later: AtomicBool,
    skip: AtomicBool,
}

impl Updates {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(update::load_state()),
            status: Mutex::default(),
            busy: AtomicBool::new(false),
            ready: Mutex::default(),
            later: AtomicBool::new(false),
            skip: AtomicBool::new(false),
        }
    }

    pub fn available(&self) -> Option<update::Release> {
        self.state.lock().unwrap().release.clone()
    }
}

/// Checks about half a minute after start and then once a day, unless that is turned off.
pub fn start(overlay: Arc<Overlay>) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(30));
        loop {
            let wanted = overlay.shared.config.lock().unwrap().check_updates;
            let last = overlay.updates.state.lock().unwrap().last_check;
            if wanted && update::unix_now().saturating_sub(last) >= DAY_SECS {
                check(&overlay, false);
            }
            std::thread::sleep(Duration::from_secs(60 * 60));
        }
    });
}

/// Blocks on the network; `manual` also reports "up to date" and failures to the user.
fn check(overlay: &Overlay, manual: bool) {
    let updates = &overlay.updates;
    let status = match update::check() {
        Ok(release) => {
            let none = release.is_none();
            let mut state = updates.state.lock().unwrap();
            state.last_check = update::unix_now();
            state.release = release;
            if let Err(e) = update::save_state(&state) {
                crate::log(&format!("saving the update state: {e}"));
            }
            none.then(|| "This is the latest version.".to_string())
        }
        Err(e) => {
            crate::log(&format!("checking for updates: {e}"));
            Some("Couldn't check for updates.".to_string())
        }
    };
    if manual {
        *updates.status.lock().unwrap() = status;
    }
    overlay.ctx.request_repaint();
}

/// Runs `job` off the UI thread, one at a time.
fn in_background(overlay: &Arc<Overlay>, job: impl FnOnce(&Overlay) + Send + 'static) {
    if overlay.updates.busy.swap(true, Ordering::Relaxed) {
        return;
    }
    let overlay = overlay.clone();
    std::thread::spawn(move || {
        job(&overlay);
        overlay.updates.busy.store(false, Ordering::Relaxed);
        overlay.ctx.request_repaint();
    });
}

/// Downloads the offered release; `apply` installs it once it has arrived.
pub fn install(overlay: &Arc<Overlay>) {
    let Some(release) = overlay.updates.available() else { return };
    *overlay.updates.status.lock().unwrap() = Some("Downloading…".into());
    in_background(overlay, move |overlay| {
        let result = std::env::current_exe()
            .map_err(|e| update::DownloadError::Other(e.to_string()))
            .and_then(|exe| update::download(&release, &exe));
        let status = match result {
            Ok(path) => {
                *overlay.updates.ready.lock().unwrap() = Some(path);
                None
            }
            Err(update::DownloadError::NotWritable) => {
                update::open_page(&release.page);
                Some("BVM's folder is read-only; download the new version from the page that opened.".to_string())
            }
            Err(update::DownloadError::Other(e)) => {
                crate::log(&format!("downloading the update: {e}"));
                Some("The update couldn't be downloaded. Details are in bvm.log.".to_string())
            }
        };
        *overlay.updates.status.lock().unwrap() = status;
    });
}

/// Called on the UI thread: swaps in a downloaded exe and restarts into it.
pub fn apply(overlay: &Overlay) {
    let Some(new) = overlay.updates.ready.lock().unwrap().take() else { return };
    let started = std::env::current_exe().map_err(|e| e.to_string()).and_then(|exe| {
        update::install(&new, &exe)?;
        std::process::Command::new(&exe)
            .arg(update::AFTER_UPDATE_ARG)
            .arg(std::process::id().to_string())
            .spawn()
            .map_err(|e| format!("Installed, but the new version didn't start: {e}"))
    });
    match started {
        Ok(_) => quit(&overlay.shared),
        Err(e) => {
            crate::log(&e);
            *overlay.updates.status.lock().unwrap() = Some(e);
        }
    }
}

/// The prompt for a release marked important, at the top of the panel.
pub fn prompt(ui: &mut egui::Ui, overlay: &Arc<Overlay>) {
    let updates = &overlay.updates;
    let Some(release) = updates.available() else { return };
    if !release.important || updates.later.load(Ordering::Relaxed) || updates.state.lock().unwrap().skip == release.version {
        return;
    }
    egui::Frame::new().fill(accent().gamma_multiply(0.18)).stroke(theme::card_edge()).corner_radius(round(10)).inner_margin(8).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(format!("Version {} has an important fix.", release.version)).color(strong()));
        ui.horizontal(|ui| {
            if ui.button("Update now").clicked() {
                updates.later.store(true, Ordering::Relaxed);
                install(overlay);
            }
            if ui.button("Later").clicked() {
                updates.later.store(true, Ordering::Relaxed);
                if updates.skip.load(Ordering::Relaxed) {
                    let mut state = updates.state.lock().unwrap();
                    state.skip = release.version.clone();
                    if let Err(e) = update::save_state(&state) {
                        crate::log(&format!("saving the update state: {e}"));
                    }
                }
            }
            let mut skip = updates.skip.load(Ordering::Relaxed);
            if ui.checkbox(&mut skip, "Don't remind me about this version").changed() {
                updates.skip.store(skip, Ordering::Relaxed);
            }
        });
    });
    ui.add_space(8.0);
}

/// The version and update controls at the bottom of Settings.
pub fn footer(ui: &mut egui::Ui, overlay: &Arc<Overlay>) {
    ui.label(RichText::new(format!("Version {}", update::current())).size(12.0).color(text_dim()));
    match overlay.updates.available() {
        Some(r) => {
            if text_link(ui, &format!("Update to {}", r.version)).clicked() {
                install(overlay);
            }
        }
        None => {
            if text_link(ui, "Check for updates").clicked() {
                *overlay.updates.status.lock().unwrap() = Some("Checking…".into());
                in_background(overlay, |o| check(o, true));
            }
        }
    }
    // Close to the link, so the box reads as part of it.
    ui.add_space(-6.0);
    let mut cfg = overlay.shared.config.lock().unwrap();
    if ui.checkbox(&mut cfg.check_updates, "Daily").on_hover_text("Look for a new version once a day").changed() {
        config::save(&cfg);
    }
}

/// The answer to the last request.
pub fn settings(ui: &mut egui::Ui, overlay: &Overlay) {
    if let Some(status) = overlay.updates.status.lock().unwrap().clone() {
        ui.label(RichText::new(status).size(12.0).color(text_dim()));
    }
}
