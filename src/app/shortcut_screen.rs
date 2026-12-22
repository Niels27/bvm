//! Registering the global shortcuts, recording new ones and the "Shortcuts" screen.

use super::{App, Overlay, heading, pretty, text_link};
use crate::config::{self, Action, PROFILE_NAMES, PROFILES, Shortcut};
use crate::{shortcuts, win};
use eframe::egui::{self, RichText, Vec2};
use global_hotkey::hotkey::HotKey;

/// Widths of a row's label and its key button.
const LABEL_W: f32 = 146.0;
const KEY_W: f32 = 170.0;

/// Which shortcut the next key press is recorded for.
#[derive(Clone, PartialEq)]
pub enum Capture {
    /// The one that opens the panel.
    Open,
    Action(Action),
    /// The n-th "chosen apps" shortcut in the config.
    Apps(usize),
}

/// The keys a fresh install has for this shortcut, if BVM presets one.
fn default_keys(target: &Capture) -> Option<String> {
    let d = config::Config::default();
    match target {
        Capture::Open => Some(d.hotkey),
        Capture::Action(a) => d.shortcuts.into_iter().find(|s| &s.action == a).map(|s| s.keys),
        Capture::Apps(_) => None,
    }
}

/// Runs the action of a pressed shortcut, working from the latest snapshot.
pub fn run(overlay: &Overlay, action: &Action) {
    if *action == Action::OpenDevices {
        overlay.toggle_devices();
        return;
    }
    let front = win::foreground_exe().or_else(|| overlay.came_from.lock().unwrap().clone());
    let snap = overlay.shared.snapshot.lock().unwrap().clone();
    let cfg = overlay.shared.config.lock().unwrap().clone();
    for cmd in shortcuts::resolve(action, &snap, &cfg, front.as_deref()) {
        let _ = overlay.tx.send(cmd);
    }
}

fn label_of(action: &Action) -> String {
    match action {
        Action::OpenDevices => "Open on Devices".into(),
        Action::MuteAll => "Mute all sound".into(),
        Action::MasterUp => "Master volume up".into(),
        Action::MasterDown => "Master volume down".into(),
        Action::FrontMute => "Mute app in front".into(),
        Action::FrontUp => "App in front louder".into(),
        Action::FrontDown => "App in front quieter".into(),
        Action::MuteApps(_) => "Mute chosen apps".into(),
        Action::MuteMic => "Mute microphone".into(),
        Action::NextMic => "Next microphone".into(),
        Action::Mic(_) => "a microphone".into(),
        Action::NextOutput => "Next output".into(),
        Action::Output(_) => "an output".into(),
        Action::NextProfile => "Next profile".into(),
        Action::Profile(p) => format!("Profile {}", PROFILE_NAMES[(*p).min(PROFILES - 1)]),
    }
}

impl App {
    /// (Re-)registers every extra shortcut in the config. Returns what couldn't be registered.
    pub(super) fn register_shortcuts(&mut self) -> Option<String> {
        self.unregister_shortcuts();
        let list = self.overlay.shared.config.lock().unwrap().shortcuts.clone();
        let mut failed = None;
        for s in list.iter().filter(|s| !s.keys.is_empty()) {
            let ok = s.keys.parse::<HotKey>().ok().filter(|k| self.hotkeys.register(*k).is_ok());
            match ok {
                Some(k) => {
                    self.registered.push(k);
                    self.actions.lock().unwrap().insert(k.id(), s.action.clone());
                }
                None => {
                    crate::log(&format!("registering shortcut {}", s.keys));
                    failed = Some(format!("{} is already used by another app.", pretty(&s.keys)));
                }
            }
        }
        failed
    }

    fn unregister_shortcuts(&mut self) {
        for k in self.registered.drain(..) {
            let _ = self.hotkeys.unregister(k);
        }
        self.actions.lock().unwrap().clear();
    }

    fn start_capture(&mut self, target: Capture) {
        self.cancel_capture();
        self.capturing = Some(target);
        self.error = None;
        // Free every shortcut so pressing one again can be recorded.
        if let Some(h) = self.hotkey {
            let _ = self.hotkeys.unregister(h);
        }
        self.unregister_shortcuts();
    }

    pub(super) fn cancel_capture(&mut self) {
        if self.capturing.take().is_some() {
            self.restore_hotkeys();
        }
    }

    fn restore_hotkeys(&mut self) {
        let open = self.overlay.shared.config.lock().unwrap().hotkey.clone();
        if let Err(e) = self.set_hotkey(&open) {
            self.error = Some(e);
        }
        if let Some(e) = self.register_shortcuts() {
            self.error = Some(e);
        }
    }

    pub(super) fn capture_keys(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            })
        });
        let Some((key, mods)) = pressed else { return };
        let Some(target) = self.capturing.take() else { return };
        if key != egui::Key::Escape || !mods.is_none() {
            let mut spec = String::new();
            for (on, name) in [(mods.ctrl, "ctrl+"), (mods.alt, "alt+"), (mods.shift, "shift+")] {
                if on {
                    spec.push_str(name);
                }
            }
            spec.push_str(key.name());
            if let Err(e) = self.assign(&target, &spec) {
                self.error = Some(e);
            }
        }
        let failed = self.error.clone();
        self.restore_hotkeys();
        self.error = failed.or(self.error.take());
    }

    /// Saves `spec` for `target`, unless BVM already uses it or Windows won't hand it over.
    fn assign(&mut self, target: &Capture, spec: &str) -> Result<(), String> {
        let parsed: HotKey = spec.parse().map_err(|_| format!("\"{spec}\" can't be used as a shortcut."))?;
        let mut cfg = self.overlay.shared.config.lock().unwrap();
        let same = |keys: &str| keys.parse::<HotKey>().is_ok_and(|k| k.id() == parsed.id());
        let index = match target {
            Capture::Open => None,
            Capture::Action(a) => cfg.shortcuts.iter().position(|s| &s.action == a),
            Capture::Apps(i) => Some(*i),
        };
        if *target != Capture::Open && same(&cfg.hotkey) {
            return Err(format!("{} already opens BVM.", pretty(spec)));
        }
        if let Some((_, other)) = cfg.shortcuts.iter().enumerate().find(|(i, s)| Some(*i) != index && same(&s.keys)) {
            return Err(format!("{} is already used for: {}.", pretty(spec), label_of(&other.action)));
        }
        if self.hotkeys.register(parsed).is_err() {
            return Err(format!("{} is already used by another app.", pretty(spec)));
        }
        let _ = self.hotkeys.unregister(parsed);
        match (target, index) {
            (Capture::Open, _) => cfg.hotkey = spec.to_string(),
            (_, Some(i)) => {
                if let Some(s) = cfg.shortcuts.get_mut(i) {
                    s.keys = spec.to_string();
                }
            }
            (Capture::Action(a), None) => cfg.shortcuts.push(Shortcut { keys: spec.to_string(), action: a.clone() }),
            (Capture::Apps(_), None) => {}
        }
        config::save(&cfg);
        Ok(())
    }

    /// After a preset shortcut that was changed or cleared: a button that puts the default back.
    fn reset_button(&mut self, ui: &mut egui::Ui, target: &Capture, keys: &str) {
        let Some(default) = default_keys(target) else { return };
        let same = |a: &str, b: &str| matches!((a.parse::<HotKey>(), b.parse::<HotKey>()), (Ok(a), Ok(b)) if a.id() == b.id());
        if same(&default, keys) {
            return;
        }
        if ui.small_button("\u{21BA}").on_hover_text(format!("Reset to {}", pretty(&default))).clicked() {
            self.cancel_capture();
            let failed = self.assign(target, &default).err();
            self.restore_hotkeys();
            self.error = failed.or(self.error.take());
        }
    }

    fn reset_all(&mut self) {
        self.cancel_capture();
        let d = config::Config::default();
        {
            let mut cfg = self.overlay.shared.config.lock().unwrap();
            cfg.hotkey = d.hotkey;
            cfg.shortcuts = d.shortcuts;
            config::save(&cfg);
        }
        self.restore_hotkeys();
    }

    /// The button showing a shortcut's keys; clicking it records new ones.
    pub(super) fn key_button(&mut self, ui: &mut egui::Ui, target: Capture, keys: &str, size: Vec2) {
        let recording = self.capturing.as_ref() == Some(&target);
        let text = if recording {
            "Press keys… (Esc)".to_string()
        } else if keys.is_empty() {
            "Not set".to_string()
        } else {
            pretty(keys)
        };
        let mut label = RichText::new(text).size(12.0).monospace();
        // A set shortcut is filled in the icon's blue, so it reads as active.
        let set = !keys.is_empty() && !recording;
        if set {
            label = label.color(egui::Color32::WHITE);
        }
        let mut button = egui::Button::new(label).min_size(size).truncate();
        if set {
            button = button.fill(super::accent().gamma_multiply(if super::theme::light() { 1.0 } else { 0.45 }));
        }
        if ui.add_sized(size, button).on_hover_text("Click, then press a key or key combination").clicked() && !recording {
            self.start_capture(target);
        }
    }

    /// One labelled action with its key button and, once set, a button to clear it.
    fn shortcut_row(&mut self, ui: &mut egui::Ui, label: &str, action: Action) {
        let keys = {
            let cfg = self.overlay.shared.config.lock().unwrap();
            cfg.shortcuts.iter().find(|s| s.action == action).map(|s| s.keys.clone()).unwrap_or_default()
        };
        ui.horizontal(|ui| {
            // add_sized would centre the text; this cell keeps the labels on the left.
            let cell = egui::Layout::left_to_right(egui::Align::Center);
            ui.allocate_ui_with_layout(Vec2::new(LABEL_W, 22.0), cell, |ui| {
                ui.set_min_width(LABEL_W);
                ui.add(egui::Label::new(RichText::new(label).size(13.0)).truncate());
            });
            self.key_button(ui, Capture::Action(action.clone()), &keys, Vec2::new(KEY_W, 22.0));
            self.reset_button(ui, &Capture::Action(action.clone()), &keys);
            if !keys.is_empty() && ui.small_button("×").on_hover_text("Remove this shortcut").clicked() {
                self.cancel_capture();
                let mut cfg = self.overlay.shared.config.lock().unwrap();
                cfg.shortcuts.retain(|s| s.action != action);
                config::save(&cfg);
                drop(cfg);
                self.register_shortcuts();
            }
        });
    }

    /// The "chosen apps" rows: pick the apps, give them a key.
    fn app_shortcuts(&mut self, ui: &mut egui::Ui) {
        let running: Vec<(String, String)> = {
            let snap = self.overlay.shared.snapshot.lock().unwrap();
            snap.apps.iter().map(|a| (a.key.clone(), a.name.clone())).collect()
        };
        let list = self.overlay.shared.config.lock().unwrap().shortcuts.clone();
        let (mut remove, mut changed) = (None, None);
        for (i, s) in list.iter().enumerate() {
            let Action::MuteApps(chosen) = &s.action else { continue };
            // Apps that aren't running are listed by their exe name, so they can still be unticked.
            let mut choices = running.clone();
            for key in chosen {
                if !choices.iter().any(|(k, _)| k == key) {
                    choices.push((key.clone(), key.clone()));
                }
            }
            let names: Vec<&str> = choices.iter().filter(|(k, _)| chosen.contains(k)).map(|(_, n)| n.as_str()).collect();
            let title = if names.is_empty() { "Choose apps…".to_string() } else { names.join(", ") };
            ui.horizontal(|ui| {
                let pick = ui
                    .add_sized([LABEL_W, 22.0], egui::Button::new(RichText::new(&title).size(12.0)).truncate())
                    .on_hover_text(&title);
                egui::Popup::menu(&pick).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                    for (key, name) in &choices {
                        let mut on = chosen.contains(key);
                        if ui.checkbox(&mut on, name).changed() {
                            let mut next = chosen.clone();
                            if on { next.push(key.clone()) } else { next.retain(|k| k != key) }
                            changed = Some((i, next));
                        }
                    }
                });
                self.key_button(ui, Capture::Apps(i), &s.keys, Vec2::new(KEY_W, 22.0));
                if ui.small_button("×").on_hover_text("Remove this shortcut").clicked() {
                    remove = Some(i);
                }
            });
        }
        let add = text_link(ui, "Add app shortcut").clicked();
        if add || remove.is_some() || changed.is_some() {
            self.cancel_capture();
            let mut cfg = self.overlay.shared.config.lock().unwrap();
            if let Some((i, apps)) = changed
                && let Some(s) = cfg.shortcuts.get_mut(i)
            {
                s.action = Action::MuteApps(apps);
            }
            if let Some(i) = remove.filter(|&i| i < cfg.shortcuts.len()) {
                cfg.shortcuts.remove(i);
            }
            if add {
                cfg.shortcuts.push(Shortcut { keys: String::new(), action: Action::MuteApps(Vec::new()) });
            }
            config::save(&cfg);
            drop(cfg);
            self.register_shortcuts();
        }
    }

    pub(super) fn shortcuts_screen(&mut self, ui: &mut egui::Ui) {
        let gap = 12.0;
        if self.confirm_defaults {
            ui.label("This will reset all shortcuts to their defaults. Are you sure?");
            ui.horizontal(|ui| {
                if ui.button("Reset").clicked() {
                    self.confirm_defaults = false;
                    self.reset_all();
                }
                if ui.button("Cancel").clicked() {
                    self.confirm_defaults = false;
                }
            });
        } else if ui.button("Defaults").on_hover_text("Put every shortcut back the way BVM comes").clicked() {
            self.confirm_defaults = true;
        }
        ui.add_space(6.0);
        ui.label(
            RichText::new("A key used here no longer reaches games or other apps.").size(12.0).color(super::text_dim()),
        );
        ui.add_space(gap);

        heading(ui, "Panel");
        let open = self.overlay.shared.config.lock().unwrap().hotkey.clone();
        ui.horizontal(|ui| {
            let cell = egui::Layout::left_to_right(egui::Align::Center);
            ui.allocate_ui_with_layout(Vec2::new(LABEL_W, 22.0), cell, |ui| {
                ui.set_min_width(LABEL_W);
                ui.add(egui::Label::new(RichText::new("Open BVM").size(13.0)).truncate());
            });
            self.key_button(ui, Capture::Open, &open, Vec2::new(KEY_W, 22.0));
            self.reset_button(ui, &Capture::Open, &open);
        });
        self.shortcut_row(ui, "Open on the Devices tab", Action::OpenDevices);
        ui.add_space(gap);

        heading(ui, "All sound");
        for a in [Action::MuteAll, Action::MasterUp, Action::MasterDown] {
            self.shortcut_row(ui, &label_of(&a), a);
        }
        ui.add_space(gap);

        heading(ui, "App in front");
        for (label, a) in [("Mute or unmute", Action::FrontMute), ("Volume up", Action::FrontUp), ("Volume down", Action::FrontDown)] {
            self.shortcut_row(ui, label, a);
        }
        ui.add_space(gap);

        heading(ui, "Mute or unmute chosen apps");
        self.app_shortcuts(ui);
        ui.add_space(gap);

        let (devices, saved) = {
            let devices = self.overlay.shared.snapshot.lock().unwrap().devices.clone();
            (devices, self.overlay.shared.config.lock().unwrap().shortcuts.clone())
        };
        for input in [false, true] {
            heading(ui, if input { "Microphone" } else { "Output device" });
            if input {
                self.shortcut_row(ui, "Mute or unmute", Action::MuteMic);
                self.shortcut_row(ui, "Next microphone", Action::NextMic);
            } else {
                self.shortcut_row(ui, "Next output", Action::NextOutput);
            }
            let action = |id: &str| if input { Action::Mic(id.into()) } else { Action::Output(id.into()) };
            for d in devices.iter().filter(|d| d.input == input && d.enabled) {
                self.shortcut_row(ui, &d.name, action(&d.id));
            }
            // A key bound to a device that isn't connected stays visible so it can be removed.
            for s in &saved {
                let id = match &s.action {
                    Action::Mic(id) if input => id,
                    Action::Output(id) if !input => id,
                    _ => continue,
                };
                if !devices.iter().any(|d| &d.id == id && d.enabled) {
                    self.shortcut_row(ui, "Disconnected device", s.action.clone());
                }
            }
            ui.add_space(gap);
        }

        heading(ui, "Profiles");
        self.shortcut_row(ui, "Next profile", Action::NextProfile);
        for p in 0..PROFILES {
            self.shortcut_row(ui, &label_of(&Action::Profile(p)), Action::Profile(p));
        }
        if self.capturing.is_some() {
            self.capture_keys(ui.ctx());
        }
    }
}
