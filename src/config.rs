//! Settings, profiles and saved per-app volumes, stored as JSON in %APPDATA%\BVM.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const PROFILES: usize = 5;
pub const PROFILE_NAMES: [&str; PROFILES] = ["A", "B", "C", "D", "E"];

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub enum Position {
    Center,
    BottomRight,
    /// Wherever the user last dragged it (`last_pos`).
    Remembered,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub enum SwitchMode {
    Favorites,
    All,
    Custom,
}

/// Something a global shortcut can do, besides opening the panel.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub enum Action {
    /// Open the panel on the Devices tab.
    OpenDevices,
    MuteAll,
    MasterUp,
    MasterDown,
    /// The app in front.
    FrontMute,
    FrontUp,
    FrontDown,
    /// Chosen apps (by exe name), muted and unmuted together.
    MuteApps(Vec<String>),
    MuteMic,
    NextMic,
    /// A microphone, by endpoint id.
    Mic(String),
    NextOutput,
    /// An output, by endpoint id.
    Output(String),
    NextProfile,
    Profile(usize),
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Shortcut {
    /// global-hotkey syntax; empty while no key is set.
    pub keys: String,
    pub action: Action,
}

/// The panel's colors. Windows is Light or Dark, whichever mode the system is in.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
pub enum Theme {
    #[default]
    Dark,
    Light,
    Windows,
    Red,
    Blue,
    Green,
    Pink,
    Purple,
    Black,
    Carbon,
    Aero,
    Retro,
}

impl Theme {
    pub const ALL: [Theme; 12] = [
        Theme::Windows,
        Theme::Dark,
        Theme::Light,
        Theme::Red,
        Theme::Blue,
        Theme::Green,
        Theme::Pink,
        Theme::Purple,
        Theme::Black,
        Theme::Carbon,
        Theme::Aero,
        Theme::Retro,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Theme::Dark => "Dark",
            Theme::Light => "Light",
            Theme::Windows => "Windows",
            Theme::Red => "Red",
            Theme::Blue => "Blue",
            Theme::Green => "Green",
            Theme::Pink => "Pink",
            Theme::Purple => "Purple",
            Theme::Black => "True black",
            Theme::Carbon => "Carbon",
            Theme::Aero => "Frutiger Aero",
            Theme::Retro => "Retro",
        }
    }
}

/// How much room each app takes on the Volume tab.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
pub enum VolumeLayout {
    #[default]
    Standard,
    /// "Compact" in Settings: one line per app, without names.
    OneLine,
}

/// A value this version doesn't have must not make the whole file, saved volumes included, invalid.
fn known_or_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let name = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(name).unwrap_or_default())
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct AppVolume {
    /// 0.0..=1.0, the scale Windows uses.
    pub volume: f32,
    pub muted: bool,
}

/// Keyed by lowercase executable name ("chrome.exe"), or "#system" for system sounds.
pub type Volumes = BTreeMap<String, AppVolume>;

/// While `exe` is running, profile `profile` is active.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Rule {
    pub exe: String,
    pub profile: usize,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Config {
    /// global-hotkey syntax, e.g. "ctrl+alt+V" or "F9".
    pub hotkey: String,
    pub position: Position,
    /// Top-left corner in screen pixels, for Position::Remembered.
    pub last_pos: Option<[i32; 2]>,
    /// Put the mouse in the middle of the panel when a shortcut opens it (handy in games that hide the cursor).
    pub move_cursor: bool,
    /// The same when it opens from the tray icon or its menu.
    pub move_cursor_tray: bool,
    pub hide_profiles: bool,
    #[serde(deserialize_with = "known_or_default")]
    pub volume_layout: VolumeLayout,
    /// Height of the lists in points, once the user dragged the panel's bottom edge.
    pub volume_height: Option<f32>,
    pub devices_height: Option<f32>,
    /// Show the Windows speaker icon in the tray instead of the BVM logo.
    pub classic_tray_icon: bool,
    /// The X button and Alt+F4 hide the panel to the tray; off means they quit BVM.
    pub close_to_tray: bool,
    /// Endpoint ids of starred devices; the switcher tray icon cycles through these outputs.
    pub favorite_devices: Vec<String>,
    /// Show a second tray icon that switches the output device.
    pub switcher_tray: bool,
    /// Which outputs a left-click on that icon cycles through.
    pub switch_mode: SwitchMode,
    /// Endpoint ids picked for SwitchMode::Custom.
    pub switch_custom: Vec<String>,
    /// Device cogwheels open the classic Sound control panel instead of the Settings app.
    pub legacy_sound_settings: bool,
    /// The Devices tab also lists devices disabled in Windows.
    pub show_disabled: bool,
    /// Apps (by exe name) left out of the Volume list. Their volume is still restored.
    pub hidden_apps: Vec<String>,
    /// The Volume tab also lists the hidden apps.
    pub show_hidden: bool,
    /// Order the user dragged the apps into (by exe name). Apps not in it follow alphabetically.
    pub app_order: Vec<String>,
    /// The extra global shortcuts from "More shortcuts".
    pub shortcuts: Vec<Shortcut>,
    /// The Output and Input sections of the Devices tab that are folded shut.
    pub collapsed_outputs: bool,
    pub collapsed_inputs: bool,
    /// Ask GitHub once a day whether there is a newer release.
    pub check_updates: bool,
    #[serde(deserialize_with = "known_or_default")]
    pub theme: Theme,
    /// How see-through the panel's background is, in percent; Settings shows the opposite, "Opacity".
    /// Text, icons and controls stay solid.
    #[serde(deserialize_with = "known_or_default")]
    pub transparency: u8,
    /// Blur what shows through the background.
    pub blur: bool,
    /// In percent.
    #[serde(deserialize_with = "known_or_default")]
    pub blur_strength: u8,
    /// The panel stays above other windows, and closes when you click elsewhere.
    pub always_on_top: bool,
    /// Index into `profiles` of the active profile.
    pub profile: usize,
    pub profiles: Vec<Volumes>,
    pub rules: Vec<Rule>,
    /// The profile to go back to once no rule's app is running. Saved so a reboot mid-game still returns.
    pub rule_return: Option<usize>,
    /// Pre-profile files kept one flat list; read once into profile A.
    #[serde(skip_serializing)]
    apps: Volumes,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: "ctrl+F12".into(),
            position: Position::BottomRight,
            last_pos: None,
            move_cursor: true,
            move_cursor_tray: false,
            hide_profiles: false,
            volume_layout: VolumeLayout::Standard,
            volume_height: None,
            devices_height: None,
            classic_tray_icon: false,
            close_to_tray: true,
            favorite_devices: Vec::new(),
            switcher_tray: false,
            switch_mode: SwitchMode::Favorites,
            switch_custom: Vec::new(),
            legacy_sound_settings: false,
            show_disabled: false,
            hidden_apps: Vec::new(),
            show_hidden: false,
            app_order: Vec::new(),
            // A few that rarely clash with anything; the rest stay unset.
            shortcuts: vec![
                Shortcut { keys: "ctrl+F11".into(), action: Action::FrontMute },
                Shortcut { keys: "ctrl+F10".into(), action: Action::MuteMic },
            ],
            always_on_top: true,
            check_updates: true,
            theme: Theme::Dark,
            transparency: 0,
            blur: false,
            blur_strength: 50,
            collapsed_outputs: false,
            collapsed_inputs: false,
            profile: 0,
            profiles: vec![Volumes::new(); PROFILES],
            rules: Vec::new(),
            rule_return: None,
            apps: Volumes::new(),
        }
    }
}

impl Config {
    /// The active profile's volumes.
    pub fn volumes(&self) -> &Volumes {
        &self.profiles[self.profile]
    }

    pub fn volumes_mut(&mut self) -> &mut Volumes {
        &mut self.profiles[self.profile]
    }

    /// This config with everything on the Settings screen as a fresh install has it. Shortcuts,
    /// app links, volumes and what the user arranged on the other screens stay.
    pub fn with_default_settings(&self) -> Self {
        let d = Self::default();
        Self {
            position: d.position,
            always_on_top: d.always_on_top,
            move_cursor: d.move_cursor,
            move_cursor_tray: d.move_cursor_tray,
            hide_profiles: d.hide_profiles,
            volume_layout: d.volume_layout,
            switcher_tray: d.switcher_tray,
            switch_mode: d.switch_mode,
            switch_custom: d.switch_custom,
            close_to_tray: d.close_to_tray,
            classic_tray_icon: d.classic_tray_icon,
            legacy_sound_settings: d.legacy_sound_settings,
            theme: d.theme,
            transparency: d.transparency,
            blur: d.blur,
            blur_strength: d.blur_strength,
            check_updates: d.check_updates,
            ..self.clone()
        }
    }

    /// The background's opacity, 0.0..=1.0.
    pub fn opacity(&self) -> f32 {
        1.0 - f32::from(self.transparency) / 100.0
    }

    /// How strongly to blur what shows through, 0.0..=1.0; None while there is nothing to blur.
    pub fn blur(&self) -> Option<f32> {
        (self.blur && self.transparency > 0).then(|| f32::from(self.blur_strength) / 100.0)
    }

    /// The outputs a switch cycles through; empty means all of them.
    pub fn switch_list(&self) -> &[String] {
        match self.switch_mode {
            SwitchMode::Favorites => &self.favorite_devices,
            SwitchMode::All => &[],
            SwitchMode::Custom => &self.switch_custom,
        }
    }

    /// Repairs anything a hand-edited or older file could get wrong.
    fn normalize(&mut self) {
        self.profiles.resize(PROFILES, Volumes::new());
        if self.profiles[0].is_empty() {
            self.profiles[0] = std::mem::take(&mut self.apps);
        }
        self.profile = self.profile.min(PROFILES - 1);
        self.transparency = self.transparency.min(100);
        self.blur_strength = self.blur_strength.min(100);
        self.rule_return = self.rule_return.filter(|&p| p < PROFILES);
        self.rules.retain(|r| r.profile < PROFILES && !r.exe.is_empty());
        for r in &mut self.rules {
            r.exe = r.exe.trim().to_lowercase();
        }
    }
}

/// Moves `key` in front of `before`, or to the end. `current` is every app on screen, in display order;
/// apps not running right now keep their place in `order`.
pub fn reorder(order: &mut Vec<String>, current: &[String], key: &str, before: Option<&str>) {
    for k in current {
        if !order.contains(k) {
            order.push(k.clone());
        }
    }
    order.retain(|k| k != key);
    let at = before.and_then(|b| order.iter().position(|k| k == b)).unwrap_or(order.len());
    order.insert(at, key.to_string());
}

pub fn dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("BVM")
}

/// BVM used to be called SAM: carry its settings and saved volumes over once. The old folder is left alone.
pub fn migrate_from_sam() {
    let new = path();
    let Some(base) = dir().parent().map(|p| p.join("SAM").join("config.json")) else { return };
    if new.exists() || !base.exists() {
        return;
    }
    let _ = std::fs::create_dir_all(dir());
    match std::fs::copy(&base, &new) {
        Ok(_) => crate::log("copied settings from SAM"),
        Err(e) => crate::log(&format!("copying SAM settings: {e}")),
    }
}

fn path() -> PathBuf {
    dir().join("config.json")
}

pub fn load() -> Config {
    let path = path();
    let mut config = match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(c) => c,
            Err(e) => {
                // Keep the broken file so saved volumes are not silently lost.
                let bad = path.with_extension("json.bad");
                crate::log(&format!("config is invalid ({e}); moved to {}", bad.display()));
                let _ = std::fs::rename(&path, bad);
                Config::default()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
        Err(e) => {
            crate::log(&format!("reading {}: {e}", path.display()));
            Config::default()
        }
    };
    config.normalize();
    config
}

pub fn save(config: &Config) {
    let path = path();
    let result = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(dir())?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(config).expect("config serializes"))?;
        // Write-then-rename so a crash or power loss mid-save never leaves a half-written file.
        std::fs::rename(&tmp, &path)
    })();
    if let Err(e) = result {
        crate::log(&format!("saving {}: {e}", path.display()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> Config {
        let mut c: Config = serde_json::from_str(json).unwrap();
        c.normalize();
        c
    }

    #[test]
    fn reorder_keeps_absent_apps_in_place() {
        let list = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        let mut order = list("a gone b");
        reorder(&mut order, &list("a b c"), "c", Some("a"));
        assert_eq!(order, list("c a gone b"));
        reorder(&mut order, &list("c a b"), "c", None);
        assert_eq!(order, list("a gone b c"));
    }

    #[test]
    fn round_trips() {
        let mut c = Config { profile: 2, ..Default::default() };
        c.volumes_mut().insert("spotify.exe".into(), AppVolume { volume: 0.3, muted: true });
        c.rules.push(Rule { exe: "game.exe".into(), profile: 1 });
        assert_eq!(parse(&serde_json::to_string(&c).unwrap()), c);
    }

    #[test]
    fn old_flat_file_becomes_profile_a() {
        let c = parse(r#"{"position":"Center","apps":{"spotify.exe":{"volume":0.4,"muted":false}}}"#);
        assert_eq!(c.position, Position::Center);
        assert_eq!(c.profiles.len(), PROFILES);
        assert_eq!(c.profiles[0]["spotify.exe"].volume, 0.4);
        assert_eq!(c.hotkey, Config::default().hotkey);
    }

    #[test]
    fn default_settings_keep_the_users_own_things() {
        let mut c = Config { theme: Theme::Retro, close_to_tray: false, hotkey: "F9".into(), ..Default::default() };
        c.rules.push(Rule { exe: "game.exe".into(), profile: 1 });
        let reset = c.with_default_settings();
        assert_eq!((reset.theme, reset.close_to_tray), (Theme::Dark, true));
        assert_eq!((&reset.hotkey, &reset.rules), (&c.hotkey, &c.rules));
    }

    #[test]
    fn unknown_layout_keeps_the_rest() {
        let c = parse(r#"{"volume_layout":"Compact","hotkey":"F9"}"#);
        assert_eq!((c.volume_layout, c.hotkey.as_str()), (VolumeLayout::Standard, "F9"));
        assert_eq!(parse(r#"{"volume_layout":"OneLine"}"#).volume_layout, VolumeLayout::OneLine);
    }

    #[test]
    fn unknown_theme_keeps_the_rest() {
        let c = parse(r#"{"theme":"Gray","hotkey":"F9"}"#);
        assert_eq!((c.theme, c.hotkey.as_str()), (Theme::Dark, "F9"));
        assert_eq!(parse(r#"{"theme":"Retro"}"#).theme, Theme::Retro);
    }

    #[test]
    fn a_solid_background_is_not_blurred() {
        assert_eq!(parse(r#"{"blur":true}"#).blur(), None);
        assert_eq!(parse(r#"{"blur":true,"transparency":40,"blur_strength":80}"#).blur(), Some(0.8));
        assert_eq!(parse(r#"{"transparency":40}"#).blur(), None);
    }

    #[test]
    fn bad_values_are_clamped() {
        assert_eq!(parse(r#"{"transparency":140}"#).opacity(), 0.0);
        assert_eq!(parse(r#"{"transparency":-5}"#).opacity(), 1.0);
        let c = parse(r#"{"profile":9,"rule_return":7,"rules":[{"exe":" Game.EXE ","profile":1},{"exe":"x.exe","profile":8}]}"#);
        assert_eq!(c.profile, PROFILES - 1);
        assert_eq!(c.rule_return, None);
        assert_eq!(c.rules, vec![Rule { exe: "game.exe".into(), profile: 1 }]);
    }
}
