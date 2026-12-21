//! Settings and saved per-app volumes, stored as JSON in %APPDATA%\Earshot.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub enum Position {
    Center,
    BottomRight,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct AppVolume {
    /// 0.0..=1.0, the scale Windows uses.
    pub volume: f32,
    pub muted: bool,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Config {
    /// global-hotkey syntax, e.g. "ctrl+alt+V" or "F9".
    pub hotkey: String,
    pub position: Position,
    /// Put the mouse on the panel when it opens (handy in games that hide the cursor).
    pub move_cursor: bool,
    /// Keyed by lowercase executable name ("chrome.exe"), or "#system" for system sounds.
    pub apps: BTreeMap<String, AppVolume>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: "ctrl+alt+V".into(),
            position: Position::BottomRight,
            move_cursor: true,
            apps: BTreeMap::new(),
        }
    }
}

pub fn dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Earshot")
}

fn path() -> PathBuf {
    dir().join("config.json")
}

pub fn load() -> Config {
    let path = path();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Config::default(),
        Err(e) => {
            crate::log(&format!("reading {}: {e}", path.display()));
            return Config::default();
        }
    };
    match serde_json::from_str(&text) {
        Ok(c) => c,
        Err(e) => {
            // Keep the broken file so saved volumes are not silently lost.
            let bad = path.with_extension("json.bad");
            crate::log(&format!("config is invalid ({e}); moved to {}", bad.display()));
            let _ = std::fs::rename(&path, bad);
            Config::default()
        }
    }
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

    #[test]
    fn round_trips_and_fills_missing_fields() {
        let mut c = Config::default();
        c.apps.insert("spotify.exe".into(), AppVolume { volume: 0.3, muted: true });
        let back: Config = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);

        let partial: Config = serde_json::from_str(r#"{"position":"Center"}"#).unwrap();
        assert_eq!(partial.position, Position::Center);
        assert_eq!(partial.hotkey, Config::default().hotkey);
    }
}
