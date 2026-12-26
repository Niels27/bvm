//! The overlay panel: profile bar, mixer, settings, global shortcut and tray icon.

mod shortcut_screen;
mod theme;
mod updates;
use shortcut_screen::Capture;
use theme::{Skin, accent, bar, bg, card, danger, ink, on_accent, round, shade, strong, text, text_dim, track, warning};

use crate::audio::{AppRow, Cmd, MASTER_KEY, Shared, Snapshot, device_key};
use crate::blur::Blur;
use crate::devices::{self, DeviceRow};
use crate::spatial;
use crate::config::{self, Action, PROFILE_NAMES, PROFILES, Position, Rule, SwitchMode, Theme, VolumeLayout};
use crate::update;
use crate::win;
use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, Vec2};
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::Win32::Foundation::HWND;

pub const WIDTH: f32 = 418.0;
/// Width of a device row's three icons.
const DEVICE_ICONS: f32 = 3.0 * ICON + 2.0 * 2.0;
/// Size of the small round icon buttons in device rows.
const ICON: f32 = 22.0;
const MAX_BODY_HEIGHT: f32 = 504.0;
const SETTINGS_BODY_HEIGHT: f32 = 730.0;
/// The Devices list can't be dragged smaller than about one device.
const MIN_DEVICES_HEIGHT: f32 = 90.0;
/// Seconds for a bar to glide to a new value (profile switch, outside change).
const GLIDE: f32 = 0.18;

thread_local! {
    // Kept here so "Quit" can drop it (removing the icon) before exiting.
    static TRAY: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
    // The optional second tray icon that switches the output device.
    static SWITCHER: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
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
    updates: updates::Updates,
    /// Switch to the Devices tab on the next frame, and whether it is the screen showing now.
    open_devices: AtomicBool,
    on_devices: AtomicBool,
    /// Exe of the app that was in front when the panel opened (for snapping the mouse to its bar).
    came_from: std::sync::Mutex<Option<String>>,
    /// The program chosen in the file dialog for a new app rule, and whether that dialog is up.
    picked_exe: std::sync::Mutex<Option<String>>,
    picking: AtomicBool,
    /// Dragged somewhere this time it's open: keep it there when its height changes. Not saved.
    moved: AtomicBool,
}

/// Sizes of a row on the Volume tab.
struct RowSizes {
    icon: f32,
    mute: f32,
    slider: f32,
    /// Height of the name (if shown) and the bar together.
    content: f32,
    /// Space between the name and the bar, between columns, and below the row.
    name_gap: f32,
    column_gap: f32,
    row_gap: f32,
    /// Space above and below the line under the master volume.
    line_gaps: [f32; 2],
    /// How far the icon sticks out left of the column.
    icon_out: f32,
}

impl RowSizes {
    fn of(layout: VolumeLayout) -> Self {
        match layout {
            VolumeLayout::Standard => Self {
                icon: 19.0, mute: 21.0, slider: 16.0, content: 34.0, name_gap: 3.0, column_gap: 9.0, row_gap: 3.0, line_gaps: [1.0, 3.0],
                icon_out: 2.0,
            },
            VolumeLayout::OneLine => Self {
                icon: 15.0, mute: 18.0, slider: 18.0, content: 18.0, name_gap: 0.0, column_gap: 8.0, row_gap: 0.0, line_gaps: [0.0, 1.0],
                icon_out: 0.0,
            },
        }
    }
}

/// How the panel was opened; the mouse only follows when that way is switched on in Settings.
#[derive(Clone, Copy)]
enum Via {
    Shortcut,
    Icon,
    Other,
}

impl Overlay {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    fn height(&self) -> f32 {
        f32::from_bits(self.height_bits.load(Ordering::Relaxed))
    }

    /// y_shortcut: opened with the global shortcut, the only case where the mouse is moved.
    fn toggle(&self, via: Via) {
        let on_top = self.shared.config.lock().unwrap().always_on_top;
        let shown = win::is_visible(self.hwnd()) && (on_top || win::is_foreground(self.hwnd()));
        if shown { self.hide() } else { self.show(via) }
    }

    /// The "open on Devices" shortcut: opens there, switches there, or closes if already showing it.
    fn toggle_devices(&self) {
        let on_top = self.shared.config.lock().unwrap().always_on_top;
        let shown = win::is_visible(self.hwnd()) && (on_top || win::is_foreground(self.hwnd()));
        if shown && self.on_devices.load(Ordering::Relaxed) {
            return self.hide();
        }
        self.open_devices.store(true, Ordering::Relaxed);
        if shown {
            self.ctx.request_repaint();
        } else {
            self.show(Via::Shortcut);
        }
    }

    fn show(&self, via: Via) {
        let (pos, last_pos, on_top, move_cursor) = {
            let c = self.shared.config.lock().unwrap();
            let move_cursor = match via {
                Via::Shortcut => c.move_cursor,
                Via::Icon => c.move_cursor_tray,
                Via::Other => false,
            };
            (c.position, c.last_pos, c.always_on_top, move_cursor)
        };
        *self.came_from.lock().unwrap() = win::foreground_exe();
        self.shared.visible.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Refresh);
        self.just_shown.store(true, Ordering::Relaxed);
        self.moved.store(false, Ordering::Relaxed);
        win::place(self.hwnd(), WIDTH, self.height(), pos, last_pos, true, on_top);
        win::focus(self.hwnd());
        if move_cursor {
            win::center_cursor_on(self.hwnd());
        }
        self.ctx.request_repaint();
    }

    /// With "Where I left it", saves where the panel is now.
    fn remember_position(&self) {
        if !win::is_visible(self.hwnd()) {
            return;
        }
        let mut c = self.shared.config.lock().unwrap();
        if c.position == Position::Remembered {
            let now = win::top_left(self.hwnd());
            if now.is_some() && now != c.last_pos {
                c.last_pos = now;
                config::save(&c);
            }
        }
    }

    fn hide(&self) {
        self.remember_position();
        self.shared.visible.store(false, Ordering::Relaxed);
        win::hide(self.hwnd());
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Shortcuts,
    Profiles,
}

pub struct App {
    overlay: Arc<Overlay>,
    hotkeys: GlobalHotKeyManager,
    hotkey: Option<HotKey>,
    theme_applied: Option<Theme>,
    theme_checked: Instant,
    hotkey_id: Arc<AtomicU32>,
    textures: HashMap<String, TextureHandle>,
    /// Slider values the user just set, shown until the audio thread catches up (avoids jitter while dragging).
    overrides: HashMap<String, (f32, Instant)>,
    /// Smoothed meter levels: jump up instantly, fall back slowly, like a real meter.
    levels: HashMap<String, f32>,
    /// The app being dragged to a new place, and how far below its row's top it was grabbed.
    drag: Option<(String, f32)>,
    /// Height of one app row including the gap after it, measured while drawing.
    row_height: f32,
    /// Windows' speaker icon, shown next to the tray-icon setting; loaded the first time settings open.
    classic_icon: Option<Option<TextureHandle>>,
    settings_open: bool,
    /// Which list the panel shows: app volumes or devices.
    devices_tab: bool,
    /// Set when a device's Windows settings were opened: Some(false) until focus leaves, Some(true) until it returns.
    pinned: Option<bool>,
    /// The shortcut being recorded.
    capturing: Option<Capture>,
    /// The screen one level below Settings, if one is open.
    page: Option<Page>,
    /// The "Defaults" button asked "are you sure?" and waits for the answer.
    confirm_defaults: bool,
    /// Hotkey id to what it does, shared with the hotkey handler.
    actions: Arc<Mutex<HashMap<u32, Action>>>,
    registered: Vec<HotKey>,
    had_focus: bool,
    autostart: bool,
    error: Option<String>,
    /// Made when first needed.
    blur: Option<Blur>,
    /// What the blur was last set to.
    blur_applied: Option<f32>,
    /// Appearance was changed but not written to disk yet.
    unsaved: bool,
    new_rule_exe: String,
    new_rule_profile: usize,
    /// Programs with a window, listed when the user adds a rule; loaded when the menu first opens.
    windowed_apps: Option<Vec<String>>,
    /// The list of running apps under the rule's name field is showing.
    apps_list_open: bool,
    /// The screen the error was shown on; leaving it clears the error.
    error_view: (bool, Option<Page>, bool),
    /// Height the panel wants, from its content only. Deriving it from the current window size
    /// made it flip between two values at fractional scaling (pixel rounding), shaking the window.
    wanted_height: f32,
    /// While the bottom edge is dragged: the mouse's screen height and the list's height at the start.
    resizing: Option<(i32, f32)>,
    /// Measured while drawing: the part of the Volume list up to the line under the master volume,
    /// and everything in the window that is not the list.
    master_height: f32,
    around_list: f32,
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
        win::round_corners(HWND(hwnd as *mut _), true);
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
            updates: updates::Updates::new(),
            open_devices: AtomicBool::new(false),
            on_devices: AtomicBool::new(false),
            came_from: Default::default(),
            picked_exe: Default::default(),
            picking: AtomicBool::new(false),
            moved: AtomicBool::new(false),
        });

        let hotkey_id = Arc::new(AtomicU32::new(0));
        let actions: Arc<Mutex<HashMap<u32, Action>>> = Default::default();
        {
            let (ov, id, actions) = (overlay.clone(), hotkey_id.clone(), actions.clone());
            GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
                if e.state != HotKeyState::Pressed {
                    return;
                }
                if e.id == id.load(Ordering::Relaxed) {
                    ov.toggle(Via::Shortcut);
                } else {
                    let action = actions.lock().unwrap().get(&e.id).cloned();
                    if let Some(a) = action {
                        shortcut_screen::run(&ov, &a);
                    }
                }
            }));
        }
        let mut app = Self {
            overlay: overlay.clone(),
            hotkeys: GlobalHotKeyManager::new()?,
            hotkey: None,
            theme_applied: None,
            theme_checked: Instant::now(),
            hotkey_id,
            textures: HashMap::new(),
            overrides: HashMap::new(),
            levels: HashMap::new(),
            drag: None,
            row_height: 49.0,
            classic_icon: None,
            settings_open: debug_pin().as_deref() == Some("settings"),
            devices_tab: false,
            pinned: None,
            capturing: None,
            page: None,
            confirm_defaults: false,
            actions: actions.clone(),
            registered: Vec::new(),
            had_focus: false,
            autostart: win::autostart_enabled(),
            error: None,
            blur: None,
            blur_applied: None,
            unsaved: false,
            new_rule_exe: String::new(),
            new_rule_profile: 1,
            windowed_apps: None,
            apps_list_open: false,
            error_view: (debug_pin().as_deref() == Some("settings"), None, false),
            wanted_height: 300.0,
            resizing: None,
            master_height: 60.0,
            around_list: 110.0,
            frames: 0,
            start_visible,
        };
        let saved = overlay.shared.config.lock().unwrap().hotkey.clone();
        if let Err(e) = app.set_hotkey(&saved) {
            app.error = Some(e);
            app.start_visible = true; // the user can't open it otherwise
        }
        if let Some(e) = app.register_shortcuts() {
            app.error = Some(e);
        }
        if overlay.shared.config.lock().unwrap().switcher_tray {
            set_switcher(&overlay, true);
        }
        updates::start(overlay.clone());
        build_tray(overlay)?;
        Ok(app)
    }

    fn send(&self, cmd: Cmd) {
        let _ = self.overlay.tx.send(cmd);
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

    /// `small`: for drawing at less than half the icon's size, where plain scaling looks jagged.
    fn texture(&mut self, ctx: &egui::Context, key: &str, small: bool) -> Option<TextureHandle> {
        let name = if small { format!("{key}|small") } else { key.to_string() };
        if let Some(t) = self.textures.get(&name) {
            return Some(t.clone());
        }
        let icon = self.overlay.shared.icons.lock().unwrap().get(key).cloned()?;
        let img = egui::ColorImage::from_rgba_unmultiplied([icon.size, icon.size], &icon.rgba);
        let mipmap_mode = small.then_some(egui::TextureFilter::Nearest);
        let t = ctx.load_texture(&name, img, egui::TextureOptions { mipmap_mode, ..egui::TextureOptions::LINEAR });
        self.textures.insert(name, t.clone());
        Some(t)
    }

    fn shown_value(&self, key: &str, actual: f32) -> f32 {
        match self.overrides.get(key) {
            Some((v, t)) if t.elapsed() < Duration::from_millis(600) => *v,
            _ => actual,
        }
    }

    fn update_levels(&mut self, ctx: &egui::Context) {
        let dt = ctx.input(|i| i.stable_dt).min(0.1);
        let raw = self.overlay.shared.levels.lock().unwrap().clone();
        for (key, v) in self.levels.iter_mut() {
            *v = raw.get(key).copied().unwrap_or(0.0).max(*v - dt * 1.6);
        }
        for (key, v) in raw {
            self.levels.entry(key).or_insert(v);
        }
    }

    fn mixer(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let (hidden_apps, mut show_hidden, order, layout) = {
            let cfg = self.overlay.shared.config.lock().unwrap();
            (cfg.hidden_apps.clone(), cfg.show_hidden, cfg.app_order.clone(), cfg.volume_layout)
        };
        let top = ui.cursor().top();
        if snap.apps.iter().any(|a| hidden_apps.contains(&a.key)) {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if text_link(ui, if show_hidden { "Hide hidden" } else { "Show hidden" }).clicked() {
                    show_hidden = !show_hidden;
                    let mut cfg = self.overlay.shared.config.lock().unwrap();
                    cfg.show_hidden = show_hidden;
                    config::save(&cfg);
                }
            });
        }
        if let Some((v, m)) = snap.master {
            let row = AppRow { key: MASTER_KEY.into(), name: "Master volume".into(), volume: v, muted: m };
            self.row(ui, &row, None, false, layout);
            let [above, below] = RowSizes::of(layout).line_gaps;
            ui.add_space(above);
            ui.separator();
            self.master_height = ui.cursor().top() - top;
            ui.add_space(below);
        }
        if snap.apps.is_empty() {
            ui.add_space(6.0);
            ui.label(RichText::new("No apps are using audio right now.").color(text_dim()));
            ui.add_space(6.0);
            return;
        }
        let mut apps: Vec<&AppRow> = snap.apps.iter().collect();
        apps.sort_by_key(|a| order.iter().position(|k| k == &a.key).unwrap_or(usize::MAX));
        let all: Vec<String> = apps.iter().map(|a| a.key.clone()).collect();
        apps.retain(|a| show_hidden || !hidden_apps.contains(&a.key));
        self.app_list(ui, &apps, &all, &hidden_apps, layout);
    }

    /// The app rows, reorderable by dragging an icon. Rows are placed by hand so they can slide
    /// out of the way while one is being carried.
    fn app_list(&mut self, ui: &mut egui::Ui, apps: &[&AppRow], all: &[String], hidden_apps: &[String], layout: VolumeLayout) {
        if apps.is_empty() {
            return;
        }
        let ctx = ui.ctx().clone();
        let step = self.row_height;
        let spacing = ui.spacing().item_spacing.y;
        let size = Vec2::new(ui.available_width(), step * apps.len() as f32 - spacing);
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        // The carried row: its index, where its top is now and which slot it would drop into.
        let carried = self.drag.as_ref().and_then(|(key, grab)| {
            let from = apps.iter().position(|a| &a.key == key)?;
            let pointer = ctx.input(|i| i.pointer.latest_pos())?;
            let top = (pointer.y - grab - area.top()).clamp(0.0, step * (apps.len() - 1) as f32);
            Some((from, top, (top / step).round() as usize))
        });
        // The carried row is drawn last, on top of the rest.
        let mut indices: Vec<usize> = (0..apps.len()).collect();
        indices.sort_by_key(|&i| carried.is_some_and(|(from, ..)| from == i));
        for i in indices {
            let app = apps[i];
            let id = egui::Id::unique(("app-row", &app.key));
            let is_carried = carried.is_some_and(|(from, ..)| from == i);
            let y = match carried {
                Some((_, top, _)) if is_carried => ctx.animate_value_with_time(id, top, 0.0),
                Some((from, _, to)) => {
                    let mut slot = i - usize::from(i > from);
                    slot += usize::from(slot >= to);
                    ctx.animate_value_with_time(id, slot as f32 * step, 0.12)
                }
                None => ctx.animate_value_with_time(id, i as f32 * step, 0.12),
            };
            let rect = Rect::from_min_size(area.min + Vec2::new(0.0, y), Vec2::new(area.width(), step));
            if is_carried {
                let card = Rect::from_min_max(rect.min - Vec2::new(8.0, 4.0), Pos2::new(rect.right() + 6.0, rect.top() + RowSizes::of(layout).content + 5.0));
                let shadow = egui::Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(120) };
                ui.painter().add(shadow.as_shape(card, round(10)));
                ui.painter().rect_filled(card, round(10), shade(48));
                ui.scroll_to_rect(card, None);
            }
            let mut child = ui.new_child(egui::UiBuilder::new().id_salt(&app.key).max_rect(rect));
            let icon = self.texture(&ctx, &app.key, layout == VolumeLayout::OneLine);
            self.row(&mut child, app, icon.as_ref(), hidden_apps.contains(&app.key), layout);
            let measured = child.min_rect().height() + spacing;
            if (measured - self.row_height).abs() > 0.5 {
                self.row_height = measured;
                ctx.request_repaint();
            }
        }
        if ctx.input(|i| i.pointer.primary_down()) {
            if self.drag.is_some() {
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                ctx.request_repaint();
            }
        } else if let Some((key, _)) = self.drag.take() {
            if let Some((from, top, to)) = carried {
                // Settle into place from where the row was let go.
                ctx.animate_value_with_time(egui::Id::unique(("app-row", &key)), top, 0.0);
                if from != to {
                    let before = apps.iter().filter(|a| a.key != key).nth(to).map(|a| a.key.as_str());
                    let mut cfg = self.overlay.shared.config.lock().unwrap();
                    config::reorder(&mut cfg.app_order, all, &key, before);
                    config::save(&cfg);
                }
            }
            ctx.request_repaint();
        }
    }

    /// One app: icon, name above a slim slider with live level, value, mute button.
    /// Hovering shows an eye after the name to hide it; a hidden row offers "Unhide" there instead.
    /// The one-line layout moves the name to the icon's hover text and hiding to its right-click menu.
    fn row(&mut self, ui: &mut egui::Ui, app: &AppRow, icon: Option<&TextureHandle>, hidden: bool, layout: VolumeLayout) {
        let value = self.shown_value(&app.key, app.volume);
        let level = self.levels.get(&app.key).copied().unwrap_or(0.0);
        let is_master = app.key == MASTER_KEY;
        let sizes = RowSizes::of(layout);
        let one_line = layout == VolumeLayout::OneLine;
        let mut changed = None;
        let mut toggled = false;
        let mut slider_y = 0.0;
        let mut set_hidden = false;
        let pct = RichText::new(format!("{}", (value * 100.0).round() as i32)).size(12.0).color(text_dim()).monospace();
        let hovered = ui.rect_contains_pointer(Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), sizes.content + 2.0)));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = sizes.column_gap;
            let icon_y = (sizes.content - sizes.icon) / 2.0;
            let icon_at = Rect::from_min_size(ui.cursor().min + Vec2::new(-sizes.icon_out, icon_y), Vec2::splat(sizes.icon));
            ui.allocate_exact_size(Vec2::new(sizes.icon - sizes.icon_out, sizes.content), Sense::hover());
            app_icon(ui, icon_at, icon, &app.name, is_master, hidden && one_line);
            if !is_master {
                // Grab the icon to move the app up or down the list.
                let grip = ui.interact(icon_at, egui::Id::unique(("grip", &app.key)), Sense::drag());
                if grip.drag_started()
                    && let Some(press) = ui.input(|i| i.pointer.press_origin())
                {
                    self.drag = Some((app.key.clone(), press.y - icon_at.top() + icon_y));
                }
                let grip = grip.on_hover_cursor(egui::CursorIcon::Grab);
                if one_line {
                    let action = if hidden { "Unhide" } else { "Hide" };
                    let menu = grip.interact(Sense::click());
                    menu.context_menu(|ui| set_hidden = ui.button(action).clicked());
                    grip.on_hover_text(format!("{}\nRight-click to {}", app.name, action.to_lowercase()));
                }
            } else if one_line {
                ui.interact(icon_at, egui::Id::unique("master-icon"), Sense::hover()).on_hover_text(&app.name);
            }
            let pct_w = 23.0;
            let body_w = ui.available_width() - sizes.mute - pct_w - 2.0 * sizes.column_gap;
            ui.allocate_ui_with_layout(Vec2::new(body_w, sizes.content), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = sizes.name_gap;
                if !one_line {
                    ui.spacing_mut().interact_size.y = 15.0;
                    ui.horizontal(|ui| {
                        ui.set_width(body_w);
                        ui.spacing_mut().item_spacing.x = 6.0;
                        // Room for what follows the name, so a long name truncates before it.
                        let room = if is_master { 0.0 } else if hidden { 52.0 } else { 26.0 };
                        let color = if hidden { text_dim() } else { text() };
                        ui.scope(|ui| {
                            ui.set_max_width(ui.available_width() - room);
                            ui.add(egui::Label::new(RichText::new(&app.name).size(13.0).color(color)).truncate());
                        });
                        if hidden {
                            let link = egui::Label::new(RichText::new("Unhide").size(11.5).color(accent())).sense(Sense::click());
                            set_hidden = ui.add(link).on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                        } else if !is_master {
                            set_hidden = hide_button(ui, hovered);
                        }
                    });
                }
                let (new, handle) = level_slider(ui, &format!("{} volume", app.name), value, level, app.muted, sizes.slider);
                changed = new;
                slider_y = handle.y;
            });
            let (rect, _) = ui.allocate_exact_size(Vec2::new(pct_w, sizes.content), Sense::hover());
            let at = Rect::from_center_size(Pos2::new(rect.center().x, slider_y), Vec2::new(pct_w, sizes.slider));
            ui.put(at, |ui: &mut egui::Ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(pct)).response
            });
            // On the slider's line, like the device icons.
            ui.allocate_ui_with_layout(Vec2::new(sizes.mute, sizes.content), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space((slider_y - sizes.mute / 2.0 - ui.cursor().top()).max(0.0));
                toggled = mute_button(ui, app.muted, &app.name, false, sizes.mute);
            });
        });
        ui.add_space(sizes.row_gap);

        if let Some(v) = changed {
            self.overrides.insert(app.key.clone(), (v, Instant::now()));
            self.send(if is_master { Cmd::MasterVolume(v) } else { Cmd::Volume(app.key.clone(), v) });
        }
        if toggled {
            self.send(if is_master { Cmd::MasterMute(!app.muted) } else { Cmd::Mute(app.key.clone(), !app.muted) });
        }
        if set_hidden {
            let mut cfg = self.overlay.shared.config.lock().unwrap();
            if hidden {
                cfg.hidden_apps.retain(|k| k != &app.key);
            } else {
                cfg.hidden_apps.push(app.key.clone());
            }
            config::save(&cfg);
        }
    }

    /// The Devices tab: outputs, then microphones.
    fn devices(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let (favorites, show_disabled) = {
            let cfg = self.overlay.shared.config.lock().unwrap();
            (cfg.favorite_devices.clone(), cfg.show_disabled)
        };
        for (input, title, empty) in
            [(false, "Output", "No output devices found."), (true, "Input", "No microphones found.")]
        {
            let collapsed = {
                let cfg = self.overlay.shared.config.lock().unwrap();
                if input { cfg.collapsed_inputs } else { cfg.collapsed_outputs }
            };
            let id = ui.make_persistent_id(("section", title));
            let mut section = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, !collapsed);
            section.set_open(!collapsed);
            ui.horizontal(|ui| {
                // The header already keeps room for its arrow; more would leave the cog adrift.
                ui.spacing_mut().item_spacing.x = 0.0;
                if section_header(ui, title, section.openness(ui.ctx()), collapsed).clicked() {
                    let mut cfg = self.overlay.shared.config.lock().unwrap();
                    if input { cfg.collapsed_inputs = !collapsed } else { cfg.collapsed_outputs = !collapsed }
                    config::save(&cfg);
                }
                let cog = |p: &egui::Painter, c, color| {
                    p.text(c, egui::Align2::CENTER_CENTER, "⚙", egui::FontId::proportional(13.0), color);
                };
                if icon_button(ui, &format!("Windows {} settings", title.to_lowercase()), cog).clicked() {
                    self.pinned = Some(false);
                    let legacy = self.overlay.shared.config.lock().unwrap().legacy_sound_settings;
                    devices::open_settings(input, legacy);
                }
                if !input {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if text_link(ui, if show_disabled { "Hide disabled" } else { "Show disabled" }).clicked() {
                            let mut cfg = self.overlay.shared.config.lock().unwrap();
                            cfg.show_disabled = !show_disabled;
                            config::save(&cfg);
                        }
                    });
                }
            });
            section.show_body_unindented(ui, |ui| {
                ui.add_space(2.0);
                let list: Vec<&DeviceRow> =
                    snap.devices.iter().filter(|d| d.input == input && (d.enabled || show_disabled)).collect();
                if list.is_empty() {
                    ui.label(RichText::new(empty).color(text_dim()));
                }
                for d in list {
                    let testing = snap.mic_test.as_deref() == Some(d.id.as_str());
                    self.device_row(ui, d, favorites.contains(&d.id), testing, show_disabled);
                }
            });
            ui.add_space(6.0);
        }
    }

    /// One device: default dot, name (with the star on outputs) and value, slider with live level, then
    /// mute, test, and spatial sound or enhancements. Right-click to enable or disable.
    fn device_row(&mut self, ui: &mut egui::Ui, d: &DeviceRow, favorite: bool, testing: bool, show_disabled: bool) {
        let key = device_key(&d.id);
        let value = self.shown_value(&key, d.volume);
        let level = self.levels.get(&key).copied().unwrap_or(0.0);
        let kind = if d.input { "input" } else { "output" };
        let mut actions: Vec<Cmd> = Vec::new();
        let mut star = false;
        // Screen y of the slider's centre, measured once it is laid out.
        let mut slider_y = 0.0;
        let hovered = ui.rect_contains_pointer(Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), 40.0)));
        let row = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let dot_tip = if d.default { format!("Default {kind}") } else { format!("Make this the default {kind}") };
            if default_dot(ui, d.default, d.enabled).on_hover_text(dot_tip).clicked() && !d.default && d.enabled {
                actions.push(Cmd::SetDefault(d.id.clone()));
            }
            ui.add_space(4.0);
            let body_w = ui.available_width() - DEVICE_ICONS - 6.0;
            ui.allocate_ui_with_layout(Vec2::new(body_w, 38.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                ui.horizontal(|ui| {
                    ui.set_width(body_w);
                    let pct = if d.enabled { format!("{}", (value * 100.0).round() as i32) } else { "Disabled".into() };
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(pct).size(12.0).color(text_dim()).monospace());
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let color = if !d.enabled { text_dim() } else if d.default { strong() } else { text() };
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let can_star = !d.input && d.enabled;
                            ui.scope(|ui| {
                                ui.set_max_width(ui.available_width() - if can_star { 26.0 } else { 0.0 });
                                // Clicking the name makes it the default too. A cut-off name shows in full on hover.
                                let selectable = d.enabled && !d.default;
                                let mut label = egui::Label::new(RichText::new(&d.name).size(13.0).color(color))
                                    .truncate()
                                    .selectable(false);
                                if selectable {
                                    label = label.sense(Sense::click());
                                }
                                let resp = ui.add(label);
                                if selectable {
                                    if resp.hovered() {
                                        let y = resp.rect.bottom() - 1.0;
                                        ui.painter().hline(resp.rect.x_range(), y, Stroke::new(1.0, accent()));
                                    }
                                    egui::Popup::context_menu(&resp).show(|ui| device_menu_items(ui, d, &mut actions));
                                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                        actions.push(Cmd::SetDefault(d.id.clone()));
                                    }
                                }
                            });
                            if can_star {
                                star = star_button(ui, favorite, hovered);
                            }
                        });
                    });
                });
                if d.enabled {
                    let (new, handle) = level_slider(ui, &format!("{} volume", d.name), value, level, d.muted, 18.0);
                    if let Some(v) = new {
                        self.overrides.insert(key.clone(), (v, Instant::now()));
                        actions.push(Cmd::DeviceVolume(d.id.clone(), v));
                    }
                    slider_y = handle.y;
                }
            });
            ui.add_space(4.0);
            if !d.enabled {
                // Same width as the icons, so names stay aligned with enabled rows.
                let enable = egui::Button::new(RichText::new("Enable").size(12.0)).min_size(Vec2::new(DEVICE_ICONS, ICON));
                if ui.add(enable).on_hover_text(format!("Enable this {kind} in Windows")).clicked() {
                    actions.push(Cmd::SetEnabled(d.id.clone(), true));
                }
                return;
            }
            // Icons sit on the slider's line, not centred between the name and the slider.
            // Align::Min matters: a Max-aligned column would lay the icons out right to left.
            ui.allocate_ui_with_layout(Vec2::new(DEVICE_ICONS, 38.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                // With disabled devices shown, enabled ones can be disabled again from here, on the name's line.
                if show_disabled && disable_link(ui).on_hover_text(format!("Disable this {kind} in Windows")).clicked() {
                    actions.push(Cmd::SetEnabled(d.id.clone(), false));
                }
                ui.add_space((slider_y - ICON / 2.0 - ui.cursor().top()).max(0.0));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if mute_button(ui, d.muted, &d.name, d.input, ICON) {
                        actions.push(Cmd::DeviceMute(d.id.clone(), !d.muted));
                    }
                    if d.input {
                        let tip = if testing { "Stop the mic test" } else { "Test: speak and watch the bar" };
                        let paint = |p: &egui::Painter, c, color| paint_mic_test(p, c, if testing { accent() } else { color });
                        if icon_button(ui, tip, paint).clicked() {
                            actions.push(Cmd::MicTest((!testing).then(|| d.id.clone())));
                        }
                        self.effects_button(ui, d, &mut actions);
                    } else {
                        if icon_button(ui, "Play a test sound", paint_note).clicked() {
                            actions.push(Cmd::TestTone(d.id.clone()));
                        }
                        self.spatial_button(ui, d, &mut actions);
                    }
                });
            });
        });
        egui::Popup::context_menu(&row.response.interact(Sense::click())).show(|ui| device_menu_items(ui, d, &mut actions));
        ui.add_space(8.0);

        for cmd in actions {
            self.send(cmd);
        }
        if star {
            let mut cfg = self.overlay.shared.config.lock().unwrap();
            if favorite {
                cfg.favorite_devices.retain(|f| f != &d.id);
            } else {
                cfg.favorite_devices.push(d.id.clone());
            }
            config::save(&cfg);
        }
    }

    /// Surround icon that opens a small menu of the spatial sound formats this output supports.
    fn spatial_button(&self, ui: &mut egui::Ui, d: &DeviceRow, actions: &mut Vec<Cmd>) {
        let on = d.spatial.as_ref().is_some_and(|s| !s.current.eq_ignore_ascii_case(spatial::OFF));
        let current = d.spatial.as_ref().and_then(|s| {
            s.formats.iter().find(|(_, f)| f.eq_ignore_ascii_case(&s.current)).map(|(l, _)| l.clone())
        });
        let tip = match (&d.spatial, current) {
            (None, _) => "Spatial sound isn't supported on this device".to_string(),
            (Some(_), Some(c)) => format!("Spatial sound: {c}"),
            (Some(_), None) => "Spatial sound".to_string(),
        };
        let resp = icon_response(ui, &tip, |p, c, color| {
            let color = if on { accent() } else if d.spatial.is_none() { ink(80) } else { color };
            paint_surround(p, c, color);
        });
        let Some(sp) = &d.spatial else { return };
        egui::Popup::menu(&resp).show(|ui| {
            ui.label(RichText::new("Spatial sound").size(12.0).color(text_dim()));
            for (label, id) in &sp.formats {
                if ui.selectable_label(id.eq_ignore_ascii_case(&sp.current), label).clicked() {
                    actions.push(Cmd::Spatial(d.id.clone(), id.clone()));
                }
            }
        });
    }

    /// Waveform icon that opens a small menu of the microphone's switchable enhancements.
    fn effects_button(&self, ui: &mut egui::Ui, d: &DeviceRow, actions: &mut Vec<Cmd>) {
        let on = d.effects.iter().any(|e| e.on);
        let tip = match d.effects.as_slice() {
            [] => "This microphone has no enhancements to switch".to_string(),
            [one] => format!("{}: {}", one.name, if one.on { "on" } else { "off" }),
            _ => "Enhancements".to_string(),
        };
        let resp = icon_response(ui, &tip, |p, c, color| {
            let color = if on { accent() } else if d.effects.is_empty() { ink(80) } else { color };
            paint_wave(p, c, color);
        });
        if d.effects.is_empty() {
            return;
        }
        egui::Popup::menu(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.label(RichText::new("Enhancements").size(12.0).color(text_dim()));
            for fx in &d.effects {
                let mut checked = fx.on;
                if ui.checkbox(&mut checked, &fx.name).changed() {
                    actions.push(Cmd::Effect(d.id.clone(), fx.id, checked));
                }
            }
        });
    }
    fn settings_changed(&self) -> bool {
        let cfg = self.overlay.shared.config.lock().unwrap();
        self.autostart || *cfg != cfg.with_default_settings()
    }

    /// "Are you sure?" with Reset and Cancel; true once Reset is clicked.
    fn confirm_reset(&mut self, ui: &mut egui::Ui, question: &str) -> bool {
        ui.label(question);
        let mut reset = false;
        ui.horizontal(|ui| {
            reset = ui.button("Reset").clicked();
            if reset || ui.button("Cancel").clicked() {
                self.confirm_defaults = false;
            }
        });
        reset
    }

    /// Brings the blur behind the panel in line with the settings.
    fn apply_blur(&mut self) {
        let wanted = self.overlay.shared.config.lock().unwrap().blur();
        if wanted == self.blur_applied {
            return;
        }
        self.blur_applied = wanted;
        let result = (|| {
            if self.blur.is_none() {
                let blur = Blur::new(self.overlay.hwnd())?;
                win::round_corners(blur.hwnd, theme::current().skin != Skin::Retro);
                self.blur = Some(blur);
            }
            self.blur.as_ref().map_or(Ok(()), |b| b.set(wanted))
        })();
        if let Err(e) = result {
            crate::log(&format!("blur: {e}"));
            // On by default, so only someone looking at the setting needs to hear about it.
            if self.settings_open {
                self.error = Some("Couldn't blur the background. This needs Windows 11.".into());
            }
            self.overlay.shared.config.lock().unwrap().blur = false;
        }
    }

    fn reset_settings(&mut self) {
        let cfg = {
            let mut cfg = self.overlay.shared.config.lock().unwrap();
            *cfg = cfg.with_default_settings();
            config::save(&cfg);
            cfg.clone()
        };
        win::set_on_top(self.overlay.hwnd(), cfg.always_on_top);
        set_switcher(&self.overlay, cfg.switcher_tray);
        set_tray_icon(cfg.classic_tray_icon);
        if self.autostart
            && let Err(e) = win::set_autostart(false)
        {
            self.error = Some(format!("Couldn't change start-up setting: {e}"));
        }
        self.autostart = win::autostart_enabled();
    }

    fn settings(&mut self, ui: &mut egui::Ui) {
        let gap = 16.0;
        if self.confirm_defaults {
            let question = "This will reset the settings on this screen to their defaults, including Start with Windows (off). Shortcuts and app links are kept. Are you sure?";
            if self.confirm_reset(ui, question) {
                self.reset_settings();
            }
            ui.add_space(gap);
        }
        heading(ui, "General");
        ui.horizontal(|ui| {
            if ui.add_sized([110.0, 28.0], egui::Button::new("Shortcuts")).clicked() {
                self.cancel_capture();
                self.page = Some(Page::Shortcuts);
            }
            let profiles = ui.add_sized([110.0, 28.0], egui::Button::new("Profiles"));
            if profiles.on_hover_text("Link apps to profiles A to E").clicked() {
                self.cancel_capture();
                self.page = Some(Page::Profiles);
            }
        });
        ui.add_space(4.0);
        let mut restart_as_admin = false;
        {
            let mut cfg = self.overlay.shared.config.lock().unwrap();
            let before = cfg.clone();
            ui.horizontal(|ui| {
                ui.label("Open at");
                ui.radio_value(&mut cfg.position, Position::BottomRight, "Bottom right");
                ui.radio_value(&mut cfg.position, Position::Center, "Center");
                ui.radio_value(&mut cfg.position, Position::Remembered, "Where I left it")
                    .on_hover_text("Drag the panel by its header; it opens there next time");
            });
            ui.horizontal(|ui| {
                let on_top = ui
                    .checkbox(&mut cfg.always_on_top, "Open on top of other windows")
                    .on_hover_text("Turn off to let other windows cover BVM; it then stays open when you click elsewhere");
                if on_top.changed() {
                    win::set_on_top(self.overlay.hwnd(), cfg.always_on_top);
                }
                if !win::is_elevated() {
                    let warning = egui::Label::new(RichText::new("\u{26A0}").color(warning()))
                        .sense(Sense::click());
                    restart_as_admin = ui
                        .add(warning)
                        .on_hover_text("Some games block the shortcut unless BVM runs as administrator.\nClick to restart it that way.")
                        .clicked();
                }
            });
            ui.horizontal(|ui| {
                ui.label("Move mouse when opening via");
                ui.checkbox(&mut cfg.move_cursor, "Shortcut").on_hover_text("Useful in games that hide or lock the cursor");
                ui.checkbox(&mut cfg.move_cursor_tray, "Icon").on_hover_text("The tray icon or its Open menu item");
            });
            if *cfg != before {
                config::save(&cfg);
            }
        }
        // After the lock is released: quitting saves the settings.
        if restart_as_admin {
            let args = format!("{} {}", update::AFTER_UPDATE_ARG, std::process::id());
            if std::env::current_exe().is_ok_and(|exe| win::run_as_admin(&exe, &args)) {
                self.overlay.remember_position();
                quit(&self.overlay.shared);
            }
        }
        ui.add_space(gap);

        heading(ui, "Appearance");
        {
            let mut cfg = self.overlay.shared.config.lock().unwrap();
            let before = cfg.clone();
            ui.horizontal(|ui| {
                ui.label("Theme");
                egui::ComboBox::from_id_salt("theme")
                    .selected_text(cfg.theme.label())
                    .height(400.0)
                    .show_ui(ui, |ui| {
                        for t in Theme::ALL {
                            ui.selectable_value(&mut cfg.theme, t, t.label());
                        }
                    })
                    .response
                    .on_hover_text("Windows is Light or Dark, whichever mode the system is in");
            });
            ui.horizontal(|ui| {
                ui.label("Opacity").on_hover_text("How solid the panel's background is. Lower it to see through it");
                if let Some(v) = percent_slider(ui, "Opacity", 100 - cfg.transparency) {
                    cfg.transparency = 100 - v;
                }
                let see_through = cfg.transparency > 0;
                ui.add_enabled(see_through, egui::Checkbox::new(&mut cfg.blur, "Blur"))
                    .on_hover_text("Blurs what shows through the background")
                    .on_disabled_hover_text("Lower the opacity first; there is nothing to blur behind a solid background");
                ui.add_enabled_ui(see_through && cfg.blur, |ui| {
                    if let Some(v) = percent_slider(ui, "Blur strength", cfg.blur_strength) {
                        cfg.blur_strength = v;
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label("Volume layout");
                ui.radio_value(&mut cfg.volume_layout, VolumeLayout::Standard, "Standard");
                ui.radio_value(&mut cfg.volume_layout, VolumeLayout::OneLine, "Compact")
                    .on_hover_text("One line per app, without names. Hover an icon for its name; right-click it to hide the app");
            });
            ui.checkbox(&mut cfg.hide_profiles, "Hide profile buttons")
                .on_hover_text("Hides the A to E profile buttons on the Volume tab");
            // Saved once the mouse lets go, so dragging the slider doesn't rewrite the file every frame.
            self.unsaved |= *cfg != before;
            if self.unsaved && !ui.input(|i| i.pointer.any_down()) {
                config::save(&cfg);
                self.unsaved = false;
            }
        }
        ui.add_space(gap);

        heading(ui, "System");
        {
            let mut cfg = self.overlay.shared.config.lock().unwrap();
            let before = cfg.clone();
            if ui.checkbox(&mut self.autostart, "Start with Windows").changed()
                && let Err(e) = win::set_autostart(self.autostart)
            {
                self.error = Some(format!("Couldn't change start-up setting: {e}"));
                self.autostart = win::autostart_enabled();
            }
            ui.checkbox(&mut cfg.close_to_tray, "Closing minimizes to tray").on_hover_text("Turn off to quit BVM when you close it");
            if *cfg != before {
                config::save(&cfg);
            }
        }
        {
            let outputs: Vec<DeviceRow> = {
                let snap = self.overlay.shared.snapshot.lock().unwrap();
                snap.devices.iter().filter(|d| !d.input && d.enabled).cloned().collect()
            };
            let mut cfg = self.overlay.shared.config.lock().unwrap();
            let before = cfg.clone();
            ui.checkbox(&mut cfg.switcher_tray, "Show a device switcher icon in the tray").on_hover_text(
                "Left-click it to switch output; right-click it to pick one",
            );
            if cfg.switcher_tray {
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    ui.label(RichText::new("Click cycles").color(text_dim()));
                    ui.radio_value(&mut cfg.switch_mode, SwitchMode::Favorites, "Favorites")
                        .on_hover_text("The outputs you starred on the Devices tab");
                    ui.radio_value(&mut cfg.switch_mode, SwitchMode::All, "All devices");
                    let custom = ui.radio_value(&mut cfg.switch_mode, SwitchMode::Custom, "Custom")
                        .on_hover_text("Pick which outputs");
                    egui::Popup::menu(&custom).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                        ui.label(RichText::new("Outputs to cycle through").size(12.0).color(text_dim()));
                        for d in &outputs {
                            let mut on = cfg.switch_custom.contains(&d.id);
                            if ui.checkbox(&mut on, &d.name).changed() {
                                if on {
                                    cfg.switch_custom.push(d.id.clone());
                                } else {
                                    cfg.switch_custom.retain(|id| id != &d.id);
                                }
                            }
                        }
                    });
                });
            }
            if *cfg != before {
                let on = cfg.switcher_tray;
                config::save(&cfg);
                drop(cfg);
                if on != before.switcher_tray {
                    set_switcher(&self.overlay, on);
                }
            }
        }
        let ctx = ui.ctx().clone();
        let classic_icon = self
            .classic_icon
            .get_or_insert_with(|| {
                let icon = win::classic_volume_rgba(32)?;
                let img = egui::ColorImage::from_rgba_unmultiplied([icon.size, icon.size], &icon.rgba);
                Some(ctx.load_texture("classic_volume", img, egui::TextureOptions::LINEAR))
            })
            .clone();
        {
            let mut cfg = self.overlay.shared.config.lock().unwrap();
            let before = cfg.clone();
            if let Some(tex) = classic_icon {
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut cfg.classic_tray_icon, "Use the classic Windows volume icon in the tray").changed() {
                        set_tray_icon(cfg.classic_tray_icon);
                    }
                    ui.add(egui::Image::new((tex.id(), Vec2::splat(18.0))).tint(if theme::light() { text() } else { Color32::WHITE }));
                });
            }
            ui.checkbox(&mut cfg.legacy_sound_settings, "Device settings open the classic Sound control panel").on_hover_text(
                "What the ⚙ next to Output and Input opens. Off: the modern Windows Settings page. On: the old (legacy) Sound window",
            );
            if *cfg != before {
                config::save(&cfg);
            }
        }
        ui.add_space(gap);
        updates::settings(ui, &self.overlay);
        ui.horizontal(|ui| {
            updates::footer(ui, &self.overlay);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Windows 95 had no colored buttons.
                let quit_button = if theme::current().skin == Skin::Retro {
                    egui::Button::new(RichText::new("Quit BVM").size(12.0))
                } else {
                    egui::Button::new(RichText::new("Quit BVM").size(12.0).color(Color32::WHITE))
                        .fill(Color32::from_rgb(122, 56, 60))
                };
                // add_sized centres the text; a min_size alone would push it to the layout's right.
                if ui.add_sized([78.0, 24.0], quit_button).clicked() {
                    self.overlay.remember_position();
                    quit(&self.overlay.shared);
                }
            });
        });
    }

    fn profiles_screen(&mut self, ui: &mut egui::Ui) {
        let help = "While a linked app runs, its profile is active. When it closes, your previous profile comes back.";
        ui.label(RichText::new(help).size(12.0).color(text_dim()));
        ui.add_space(12.0);
        heading(ui, "Link an app to a profile");
        self.rules(ui);
        ui.add_space(8.0);
    }

    /// The app rules as a card: one row per rule and a last row to add one, in three aligned columns.
    fn rules(&mut self, ui: &mut egui::Ui) {
        const NAME_W: f32 = 180.0;
        const PICK_W: f32 = 52.0;
        const BUTTON_W: f32 = 68.0;
        const ROW_H: f32 = 26.0;
        let card = egui::Frame::new().fill(card()).stroke(theme::card_edge()).corner_radius(round(10)).inner_margin(8);
        card.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().interact_size.y = ROW_H;
            ui.spacing_mut().item_spacing.y = 6.0;

            let mut cfg = self.overlay.shared.config.lock().unwrap();
            let mut remove = None;
            let mut changed = false;
            for (i, rule) in cfg.rules.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    let cell = egui::Layout::left_to_right(egui::Align::Center);
                    ui.allocate_ui_with_layout(Vec2::new(NAME_W, ROW_H), cell, |ui| {
                        ui.set_min_width(NAME_W);
                        ui.add_space(4.0);
                        ui.add(egui::Label::new(RichText::new(&rule.exe).color(text())).truncate());
                    });
                    changed |= profile_combo(ui, ("rule", i), &mut rule.profile);
                    let button = egui::Button::new("Remove").fill(danger().gamma_multiply(0.35));
                    if ui.add_sized([BUTTON_W, ROW_H], button).clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                cfg.rules.remove(i);
                changed = true;
            }
            if changed {
                config::save(&cfg);
            }
            drop(cfg);

            if let Some(path) = self.overlay.picked_exe.lock().unwrap().take() {
                self.new_rule_exe = path.rsplit('\\').next().unwrap_or_default().to_lowercase();
            }
            ui.horizontal(|ui| {
                let field_w = NAME_W - PICK_W - ui.spacing().item_spacing.x;
                let edit = egui::TextEdit::singleline(&mut self.new_rule_exe)
                    .hint_text("game.exe")
                    .align(egui::Align2::LEFT_CENTER);
                let field = ui.add_sized([field_w, ROW_H], edit);
                self.running_apps_list(ui, &field);
                let pick = ui.add_sized([PICK_W, ROW_H], egui::Button::new("Pick"));
                if pick.on_hover_text("Choose a program file in Explorer").clicked() {
                    self.pick_exe();
                }
                profile_combo(ui, "new_rule", &mut self.new_rule_profile);
                if ui.add_sized([BUTTON_W, ROW_H], egui::Button::new("Add")).clicked() {
                    match valid_exe(&self.new_rule_exe) {
                        Some(exe) => {
                            let mut cfg = self.overlay.shared.config.lock().unwrap();
                            cfg.rules.retain(|r| r.exe != exe);
                            cfg.rules.push(Rule { exe, profile: self.new_rule_profile });
                            config::save(&cfg);
                            self.new_rule_exe.clear();
                            self.error = None;
                        }
                        None => self.error = Some("Enter a program name ending in .exe, like game.exe.".into()),
                    }
                }
            });
        });
    }

    /// The running apps, shown after a click in the rule's name field until one is picked or the user clicks elsewhere.
    fn running_apps_list(&mut self, ui: &mut egui::Ui, field: &egui::Response) {
        self.apps_list_open |= field.clicked();
        if !self.apps_list_open {
            return;
        }
        let list = self.windowed_apps.get_or_insert_with(win::windowed_apps);
        let picked = &mut self.new_rule_exe;
        let mut chosen = false;
        let popup = egui::Popup::from_response(field).open(true).show(|ui| {
            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                for app in list.iter() {
                    if ui.button(app).clicked() {
                        *picked = app.clone();
                        chosen = true;
                    }
                }
            });
        });
        let pointer = ui.input(|i| i.pointer.latest_pos());
        let over_list = popup.is_some_and(|p| pointer.is_some_and(|at| p.response.rect.expand(8.0).contains(at)));
        let clicked_away = ui.input(|i| i.pointer.any_pressed()) && !field.contains_pointer();
        if chosen || (!over_list && (clicked_away || field.lost_focus())) {
            self.apps_list_open = false;
            self.windowed_apps = None; // read again next time, apps come and go
        }
    }

    /// Opens Explorer's file dialog on its own thread; `rules` picks the result up.
    fn pick_exe(&mut self) {
        let overlay = self.overlay.clone();
        if overlay.picking.swap(true, Ordering::Relaxed) {
            return;
        }
        // The dialog takes the focus; don't let that close the panel.
        self.pinned = Some(false);
        std::thread::spawn(move || {
            if let Some(path) = win::pick_exe(overlay.hwnd) {
                *overlay.picked_exe.lock().unwrap() = Some(path);
            }
            overlay.picking.store(false, Ordering::Relaxed);
            overlay.ctx.request_repaint();
        });
    }

    /// The bottom edge and corners, which drag the list taller or shorter. `list` is its height now,
    /// `height` the most it may take.
    fn resize_edge(&mut self, ui: &mut egui::Ui, list: f32, height: f32) {
        let window = ui.ctx().content_rect();
        let corner = Vec2::splat(14.0);
        let edges = [
            Rect::from_min_max(Pos2::new(window.left(), window.bottom() - 7.0), window.max),
            Rect::from_min_size(window.left_bottom() - Vec2::new(0.0, corner.y), corner),
            Rect::from_min_size(window.max - corner, corner),
        ];
        for (i, rect) in edges.into_iter().enumerate() {
            let edge = ui
                .interact(rect, ui.scope_id().with(("resize", i)), Sense::drag())
                .on_hover_and_drag_cursor(egui::CursorIcon::ResizeVertical);
            if edge.drag_started() {
                self.resizing = Some((win::cursor_y(), list));
                // Keeps the top where it is while the height changes.
                self.overlay.moved.store(true, Ordering::Relaxed);
            }
        }
        if let Some((from, _)) = self.resizing
            && !ui.input(|i| i.pointer.primary_down())
        {
            self.resizing = None;
            if win::cursor_y() != from {
                let mut cfg = self.overlay.shared.config.lock().unwrap();
                *(if self.devices_tab { &mut cfg.devices_height } else { &mut cfg.volume_height }) = Some(height);
                config::save(&cfg);
            }
        }
    }

    /// The X button and Alt+F4: hide to the tray, or quit if the user turned that off.
    fn close(&mut self) {
        if self.overlay.shared.config.lock().unwrap().close_to_tray {
            self.cancel_capture();
            self.overlay.hide();
        } else {
            self.overlay.remember_position();
            quit(&self.overlay.shared);
        }
    }

}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        theme::window_fill(self.overlay.shared.config.lock().unwrap().opacity()).to_normalized_gamma_f32()
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Windows' own mode can change at any time; look again every few seconds.
        let theme = self.overlay.shared.config.lock().unwrap().theme;
        let changed = self.theme_applied != Some(theme);
        if changed || (theme == Theme::Windows && self.theme_checked.elapsed() > Duration::from_secs(3)) {
            self.theme_checked = Instant::now();
            let look = theme::resolve(theme);
            if changed || look != theme::current() {
                theme::set(look);
                style(ctx);
                ctx.set_fonts(theme::fonts());
                win::round_corners(self.overlay.hwnd(), look.skin != Skin::Retro);
                if let Some(blur) = &self.blur {
                    win::round_corners(blur.hwnd, look.skin != Skin::Retro);
                }
                ctx.request_repaint();
            }
            self.theme_applied = Some(theme);
        }
        self.apply_blur();
        self.frames += 1;
        if self.frames == 2 {
            if self.start_visible { self.overlay.show(Via::Other) } else { self.overlay.hide() }
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            // Alt+F4 does what the close button does.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.close();
        }
        if self.overlay.open_settings.swap(false, Ordering::Relaxed) {
            self.settings_open = true;
            self.page = None;
        }
        if self.overlay.open_devices.swap(false, Ordering::Relaxed) {
            self.cancel_capture();
            (self.devices_tab, self.settings_open, self.page) = (true, false, None);
        }
        self.overlay.on_devices.store(self.devices_tab && !self.settings_open, Ordering::Relaxed);
        if self.overlay.just_shown.swap(false, Ordering::Relaxed) {
            self.had_focus = false;
            self.windowed_apps = None;
            self.apps_list_open = false;
            self.resizing = None;
        }
        updates::apply(&self.overlay);
        if let Some(n) = self.overlay.shared.notice.lock().unwrap().take() {
            self.error = Some(n);
        }
        if !self.overlay.shared.visible.load(Ordering::Relaxed) {
            return;
        }
        self.update_levels(ctx);
        // Clicking anywhere else (back into the game) closes the panel.
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(false));
        // A Windows settings window opened from a device keeps the panel open until you come back to it.
        match (self.pinned, focused) {
            (Some(false), false) => self.pinned = Some(true),
            (Some(true), true) => self.pinned = None,
            _ => {}
        }
        if focused {
            self.had_focus = true;
        } else if self.had_focus && self.frames > 2 && debug_pin().is_none() && self.pinned.is_none()
            && self.overlay.shared.config.lock().unwrap().always_on_top
        {
            self.had_focus = false;
            self.cancel_capture();
            self.overlay.hide();
        }
        if self.capturing.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.page.is_some() {
                self.page = None
            } else if self.settings_open {
                self.settings_open = false
            } else {
                self.overlay.hide()
            }
        }
        self.overrides.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(2));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let snap = self.overlay.shared.snapshot.lock().unwrap().clone();
        let (hide_profiles, opacity) = {
            let cfg = self.overlay.shared.config.lock().unwrap();
            (cfg.hide_profiles, cfg.opacity())
        };
        // The narrow right margin lets the list's scroll bar sit near the window edge.
        let margin = egui::Margin { left: 16, right: 3, top: 14, bottom: 8 };
        theme::backdrop(ui.painter(), ui.max_rect(), opacity);
        egui::Frame::new().inner_margin(margin).show(ui, |ui| {
            ui.set_width(WIDTH - 19.0);
            theme::title_bar(ui, WIDTH);
            // Everything above the list keeps the normal 16px right margin.
            ui.scope(|ui| {
                ui.set_max_width(WIDTH - 32.0);
                // The whole top of the window moves it. Registered before the tabs and buttons so they still get their clicks.
                let header = Rect::from_min_max(Pos2::ZERO, Pos2::new(WIDTH, ui.cursor().top() + 28.0));
                if ui.interact(header, ui.scope_id().with("drag"), Sense::drag()).drag_started() {
                    self.overlay.moved.store(true, Ordering::Relaxed);
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                ui.horizontal(|ui| {
                    ui.set_height(28.0);
                    if self.settings_open {
                        let title = match self.page {
                            Some(Page::Shortcuts) => "Shortcuts",
                            Some(Page::Profiles) => "Profiles",
                            None => "Settings",
                        };
                        ui.label(RichText::new(title).size(15.0).color(text()));
                        if self.page.is_none() && !self.confirm_defaults && self.settings_changed() {
                            ui.add_space(4.0);
                            let button = egui::Button::new(RichText::new("Defaults").size(12.0));
                            if ui.add(button).on_hover_text("Put these settings back the way BVM comes").clicked() {
                                self.confirm_defaults = true;
                            }
                        }
                    } else {
                        if tab_button(ui, "Volume", !self.devices_tab).clicked() {
                            self.devices_tab = false;
                        }
                        if tab_button(ui, "Devices", self.devices_tab).clicked() {
                            self.devices_tab = true;
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let close_tip = if self.overlay.shared.config.lock().unwrap().close_to_tray { "Close to tray" } else { "Quit BVM" };
                        if close_button(ui).on_hover_text(close_tip).clicked() {
                            self.close();
                        }
                        let (icon, tip) = if self.settings_open { ("Go back", "Back") } else { ("⚙", "Settings") };
                        let gear = ui.add(header_button(icon, 15.0)).on_hover_text(tip);
                    if !self.settings_open && self.overlay.updates.available().is_some() {
                        // A dot on the gear says there is a newer version.
                        ui.painter().circle_filled(gear.rect.right_top() + Vec2::new(-6.0, 6.0), 3.0, accent());
                    }
                    if gear.clicked() {
                            self.cancel_capture();
                            if self.page.is_some() {
                            self.page = None;
                        } else {
                            self.settings_open = !self.settings_open;
                        }
                        }
                    });
                });
                if !self.settings_open && !self.devices_tab && !hide_profiles {
                    ui.add_space(8.0);
                    if let Some(p) = profile_bar(ui, snap.profile, ui.available_width()) {
                        self.send(Cmd::Profile(p));
                    }
                }
            });
            // The "Show hidden" line takes part of this gap, so the list moves down only a little for it.
            let hidden_line = !self.settings_open && !self.devices_tab && {
                let cfg = self.overlay.shared.config.lock().unwrap();
                snap.apps.iter().any(|a| cfg.hidden_apps.contains(&a.key))
            };
            ui.add_space(if hidden_line { 9.0 } else if self.settings_open { 15.0 } else { 18.0 });
            updates::prompt(ui, &self.overlay);
            let view = (self.settings_open, self.page, self.devices_tab);
            if view != self.error_view {
                self.error_view = view;
                self.error = None;
                self.confirm_defaults = false;
                self.apps_list_open = false;
                self.resizing = None;
            }
            if let Some(e) = &self.error {
                ui.set_max_width(WIDTH - 32.0);
                ui.colored_label(danger(), e);
                ui.add_space(6.0);
            }
            // Settings may grow taller than the lists, so the default setup fits without a scroll bar.
            let screen = ui.input(|i| i.viewport().monitor_size).map_or(f32::MAX, |s| s.y);
            let mut chosen = None;
            let mut only_master = false;
            let max_body = if self.settings_open && self.page.is_none() {
                SETTINGS_BODY_HEIGHT.min(screen - 140.0)
            } else if self.settings_open {
                MAX_BODY_HEIGHT
            } else {
                chosen = {
                    let cfg = self.overlay.shared.config.lock().unwrap();
                    if self.devices_tab { cfg.devices_height } else { cfg.volume_height }
                };
                let wanted = match self.resizing {
                    Some((from, list)) => list + (win::cursor_y() - from) as f32 / ui.ctx().pixels_per_point(),
                    None => chosen.unwrap_or(MAX_BODY_HEIGHT),
                };
                let least = if self.devices_tab { MIN_DEVICES_HEIGHT } else { self.master_height };
                only_master = !self.devices_tab && wanted <= least;
                // 60: the taskbar and a little air.
                wanted.min(screen - self.around_list - 60.0).max(least)
            };
            let mut area = egui::ScrollArea::vertical().max_height(max_body).min_scrolled_height(0.0).auto_shrink([false, true]);
            if only_master {
                // Nothing but the master volume fits, so the list stays at its top.
                area = area.vertical_scroll_offset(0.0).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
            }
            let out = area.show(ui, |ui| {
                // The scroll bar floats in this strip, right of the content.
                ui.set_max_width(WIDTH - 32.0);
                if self.settings_open {
                    match self.page {
                        Some(Page::Shortcuts) => self.shortcuts_screen(ui),
                        Some(Page::Profiles) => self.profiles_screen(ui),
                        None => self.settings(ui),
                    }
                } else if self.devices_tab {
                    self.devices(ui, &snap)
                } else {
                    self.mixer(ui, &snap)
                }
            });
            let above_body = out.inner_rect.top() - ui.min_rect().top();
            let body = out.content_size.y.min(max_body);
            self.wanted_height = above_body + body;
            self.around_list = above_body + margin.sum().y;
            // Only a list that scrolls can be made taller; once resized, it can always be changed back.
            if !self.settings_open && (out.content_size.y > max_body || chosen.is_some() || self.resizing.is_some()) {
                self.resize_edge(ui, body, max_body);
            }
        });

        theme::decorate(ui.ctx());
        theme::outline(ui.ctx(), opacity);

        // Fit the window to its content.
        let height = (self.wanted_height + margin.sum().y).ceil();
        if (height - self.overlay.height()).abs() >= 1.0 {
            self.overlay.height_bits.store(height.to_bits(), Ordering::Relaxed);
            if self.overlay.shared.visible.load(Ordering::Relaxed) {
                if self.overlay.moved.load(Ordering::Relaxed) {
                    win::resize(self.overlay.hwnd(), WIDTH, height, self.resizing.is_some());
                } else {
                    let (pos, last, on_top) = {
                        let c = self.overlay.shared.config.lock().unwrap();
                        (c.position, c.last_pos, c.always_on_top)
                    };
                    win::place(self.overlay.hwnd(), WIDTH, height, pos, last, false, on_top);
                }
            }
        }
    }
}

/// Debug builds only: BVM_DEBUG_PIN keeps the panel open when it loses focus (for screenshots);
/// the value "settings" also opens it on the settings page.
fn debug_pin() -> Option<String> {
    if cfg!(debug_assertions) { std::env::var("BVM_DEBUG_PIN").ok() } else { None }
}

// ---- Widgets ----

/// Slim volume bar. The dim fill is the volume; the bright part inside it is what the app is playing right now.
/// Returns the new value if the user changed it, and where the handle is drawn.
fn level_slider(ui: &mut egui::Ui, name: &str, value: f32, level: f32, muted: bool, height: f32) -> (Option<f32>, Pos2) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click_and_drag());
    let id = resp.id;
    let mut new = None;
    if let Some(p) = resp.interact_pointer_pos()
        && (resp.dragged() || resp.is_pointer_button_down_on())
    {
        new = Some(((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0));
    }
    if resp.drag_started() || resp.clicked() {
        resp.request_focus();
    }
    let step = |up: bool| (value + if up { 0.02 } else { -0.02 }).clamp(0.0, 1.0);
    if resp.has_focus() {
        ui.input(|i| {
            if i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::ArrowUp) {
                new = Some(step(true));
            } else if i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::ArrowDown) {
                new = Some(step(false));
            }
        });
    }
    if resp.hovered() {
        let wheel: f32 = ui.input(|i| {
            i.events.iter().map(|e| if let egui::Event::MouseWheel { delta, .. } = e { delta.y } else { 0.0 }).sum()
        });
        if wheel != 0.0 {
            new = Some(step(wheel > 0.0));
        }
    }
    let new = new.map(|v| (v * 100.0).round() / 100.0).filter(|v| (v - value).abs() > f32::EPSILON);

    let target = new.unwrap_or(value);
    let active = resp.dragged() || resp.is_pointer_button_down_on();
    let shown = ui.ctx().animate_value_with_time(id.with("v"), target, if active { 0.0 } else { GLIDE });
    let hot = ui.ctx().animate_bool_with_time(id.with("hot"), resp.hovered() || active || resp.has_focus(), 0.12);

    let p = ui.painter();
    let skin = theme::current().skin;
    let track_h = if skin == Skin::Flat { 8.0 } else { 12.0 };
    let track = Rect::from_center_size(rect.center(), Vec2::new(rect.width(), track_h));
    let radius = round(4);
    let fill_w = track.width() * shown;
    let live = level.clamp(0.0, 1.0);
    if skin == Skin::Retro {
        theme::retro_bar(p, track, shown, live, muted);
    } else {
        p.rect_filled(track, radius, self::track());
        if fill_w > 0.5 {
            let fill = Rect::from_min_size(track.min, Vec2::new(fill_w, track_h));
            let (dim, bright) = if muted { (ink(78), ink(78)) } else { (bar().gamma_multiply(0.42), bar()) };
            p.rect_filled(fill, radius, dim);
            let live_w = if muted { 0.0 } else { fill_w * live };
            if live_w > 0.5 {
                p.rect_filled(Rect::from_min_size(track.min, Vec2::new(live_w, track_h)), radius, bright);
            }
            if skin == Skin::Aero {
                p.add(theme::gloss(fill, radius, 105));
            }
        }
    }
    let handle_h = egui::lerp(14.0..=18.0, hot);
    let x = (track.left() + fill_w).clamp(track.left() + 2.0, track.right() - 2.0);
    let handle = Rect::from_center_size(Pos2::new(x, rect.center().y), Vec2::new(4.0, handle_h));
    theme::handle(p, handle);
    if resp.has_focus() {
        p.rect_stroke(track.expand(3.0), round(6), Stroke::new(1.0, accent()), egui::StrokeKind::Outside);
    }
    let pct = (target * 100.0).round() as f64;
    resp.widget_info(|| egui::WidgetInfo::slider(true, pct, name));
    (new, handle.center())
}

/// A short slider with its percentage behind it, for Settings. Returns the new value if the user changed it.
fn percent_slider(ui: &mut egui::Ui, name: &str, value: u8) -> Option<u8> {
    let new = ui
        .allocate_ui(Vec2::new(84.0, 18.0), |ui| level_slider(ui, name, f32::from(value) / 100.0, 1.0, false, 18.0).0)
        .inner
        .map(|v| (v * 100.0).round() as u8);
    // A fixed width, so the row doesn't shift while the number changes.
    let (rect, _) = ui.allocate_exact_size(Vec2::new(32.0, 18.0), Sense::hover());
    let label = format!("{}%", new.unwrap_or(value));
    ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.5), text_dim());
    new
}

/// Speaker (or microphone) mute button. Returns true when clicked.
fn mute_button(ui: &mut egui::Ui, muted: bool, name: &str, mic: bool, size: f32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let p = ui.painter();
    if resp.hovered() || resp.has_focus() {
        hover_spot(p, rect, size / 2.0);
    }
    let color = if muted { danger() } else if resp.hovered() { text() } else { text_dim() };
    if mic { paint_mic(p, rect.center(), color, muted) } else { paint_speaker(p, rect.center(), color, muted, (size / ICON).min(1.0)) }
    let tip = if muted { "Unmute" } else { "Mute" };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{tip} {name}")));
    resp.on_hover_text(tip).clicked()
}

/// Small round icon button with a hover circle.
fn icon_button(ui: &mut egui::Ui, tip: &str, paint: impl FnOnce(&egui::Painter, Pos2, Color32)) -> egui::Response {
    icon_response(ui, tip, paint)
}

fn icon_response(ui: &mut egui::Ui, tip: &str, paint: impl FnOnce(&egui::Painter, Pos2, Color32)) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(ICON), Sense::click());
    let p = ui.painter();
    if resp.hovered() || resp.has_focus() {
        hover_spot(p, rect, ICON / 2.0);
    }
    paint(p, rect.center(), if resp.hovered() { text() } else { text_dim() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    resp.on_hover_text(tip)
}

/// Behind a hovered icon button.
fn hover_spot(p: &egui::Painter, rect: Rect, radius: f32) {
    if theme::current().skin == Skin::Retro {
        p.rect(rect, CornerRadius::ZERO, shade(48), theme::edge(false), egui::StrokeKind::Inside);
    } else {
        p.circle_filled(rect.center(), radius, shade(48));
    }
}

/// The dot left of a device: filled when it is Windows' default, click to make it so.
fn default_dot(ui: &mut egui::Ui, on: bool, enabled: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(18.0, 26.0), Sense::click());
    let p = ui.painter();
    let c = rect.center();
    if on {
        p.circle_filled(c, 5.5, accent());
    } else {
        let color = if resp.hovered() && enabled { text() } else { ink(if enabled { 90 } else { 60 }) };
        p.circle_stroke(c, 5.0, Stroke::new(1.5, color));
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, "Default device"));
    resp
}

/// Text tab in the header; the active one is bright with an accent underline.
fn tab_button(ui: &mut egui::Ui, text: &str, active: bool) -> egui::Response {
    let font = egui::FontId::proportional(15.0);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, self::text());
    let size = galley.size() + Vec2::new(12.0, 10.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let color = if active { strong() } else if resp.hovered() { self::text() } else { text_dim() };
    if resp.hovered() && !active {
        ui.painter().rect_filled(rect, round(6), shade(40));
    }
    ui.painter().galley_with_override_text_color(rect.center() - galley.size() / 2.0 - Vec2::new(0.0, 1.0), galley, color);
    if active {
        let line = Rect::from_min_max(Pos2::new(rect.left() + 6.0, rect.bottom() - 2.0), Pos2::new(rect.right() - 6.0, rect.bottom()));
        ui.painter().rect_filled(line, round(1), accent());
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, text));
    resp
}

fn paint_star(p: &egui::Painter, c: Pos2, color: Color32, filled: bool) {
    let pts: Vec<Pos2> = (0..10)
        .map(|i| {
            let r = if i % 2 == 0 { 7.0 } else { 3.0 };
            let a = std::f32::consts::PI * (i as f32 / 5.0) - std::f32::consts::FRAC_PI_2;
            Pos2::new(c.x + r * a.cos(), c.y + 0.5 + r * a.sin())
        })
        .collect();
    if filled {
        // A star is concave; fill it as a fan of triangles around the centre.
        for i in 0..10 {
            let tri = vec![c + Vec2::new(0.0, 0.5), pts[i], pts[(i + 1) % 10]];
            p.add(egui::Shape::convex_polygon(tri, color, Stroke::NONE));
        }
    } else {
        p.add(egui::Shape::closed_line(pts, Stroke::new(1.4, color)));
    }
}

/// Spatial sound: a listener dot with sound arcs on both sides.
fn paint_surround(p: &egui::Painter, c: Pos2, color: Color32) {
    p.circle_filled(c, 2.2, color);
    let s = Stroke::new(1.4, color);
    for r in [4.5f32, 7.5] {
        for side in [0.0f32, std::f32::consts::PI] {
            let pts: Vec<Pos2> = (-3..=3).map(|i| { let a = side + i as f32 * 0.22; Pos2::new(c.x + r * a.cos(), c.y + r * a.sin()) }).collect();
            p.add(egui::Shape::line(pts, s));
        }
    }
}

/// Enhancements: a voice waveform.
fn paint_wave(p: &egui::Painter, c: Pos2, color: Color32) {
    for (i, h) in [3.0f32, 7.0, 10.0, 6.0, 3.5].into_iter().enumerate() {
        let x = c.x - 6.0 + i as f32 * 3.0;
        p.line_segment([Pos2::new(x, c.y - h / 2.0), Pos2::new(x, c.y + h / 2.0)], Stroke::new(1.6, color));
    }
}

/// Mic test: someone speaking, as a plain head and shoulders with sound waves in front.
fn paint_mic_test(p: &egui::Painter, c: Pos2, color: Color32) {
    let at = |x: f32, y: f32| Pos2::new(c.x + x, c.y + y);
    p.circle_filled(at(2.5, -3.0), 3.4, color);
    let shoulders = (0..=12)
        .map(|i| {
            let a = std::f32::consts::PI * (1.0 + i as f32 / 12.0);
            at(2.5 + 5.5 * a.cos(), 7.0 + 5.0 * a.sin())
        })
        .collect();
    p.add(egui::Shape::convex_polygon(shoulders, color, Stroke::NONE));
    for radius in [3.0, 5.5] {
        let wave = (0..=8)
            .map(|i| {
                let a = std::f32::consts::PI * (0.75 + 0.5 * i as f32 / 8.0);
                at(-2.0 + radius * a.cos(), -1.0 + radius * a.sin())
            })
            .collect();
        p.add(egui::Shape::line(wave, Stroke::new(1.2, color)));
    }
}

/// Test sound: two beamed eighth notes.
fn paint_note(p: &egui::Painter, c: Pos2, color: Color32) {
    let at = |x: f32, y: f32| Pos2::new(c.x + x, c.y + y);
    let stem = Stroke::new(1.4, color);
    p.circle_filled(at(-3.5, 4.5), 2.5, color);
    p.circle_filled(at(4.0, 3.0), 2.5, color);
    p.line_segment([at(-1.7, 4.5), at(-1.7, -4.5)], stem);
    p.line_segment([at(5.8, 3.0), at(5.8, -6.0)], stem);
    let beam = vec![at(-2.4, -5.0), at(6.5, -6.7), at(6.5, -3.9), at(-2.4, -2.2)];
    p.add(egui::Shape::convex_polygon(beam, color, Stroke::NONE));
}

fn paint_mic(p: &egui::Painter, c: Pos2, color: Color32, muted: bool) {
    let s = Stroke::new(1.6, color);
    let capsule = Rect::from_center_size(Pos2::new(c.x, c.y - 2.5), Vec2::new(5.5, 10.0));
    p.rect_filled(capsule, CornerRadius::same(3), color);
    let arc: Vec<Pos2> = (0..=8)
        .map(|i| {
            let a = std::f32::consts::PI * i as f32 / 8.0;
            Pos2::new(c.x + 5.5 * a.cos(), c.y + 0.5 + 4.5 * a.sin())
        })
        .collect();
    p.add(egui::Shape::line(arc, s));
    p.line_segment([Pos2::new(c.x, c.y + 5.0), Pos2::new(c.x, c.y + 7.5)], s);
    if muted {
        p.line_segment([Pos2::new(c.x - 7.0, c.y - 7.0), Pos2::new(c.x + 7.0, c.y + 7.0)], Stroke::new(1.8, color));
    }
}

/// `k` scales the whole symbol; 1 is about 16 points wide.
fn paint_speaker(p: &egui::Painter, c: Pos2, color: Color32, muted: bool, k: f32) {
    let at = |x: f32, y: f32| c + Vec2::new(x, y) * k;
    p.rect_filled(Rect::from_min_max(at(-7.0, -3.0), at(-3.5, 3.0)), CornerRadius::same(1), color);
    let cone = vec![at(-3.5, -3.0), at(1.0, -7.0), at(1.0, 7.0), at(-3.5, 3.0)];
    p.add(egui::Shape::convex_polygon(cone, color, Stroke::NONE));
    let s = Stroke::new((1.6 * k).max(1.2), color);
    if muted {
        p.line_segment([at(4.0, -3.5), at(9.0, 3.5)], s);
        p.line_segment([at(9.0, -3.5), at(4.0, 3.5)], s);
    } else {
        for r in [5.0f32, 8.5] {
            let pts: Vec<Pos2> = (-4..=4)
                .map(|i| {
                    let a = i as f32 * 0.16;
                    at(1.0 + r * a.cos(), r * a.sin())
                })
                .collect();
            p.add(egui::Shape::line(pts, s));
        }
    }
}

fn app_icon(ui: &egui::Ui, rect: Rect, icon: Option<&TextureHandle>, name: &str, is_master: bool, faded: bool) {
    let k = rect.width() / 26.0;
    match icon {
        Some(t) => {
            let tint = if faded { Color32::WHITE.gamma_multiply(0.4) } else { Color32::WHITE };
            egui::Image::new((t.id(), rect.size())).tint(tint).paint_at(ui, rect);
        }
        None => {
            let p = ui.painter();
            // At the smallest size the speaker needs the tile's room to stay readable.
            let bare = is_master && k < 0.6;
            if !bare {
                p.rect_filled(rect, round((7.0 * k).round() as u8), shade(52));
            }
            if is_master {
                let k = if bare { 0.8 } else { k };
                paint_speaker(p, rect.center() + Vec2::new(-k, 0.0), text(), false, k);
            } else {
                let letter = name.chars().next().unwrap_or('?').to_uppercase().to_string();
                let color = if faded { text_dim() } else { text() };
                p.text(rect.center(), egui::Align2::CENTER_CENTER, letter, egui::FontId::proportional((13.0 * k).max(9.0)), color);
            }
        }
    }
}

/// A–E as five separate buttons across the header; the active one is filled.
fn profile_bar(ui: &mut egui::Ui, active: usize, width: f32) -> Option<usize> {
    let gap = 6.0;
    let cell = Vec2::new((width - gap * (PROFILES - 1) as f32) / PROFILES as f32, 26.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, cell.y), Sense::hover());
    let mut picked = None;
    for (i, name) in PROFILE_NAMES.iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(rect.left() + i as f32 * (cell.x + gap), rect.top()), cell);
        let resp = ui.interact(r, ui.scope_id().with(("profile", i)), Sense::click());
        let fill = if i == active {
            accent()
        } else if resp.hovered() {
            shade(52)
        } else {
            shade(40)
        };
        ui.painter().rect(r, round(6), fill, theme::edge(i == active), egui::StrokeKind::Inside);
        let color = if i == active { on_accent() } else if resp.hovered() { text() } else { text_dim() };
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, *name, egui::FontId::proportional(13.0), color);
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, true, i == active, format!("Profile {name}"))
        });
        if resp.on_hover_text(format!("Profile {name}")).clicked() && i != active {
            picked = Some(i);
        }
    }
    picked
}

fn profile_combo(ui: &mut egui::Ui, id: impl std::hash::Hash + std::fmt::Debug, profile: &mut usize) -> bool {
    let before = *profile;
    egui::ComboBox::from_id_salt(id)
        .width(80.0)
        .selected_text(format!("Profile {}", PROFILE_NAMES[*profile]))
        .show_ui(ui, |ui| {
            for (i, n) in PROFILE_NAMES.iter().enumerate() {
                ui.selectable_value(profile, i, format!("Profile {n}"));
            }
        });
    *profile != before
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(text_dim()));
    ui.add_space(2.0);
}

/// "Game.EXE " -> Some("game.exe"); anything that isn't a bare exe name -> None.
fn valid_exe(input: &str) -> Option<String> {
    let s = input.trim().to_lowercase();
    let ok = s.len() > 4 && s.ends_with(".exe") && !s.contains(['\\', '/', ':', '"']);
    ok.then_some(s)
}

fn build_tray(overlay: Arc<Overlay>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let menu = main_menu(&overlay);
    let tray = TrayIconBuilder::new()
        .with_id(MAIN_TRAY)
        .with_tooltip(crate::TITLE)
        .with_icon(tray_icon(overlay.shared.config.lock().unwrap().classic_tray_icon).ok_or("no tray icon available")?)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()?;
    TRAY.with(|t| *t.borrow_mut() = Some(tray));

    let ov = overlay.clone();
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| match e {
        TrayIconEvent::Click { id, button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => {
            if id.as_ref() == SWITCHER_TRAY { cycle_output(&ov) } else { ov.toggle(Via::Icon) }
        }
        // Rebuild the device menu as the mouse arrives, so a right-click always shows the current devices.
        TrayIconEvent::Enter { id, .. } if id.as_ref() == SWITCHER_TRAY => refresh_switcher(&ov.shared),
        TrayIconEvent::Enter { id, .. } if id.as_ref() == MAIN_TRAY => TRAY.with(|t| {
            if let Some(tray) = t.borrow().as_ref() {
                tray.set_menu(Some(Box::new(main_menu(&ov))));
            }
        }),
        _ => {}
    }));

    MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
        if let Some(device) = e.id.as_ref().strip_prefix(DEVICE_ITEM) {
            let _ = overlay.tx.send(Cmd::SetDefault(device.to_string()));
        } else if e.id == OPEN_ITEM {
            overlay.show(Via::Icon);
        } else if e.id == SETTINGS_ITEM {
            overlay.open_settings.store(true, Ordering::Relaxed);
            overlay.show(Via::Other);
        } else if e.id == UPDATE_ITEM {
            overlay.open_settings.store(true, Ordering::Relaxed);
            overlay.show(Via::Other);
            updates::install(&overlay);
        } else if e.id == QUIT_ITEM {
            overlay.remember_position();
            quit(&overlay.shared);
        }
    })));
    Ok(())
}

fn quit(shared: &Shared) -> ! {
    config::save(&shared.config.lock().unwrap());
    TRAY.with(|t| t.borrow_mut().take());
    SWITCHER.with(|t| t.borrow_mut().take());
    std::process::exit(0);
}

const MAIN_TRAY: &str = "bvm";
const SWITCHER_TRAY: &str = "bvm-switcher";
/// Menu item ids for devices are this prefix plus the endpoint id.
const DEVICE_ITEM: &str = "device|";

const OPEN_ITEM: &str = "open";
const SETTINGS_ITEM: &str = "settings";
const QUIT_ITEM: &str = "quit";
const UPDATE_ITEM: &str = "update";

/// BVM's own tray menu: the starred outputs sit between Open and Settings.
fn main_menu(overlay: &Overlay) -> Menu {
    let shared = &overlay.shared;
    let favorites = shared.config.lock().unwrap().favorite_devices.clone();
    let devices = shared.snapshot.lock().unwrap().devices.clone();
    let menu = Menu::new();
    let _ = menu.append(&MenuItem::with_id(OPEN_ITEM, "Open", true, None));
    let _ = menu.append(&PredefinedMenuItem::separator());
    let mut starred = devices.iter().filter(|d| !d.input && d.enabled && favorites.contains(&d.id)).peekable();
    if starred.peek().is_none() {
        let _ = menu.append(&MenuItem::new("Star outputs to list them here", false, None));
    }
    for d in starred {
        let item = CheckMenuItem::with_id(format!("{DEVICE_ITEM}{}", d.id), &d.name, true, d.default, None);
        let _ = menu.append(&item);
    }
    let _ = menu.append(&PredefinedMenuItem::separator());
    if let Some(r) = overlay.updates.available() {
        let label = format!("Update to version {}", r.version);
        let _ = menu.append(&MenuItem::with_id(UPDATE_ITEM, label, true, None));
    }
    let _ = menu.append(&MenuItem::with_id(SETTINGS_ITEM, "Settings", true, None));
    let _ = menu.append(&MenuItem::with_id(QUIT_ITEM, "Quit", true, None));
    menu
}

/// Shows or removes the device-switcher tray icon.
fn set_switcher(overlay: &Overlay, on: bool) {
    SWITCHER.with(|t| {
        let mut t = t.borrow_mut();
        if !on {
            t.take();
            return;
        }
        if t.is_some() {
            return;
        }
        let size = win::small_icon_size() as u32;
        let built = Icon::from_resource(3, Some((size, size))).map_err(|e| e.to_string()).and_then(|icon| {
            TrayIconBuilder::new()
                .with_id(SWITCHER_TRAY)
                .with_icon(icon)
                .with_tooltip(switcher_tooltip(&overlay.shared))
                .with_menu(Box::new(device_menu(&overlay.shared)))
                .with_menu_on_left_click(false)
                .build()
                .map_err(|e| e.to_string())
        });
        match built {
            Ok(tray) => *t = Some(tray),
            Err(e) => crate::log(&format!("device switcher tray icon: {e}")),
        }
    });
}

fn switcher_tooltip(shared: &Shared) -> String {
    let snap = shared.snapshot.lock().unwrap();
    match snap.devices.iter().find(|d| d.default && !d.input) {
        Some(d) => format!("{}: {}", crate::TITLE, d.name),
        None => format!("{} device switcher", crate::TITLE),
    }
}

/// The outputs, the default ticked; clicking one makes it the default.
fn device_menu(shared: &Shared) -> Menu {
    let menu = Menu::new();
    let devices = shared.snapshot.lock().unwrap().devices.clone();
    for d in devices.iter().filter(|d| !d.input && d.enabled) {
        let item = CheckMenuItem::with_id(format!("{DEVICE_ITEM}{}", d.id), &d.name, true, d.default, None);
        let _ = menu.append(&item);
    }
    menu
}

fn refresh_switcher(shared: &Shared) {
    SWITCHER.with(|t| {
        if let Some(tray) = t.borrow().as_ref() {
            tray.set_menu(Some(Box::new(device_menu(shared))));
            let _ = tray.set_tooltip(Some(switcher_tooltip(shared)));
        }
    });
}

/// Left-click on the switcher icon: the next output of those chosen in Settings.
fn cycle_output(overlay: &Overlay) {
    let chosen = overlay.shared.config.lock().unwrap().switch_list().to_vec();
    let devices = overlay.shared.snapshot.lock().unwrap().devices.clone();
    if let Some(next) = devices::next_device(&devices, false, &chosen) {
        let name = devices.iter().find(|d| d.id == next).map(|d| d.name.clone()).unwrap_or_default();
        let _ = overlay.tx.send(Cmd::SetDefault(next));
        SWITCHER.with(|t| {
            if let Some(tray) = t.borrow().as_ref() {
                let _ = tray.set_tooltip(Some(format!("{}: {name}", crate::TITLE)));
            }
        });
    }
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

/// Eye after an app's name. Always takes its space, so the name doesn't jump; drawn while the
/// row is hovered (or the button has keyboard focus).
fn hide_button(ui: &mut egui::Ui, row_hovered: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(20.0, 14.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Hide"));
    if row_hovered || resp.has_focus() {
        let color = if resp.hovered() { strong() } else { text_dim() };
        let (p, c) = (ui.painter(), rect.center());
        let lid = |up: f32| -> Vec<Pos2> {
            (-6..=6).map(|i| i as f32 / 6.0).map(|t| Pos2::new(c.x + 7.5 * t, c.y + up * 4.5 * (1.0 - t * t))).collect()
        };
        p.add(egui::Shape::line(lid(-1.0), Stroke::new(1.3, color)));
        p.add(egui::Shape::line(lid(1.0), Stroke::new(1.3, color)));
        p.circle_filled(c, 2.0, color);
    }
    resp.on_hover_text("Hide").on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// A small clickable label: accent coloured, on a soft pill with a hand cursor while hovered.
fn text_link(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(text.into(), egui::FontId::proportional(12.0), accent());
    let (rect, resp) = ui.allocate_exact_size(galley.size() + Vec2::new(14.0, 4.0), Sense::click());
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(rect, round(8), accent().gamma_multiply(0.22));
    }
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, accent());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Star after an output's name. Filled while starred; otherwise an outline drawn when the row is
/// hovered or the button has keyboard focus. Always takes its space, so the name doesn't jump.
fn star_button(ui: &mut egui::Ui, favorite: bool, row_hovered: bool) -> bool {
    let tip = if favorite { "Starred for the switcher tray icon" } else { "Star" };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(20.0, 14.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    if favorite {
        paint_star(ui.painter(), rect.center(), accent(), true);
    } else if row_hovered || resp.has_focus() {
        paint_star(ui.painter(), rect.center(), if resp.hovered() { strong() } else { text_dim() }, false);
    }
    resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// The right-click menu of a device row.
fn device_menu_items(ui: &mut egui::Ui, d: &DeviceRow, actions: &mut Vec<Cmd>) {
    let (label, on) = if d.enabled { ("Disable device", false) } else { ("Enable device", true) };
    if ui.button(label).clicked() {
        actions.push(Cmd::SetEnabled(d.id.clone(), on));
    }
}

/// A section title that folds its list. A chevron appears next to it on hover, and stays while folded.
fn section_header(ui: &mut egui::Ui, title: &str, openness: f32, collapsed: bool) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(title.into(), egui::FontId::proportional(12.0), text_dim());
    let (rect, resp) = ui.allocate_exact_size(galley.size() + Vec2::new(18.0, 4.0), Sense::click());
    let lit = resp.hovered() || resp.has_focus();
    let color = if lit { text() } else { text_dim() };
    let text_at = Pos2::new(rect.left(), rect.center().y - galley.size().y / 2.0);
    ui.painter().galley_with_override_text_color(text_at, galley.clone(), color);
    if lit || collapsed {
        // Points right when folded, turns down as the list opens.
        let center = Pos2::new(rect.left() + galley.size().x + 10.0, rect.center().y + 0.5);
        let turn = egui::emath::Rot2::from_angle(openness * std::f32::consts::FRAC_PI_2);
        let points = [Vec2::new(-2.0, -3.5), Vec2::new(2.0, 0.0), Vec2::new(-2.0, 3.5)];
        ui.painter().add(egui::Shape::line(points.map(|p| center + turn * p).to_vec(), Stroke::new(1.4, color)));
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Red "Disable" text centred over a device's icons, on a soft red pill while hovered.
fn disable_link(ui: &mut egui::Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(DEVICE_ICONS, 16.0), Sense::click());
    let galley = ui.painter().layout_no_wrap("Disable".into(), egui::FontId::proportional(11.5), danger());
    if resp.hovered() || resp.has_focus() {
        let pill = Rect::from_center_size(rect.center(), galley.size() + Vec2::new(16.0, 3.0));
        ui.painter().rect_filled(pill, round(8), danger().gamma_multiply(0.22));
    }
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, danger());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Disable"));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The header's close button: a large × raised a little so it lines up with the gear.
fn close_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let v = ui.style().interact(&resp);
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(rect, v.corner_radius, v.weak_bg_fill);
    }
    let color = if resp.hovered() { strong() } else { text_dim() };
    let at = rect.center() - Vec2::new(0.0, 2.0);
    ui.painter().text(at, egui::Align2::CENTER_CENTER, "×", egui::FontId::proportional(23.0), color);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Close"));
    resp
}

/// Borderless header button (settings, done, close) that gets a soft background on hover.
fn header_button(text: &str, size: f32) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).size(size).color(text_dim())).frame_when_inactive(false).min_size(Vec2::splat(28.0))
}

fn style(ctx: &egui::Context) {
    ctx.set_visuals(if theme::light() { egui::Visuals::light() } else { egui::Visuals::dark() });
    ctx.all_styles_mut(|s| {
        s.visuals.panel_fill = bg();
        s.visuals.selection.bg_fill = accent();
        // Every clickable thing brightens a little and shows the hand cursor on hover.
        s.visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
        let w = &mut s.visuals.widgets;
        if theme::light() {
            // Light surfaces are close to the background, so they get an outline.
            w.inactive.bg_stroke = Stroke::new(1.0, Color32::from_gray(190));
        }
        w.inactive.bg_fill = shade(52);
        w.inactive.weak_bg_fill = shade(44);
        w.hovered.bg_fill = shade(66);
        w.hovered.weak_bg_fill = shade(62);
        w.hovered.bg_stroke = Stroke::new(1.0, shade(84));
        w.hovered.fg_stroke.color = strong();
        w.active.weak_bg_fill = shade(72);
        w.active.bg_fill = shade(72);
        theme::restyle_visuals(&mut s.visuals);
        s.spacing.item_spacing = Vec2::new(8.0, 4.0);
        s.spacing.button_padding = Vec2::new(10.0, 4.0);
    });
}

/// The tray icon: the BVM logo embedded in the exe, or the speaker Windows uses for its own volume icon.
fn tray_icon(classic: bool) -> Option<Icon> {
    let size = win::small_icon_size();
    let classic = classic.then(|| win::classic_volume_icon(size)).flatten().map(|h| Icon::from_handle(h.0 as isize));
    classic.or_else(|| Icon::from_resource(2, Some((size as u32, size as u32))).ok())
}

fn set_tray_icon(classic: bool) {
    TRAY.with(|t| {
        if let Some(tray) = t.borrow().as_ref()
            && let Err(e) = tray.set_icon(tray_icon(classic))
        {
            crate::log(&format!("changing tray icon: {e}"));
        }
    });
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_shortcuts_parse() {
        let cfg = config::Config::default();
        for spec in std::iter::once(&cfg.hotkey).chain(cfg.shortcuts.iter().map(|s| &s.keys)) {
            assert!(spec.parse::<HotKey>().is_ok(), "{spec}");
        }
    }

    #[test]
    fn recorded_shortcuts_parse() {
        for spec in ["ctrl+alt+V", "F9", "ctrl+shift+Space", "alt+Down", "ctrl+PageUp"] {
            assert!(spec.parse::<HotKey>().is_ok(), "{spec}");
        }
        assert_eq!(pretty("ctrl+alt+V"), "Ctrl + Alt + V");
    }

    #[test]
    fn exe_names_are_checked() {
        assert_eq!(valid_exe(" Game.EXE "), Some("game.exe".into()));
        assert_eq!(valid_exe(".exe"), None);
        assert_eq!(valid_exe("game"), None);
        assert_eq!(valid_exe(r"C:\games\game.exe"), None);
    }
}
