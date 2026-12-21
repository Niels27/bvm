//! The overlay panel: mixer list, settings, global shortcut and tray icon.

use crate::audio::{Cmd, Shared};
use crate::config::{self, Position};
use crate::win;
use eframe::egui::{self, Color32, RichText, TextureHandle, Vec2};
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::Win32::Foundation::HWND;

pub const WIDTH: f32 = 380.0;
const BG: Color32 = Color32::from_rgb(28, 28, 32);
const ACCENT: Color32 = Color32::from_rgb(63, 169, 245);
const MAX_LIST_HEIGHT: f32 = 420.0;

thread_local! {
    // Kept here so "Quit" can drop it (removing the icon) before exiting.
    static TRAY: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
}

/// What the hotkey and tray callbacks need. They run on the UI thread, outside egui frames.
struct Overlay {
    hwnd: isize,
    shared: Arc<Shared>,
    tx: Sender<Cmd>,
    ctx: egui::Context,
    height_bits: AtomicU32,
    just_shown: AtomicBool,
    open_settings: AtomicBool,
}

impl Overlay {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    fn height(&self) -> f32 {
        f32::from_bits(self.height_bits.load(Ordering::Relaxed))
    }

    fn toggle(&self) {
        if win::is_visible(self.hwnd()) { self.hide() } else { self.show() }
    }

    fn show(&self) {
        let (pos, move_cursor) = {
            let c = self.shared.config.lock().unwrap();
            (c.position, c.move_cursor)
        };
        self.shared.visible.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Refresh);
        self.just_shown.store(true, Ordering::Relaxed);
        win::place(self.hwnd(), WIDTH, self.height(), pos, true);
        win::focus(self.hwnd());
        if move_cursor {
            win::center_cursor_on(self.hwnd());
        }
        self.ctx.request_repaint();
    }

    fn hide(&self) {
        self.shared.visible.store(false, Ordering::Relaxed);
        win::hide(self.hwnd());
    }
}

pub struct App {
    overlay: Arc<Overlay>,
    hotkeys: GlobalHotKeyManager,
    hotkey: Option<HotKey>,
    hotkey_id: Arc<AtomicU32>,
    textures: HashMap<String, TextureHandle>,
    /// Slider values the user just set, shown until the audio thread catches up (avoids jitter while dragging).
    overrides: HashMap<String, (f32, Instant)>,
    settings_open: bool,
    list_shortfall: f32,
    capturing: bool,
    had_focus: bool,
    autostart: bool,
    error: Option<String>,
    /// Frames rendered; the first is shown by eframe itself, so start-up placement happens on the second.
    frames: u32,
    start_visible: bool,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        shared: Arc<Shared>,
        tx: Sender<Cmd>,
        start_visible: bool,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let RawWindowHandle::Win32(h) = cc.window_handle()?.as_raw() else {
            return Err("not a Win32 window".into());
        };
        let hwnd = h.hwnd.get();
        win::round_corners(HWND(hwnd as *mut _));
        style(&cc.egui_ctx);
        let _ = shared.ctx.set(cc.egui_ctx.clone());

        let overlay = Arc::new(Overlay {
            hwnd,
            shared,
            tx,
            ctx: cc.egui_ctx.clone(),
            height_bits: AtomicU32::new(300f32.to_bits()),
            just_shown: AtomicBool::new(false),
            open_settings: AtomicBool::new(false),
        });

        let hotkey_id = Arc::new(AtomicU32::new(0));
        {
            let (ov, id) = (overlay.clone(), hotkey_id.clone());
            GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
                if e.id == id.load(Ordering::Relaxed) && e.state == HotKeyState::Pressed {
                    ov.toggle();
                }
            }));
        }
        let mut app = Self {
            overlay: overlay.clone(),
            hotkeys: GlobalHotKeyManager::new()?,
            hotkey: None,
            hotkey_id,
            textures: HashMap::new(),
            overrides: HashMap::new(),
            settings_open: false,
            list_shortfall: 0.0,
            capturing: false,
            had_focus: false,
            autostart: win::autostart_enabled(),
            error: None,
            frames: 0,
            start_visible,
        };
        let saved = overlay.shared.config.lock().unwrap().hotkey.clone();
        if let Err(e) = app.set_hotkey(&saved) {
            app.error = Some(e);
            app.start_visible = true; // the user can't open it otherwise
        }
        build_tray(overlay)?;
        Ok(app)
    }

    /// Registers `spec` as the global shortcut, keeping the old one if that fails.
    fn set_hotkey(&mut self, spec: &str) -> Result<(), String> {
        let new: HotKey = spec.parse().map_err(|_| format!("\"{spec}\" can't be used as a shortcut."))?;
        if let Some(old) = self.hotkey {
            let _ = self.hotkeys.unregister(old);
        }
        if let Err(e) = self.hotkeys.register(new) {
            crate::log(&format!("registering hotkey {spec}: {e}"));
            if let Some(old) = self.hotkey {
                let _ = self.hotkeys.register(old);
            }
            return Err(format!("{} is already used by another app.", pretty(spec)));
        }
        self.hotkey = Some(new);
        self.hotkey_id.store(new.id(), Ordering::Relaxed);
        let mut cfg = self.overlay.shared.config.lock().unwrap();
        if cfg.hotkey != spec {
            cfg.hotkey = spec.to_string();
            config::save(&cfg);
        }
        Ok(())
    }

    fn texture(&mut self, ctx: &egui::Context, key: &str) -> Option<TextureHandle> {
        if let Some(t) = self.textures.get(key) {
            return Some(t.clone());
        }
        let icon = self.overlay.shared.icons.lock().unwrap().get(key).cloned()?;
        let img = egui::ColorImage::from_rgba_unmultiplied([icon.size, icon.size], &icon.rgba);
        let t = ctx.load_texture(key, img, egui::TextureOptions::LINEAR);
        self.textures.insert(key.to_string(), t.clone());
        Some(t)
    }

    fn mixer(&mut self, ui: &mut egui::Ui) {
        let snap = self.overlay.shared.snapshot.lock().unwrap().clone();
        let tx = self.overlay.tx.clone();

        if let Some((v, m)) = snap.master {
            let v = self.shown_value("#master", v);
            let (nv, nm) = volume_row(ui, None, "Master volume", v, m);
            if let Some(nv) = nv {
                self.overrides.insert("#master".into(), (nv, Instant::now()));
                let _ = tx.send(Cmd::MasterVolume(nv));
            }
            if let Some(nm) = nm {
                let _ = tx.send(Cmd::MasterMute(nm));
            }
            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);
        }

        if snap.apps.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new("No apps are using audio right now.").weak());
            ui.add_space(8.0);
            return;
        }
        let ctx = ui.ctx().clone();
        let out = egui::ScrollArea::vertical().max_height(MAX_LIST_HEIGHT).auto_shrink([false, true]).show(ui, |ui| {
            for app in &snap.apps {
                let icon = self.texture(&ctx, &app.key);
                let v = self.shown_value(&app.key, app.volume);
                let (nv, nm) = volume_row(ui, icon.as_ref(), &app.name, v, app.muted);
                if let Some(nv) = nv {
                    self.overrides.insert(app.key.clone(), (nv, Instant::now()));
                    let _ = tx.send(Cmd::Volume(app.key.clone(), nv));
                }
                if let Some(nm) = nm {
                    let _ = tx.send(Cmd::Mute(app.key.clone(), nm));
                }
            }
        });
        // The list is squeezed to the current window height; remember how much more it wants.
        self.list_shortfall = out.content_size.y.min(MAX_LIST_HEIGHT) - out.inner_rect.height();
    }

    fn shown_value(&self, key: &str, actual: f32) -> f32 {
        match self.overrides.get(key) {
            Some((v, t)) if t.elapsed() < Duration::from_millis(600) => *v,
            _ => actual,
        }
    }

    fn settings(&mut self, ui: &mut egui::Ui) {
        let spacing = 10.0;
        ui.label("Shortcut to open");
        let current = self.overlay.shared.config.lock().unwrap().hotkey.clone();
        let text = if self.capturing { "Press the keys… (Esc to cancel)".to_string() } else { pretty(&current) };
        let button = egui::Button::new(RichText::new(text).monospace()).min_size(Vec2::new(ui.available_width(), 30.0));
        if ui.add(button).on_hover_text("Click, then press a key or key combination").clicked() && !self.capturing {
            self.capturing = true;
            self.error = None;
            // Free the current shortcut so pressing it again can be recorded.
            if let Some(h) = self.hotkey {
                let _ = self.hotkeys.unregister(h);
            }
        }
        if self.capturing {
            self.capture_keys(ui.ctx());
        }
        ui.add_space(spacing);

        if ui.checkbox(&mut self.autostart, "Start with Windows").changed()
            && let Err(e) = win::set_autostart(self.autostart) {
                self.error = Some(format!("Couldn't change start-up setting: {e}"));
                self.autostart = win::autostart_enabled();
            }
        ui.add_space(spacing);

        let mut cfg = self.overlay.shared.config.lock().unwrap();
        let before = cfg.clone();
        ui.label("Where the panel opens");
        ui.horizontal(|ui| {
            ui.radio_value(&mut cfg.position, Position::BottomRight, "Bottom right");
            ui.radio_value(&mut cfg.position, Position::Center, "Center");
        });
        ui.add_space(spacing);
        ui.checkbox(&mut cfg.move_cursor, "Move the mouse onto the panel when it opens")
            .on_hover_text("Useful in games that hide or lock the cursor");
        if *cfg != before {
            config::save(&cfg);
        }
        let remembered = cfg.apps.len();
        drop(cfg);

        ui.add_space(spacing);
        ui.label(
            RichText::new(format!("Volumes are remembered for {remembered} apps and restored after a restart."))
                .weak()
                .small(),
        );
        ui.add_space(spacing);
        if ui.button("Quit Earshot").clicked() {
            quit(&self.overlay.shared);
        }
    }

    fn capture_keys(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            })
        });
        let Some((key, mods)) = pressed else { return };
        self.capturing = false;
        let current = self.overlay.shared.config.lock().unwrap().hotkey.clone();
        if key == egui::Key::Escape && mods.is_none() {
            let _ = self.set_hotkey(&current);
            return;
        }
        let mut spec = String::new();
        for (on, name) in [(mods.ctrl, "ctrl+"), (mods.alt, "alt+"), (mods.shift, "shift+")] {
            if on {
                spec.push_str(name);
            }
        }
        spec.push_str(key.name());
        if let Err(e) = self.set_hotkey(&spec) {
            self.error = Some(e);
            let _ = self.set_hotkey(&current);
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        BG.to_normalized_gamma_f32()
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frames += 1;
        if self.frames == 2 {
            if self.start_visible { self.overlay.show() } else { self.overlay.hide() }
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            // Alt+F4 hides the panel; quitting is in settings and the tray menu.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.overlay.hide();
        }
        if self.overlay.open_settings.swap(false, Ordering::Relaxed) {
            self.settings_open = true;
        }
        if self.overlay.just_shown.swap(false, Ordering::Relaxed) {
            self.had_focus = false;
        }
        if !self.overlay.shared.visible.load(Ordering::Relaxed) {
            return;
        }
        // Clicking anywhere else (back into the game) closes the panel.
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(false));
        if focused {
            self.had_focus = true;
        } else if self.had_focus && self.frames > 2 {
            self.had_focus = false;
            self.cancel_capture();
            self.overlay.hide();
        }
        if !self.capturing && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.settings_open { self.settings_open = false } else { self.overlay.hide() }
        }
        self.overrides.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(2));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.list_shortfall = 0.0;
        let response = egui::Frame::new().inner_margin(14.0).show(ui, |ui| {
            ui.set_width(WIDTH - 28.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(if self.settings_open { "Settings" } else { "Volume" }).strong().size(15.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (icon, tip) = if self.settings_open { ("✕", "Back to volume") } else { ("⚙", "Settings") };
                    if ui.add(egui::Button::new(RichText::new(icon).size(15.0)).frame(false)).on_hover_text(tip).clicked() {
                        self.cancel_capture();
                        self.settings_open = !self.settings_open;
                    }
                });
            });
            ui.add_space(8.0);
            if let Some(e) = &self.error {
                ui.colored_label(Color32::from_rgb(255, 120, 110), e);
                ui.add_space(6.0);
            }
            if self.settings_open { self.settings(ui) } else { self.mixer(ui) }
        });

        // Fit the window to its content.
        let height = (response.response.rect.height() + self.list_shortfall).ceil();
        if (height - self.overlay.height()).abs() >= 1.0 {
            self.overlay.height_bits.store(height.to_bits(), Ordering::Relaxed);
            if self.overlay.shared.visible.load(Ordering::Relaxed) {
                let pos = self.overlay.shared.config.lock().unwrap().position;
                win::place(self.overlay.hwnd(), WIDTH, height, pos, false);
            }
        }
    }
}

impl App {
    fn cancel_capture(&mut self) {
        if self.capturing {
            self.capturing = false;
            let current = self.overlay.shared.config.lock().unwrap().hotkey.clone();
            let _ = self.set_hotkey(&current);
        }
    }
}

/// One app: icon, name, mute button, 0–100 slider. Returns (new volume, new mute) if the user changed them.
fn volume_row(
    ui: &mut egui::Ui,
    icon: Option<&TextureHandle>,
    name: &str,
    volume: f32,
    muted: bool,
) -> (Option<f32>, Option<bool>) {
    let mut out = (None, None);
    ui.horizontal(|ui| {
        let size = Vec2::splat(28.0);
        match icon {
            Some(t) => {
                ui.add(egui::Image::new((t.id(), size)));
            }
            None => {
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 13.0, Color32::from_gray(60));
                let letter = name.chars().next().unwrap_or('?').to_uppercase().to_string();
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, letter, egui::FontId::proportional(14.0), Color32::WHITE);
            }
        }
        ui.vertical(|ui| {
            ui.add(egui::Label::new(RichText::new(name).size(13.0)).truncate());
            ui.horizontal(|ui| {
                let (glyph, tip) = if muted { ("🔇", "Unmute") } else { ("🔊", "Mute") };
                let color = if muted { Color32::from_rgb(255, 120, 110) } else { ui.visuals().text_color() };
                if ui.add(egui::Button::new(RichText::new(glyph).color(color)).frame(false)).on_hover_text(tip).clicked() {
                    out.1 = Some(!muted);
                }
                let mut pct = (volume * 100.0).round();
                ui.spacing_mut().slider_width = ui.available_width() - 40.0;
                let r = ui.add(egui::Slider::new(&mut pct, 0.0..=100.0).step_by(1.0).show_value(false));
                let mut changed = r.changed();
                if r.hovered() {
                    let wheel: f32 = ui.input(|i| {
                        i.events.iter().map(|e| match e { egui::Event::MouseWheel { delta, .. } => delta.y, _ => 0.0 }).sum()
                    });
                    if wheel != 0.0 {
                        pct = (pct + 2.0 * wheel.signum()).clamp(0.0, 100.0);
                        changed = true;
                    }
                }
                ui.label(RichText::new(format!("{pct:>3}")).monospace());
                if changed {
                    out.0 = Some(pct / 100.0);
                }
            });
        });
    });
    ui.add_space(4.0);
    out
}

fn build_tray(overlay: Arc<Overlay>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let open = MenuItem::new("Open", true, None);
    let settings = MenuItem::new("Settings", true, None);
    let quit_item = MenuItem::new("Quit", true, None);
    let menu = Menu::with_items(&[&open, &settings, &quit_item])?;
    let tray = TrayIconBuilder::new()
        .with_tooltip("Earshot")
        .with_icon(Icon::from_rgba(speaker_icon(32), 32, 32)?)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()?;
    TRAY.with(|t| *t.borrow_mut() = Some(tray));

    let ov = overlay.clone();
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            ov.toggle();
        }
    }));
    let (open_id, settings_id, quit_id) = (open.id().clone(), settings.id().clone(), quit_item.id().clone());
    MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
        if e.id == open_id {
            overlay.show();
        } else if e.id == settings_id {
            overlay.open_settings.store(true, Ordering::Relaxed);
            overlay.show();
        } else if e.id == quit_id {
            quit(&overlay.shared);
        }
    })));
    Ok(())
}

fn quit(shared: &Shared) -> ! {
    config::save(&shared.config.lock().unwrap());
    TRAY.with(|t| t.borrow_mut().take());
    std::process::exit(0);
}

/// "ctrl+alt+V" -> "Ctrl + Alt + V"
fn pretty(spec: &str) -> String {
    spec.split('+')
        .map(|p| {
            let mut c = p.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

fn style(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals::dark());
    ctx.all_styles_mut(|s| {
        s.visuals.panel_fill = BG;
        s.visuals.selection.bg_fill = ACCENT;
        s.visuals.widgets.inactive.bg_fill = Color32::from_gray(70);
        s.spacing.item_spacing = Vec2::new(8.0, 4.0);
        s.spacing.slider_rail_height = 4.0;
    });
}

/// A small speaker with sound waves, drawn in code so the exe needs no image files.
fn speaker_icon(size: u32) -> Vec<u8> {
    let inside = |x: f32, y: f32| -> bool {
        let (dx, dy) = (x - 0.42, y - 0.5);
        let r = (dx * dx + dy * dy).sqrt();
        let body = (0.1..0.3).contains(&x) && (0.36..0.64).contains(&y);
        let cone = (0.3..0.5).contains(&x) && dy.abs() <= 0.14 + (x - 0.3) * 1.2;
        let wave = dx > 0.0 && dy.abs() < dx * 1.1 && ((0.2..0.27).contains(&r) || (0.34..0.41).contains(&r));
        body || cone || wave
    };
    let mut px = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            // 4x4 supersampling for smooth edges.
            let hits = (0..16)
                .filter(|i| {
                    let fx = (x as f32 + (i % 4) as f32 / 4.0 + 0.125) / size as f32;
                    let fy = (y as f32 + (i / 4) as f32 / 4.0 + 0.125) / size as f32;
                    inside(fx, fy)
                })
                .count();
            px.extend_from_slice(&[ACCENT.r(), ACCENT.g(), ACCENT.b(), (hits * 255 / 16) as u8]);
        }
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_shortcuts_parse() {
        for spec in ["ctrl+alt+V", "F9", "ctrl+shift+Space", "alt+Down", "ctrl+PageUp"] {
            assert!(spec.parse::<HotKey>().is_ok(), "{spec}");
        }
        assert_eq!(pretty("ctrl+alt+V"), "Ctrl + Alt + V");
    }
}
