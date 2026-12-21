//! What the extra global shortcuts do: turns an action into audio commands, based on the latest snapshot.

use crate::audio::{Cmd, Snapshot};
use crate::config::{Action, Config, PROFILES};
use crate::devices;

/// How much one press of a volume shortcut changes the volume.
const STEP: f32 = 0.05;

/// The commands for one press. `front` is the exe of the app in front, for the "app in front" actions.
pub fn resolve(action: &Action, snap: &Snapshot, cfg: &Config, front: Option<&str>) -> Vec<Cmd> {
    let app = |key: &str| snap.apps.iter().find(|a| a.key == key);
    let front = front.and_then(app);
    let mic = snap.devices.iter().find(|d| d.input && d.default);
    let step_master = |by: f32| snap.master.map(|(v, _)| Cmd::MasterVolume((v + by).clamp(0.0, 1.0)));
    let step_front = |by: f32| front.map(|a| Cmd::Volume(a.key.clone(), (a.volume + by).clamp(0.0, 1.0)));
    match action {
        Action::MuteAll => snap.master.map(|(_, m)| Cmd::MasterMute(!m)).into_iter().collect(),
        Action::MasterUp => step_master(STEP).into_iter().collect(),
        Action::MasterDown => step_master(-STEP).into_iter().collect(),
        Action::FrontMute => front.map(|a| Cmd::Mute(a.key.clone(), !a.muted)).into_iter().collect(),
        Action::FrontUp => step_front(STEP).into_iter().collect(),
        Action::FrontDown => step_front(-STEP).into_iter().collect(),
        Action::MuteApps(keys) => {
            let chosen: Vec<_> = keys.iter().filter_map(|k| app(k)).collect();
            // Mute them all unless every one already is; the next press unmutes them all.
            let mute = chosen.iter().any(|a| !a.muted);
            chosen.iter().map(|a| Cmd::Mute(a.key.clone(), mute)).collect()
        }
        Action::MuteMic => mic.map(|d| Cmd::DeviceMute(d.id.clone(), !d.muted)).into_iter().collect(),
        Action::NextMic => devices::next_device(&snap.devices, true, &[]).map(Cmd::SetDefault).into_iter().collect(),
        Action::NextOutput => {
            devices::next_device(&snap.devices, false, cfg.switch_list()).map(Cmd::SetDefault).into_iter().collect()
        }
        Action::Output(id) | Action::Mic(id) => snap
            .devices
            .iter()
            .find(|d| &d.id == id && d.enabled && !d.default)
            .map(|d| Cmd::SetDefault(d.id.clone()))
            .into_iter()
            .collect(),
        // Opens the panel rather than changing audio; the hotkey handler does it.
        Action::OpenDevices => Vec::new(),
        Action::NextProfile => vec![Cmd::Profile((snap.profile + 1) % PROFILES)],
        Action::Profile(p) => vec![Cmd::Profile(*p)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::AppRow;

    fn snap() -> Snapshot {
        let app = |key: &str, muted| AppRow { key: key.into(), name: key.into(), volume: 0.98, muted };
        Snapshot { apps: vec![app("a.exe", true), app("b.exe", false)], profile: PROFILES - 1, ..Default::default() }
    }

    #[test]
    fn chosen_apps_mute_together() {
        let keys = Action::MuteApps(vec!["a.exe".into(), "b.exe".into(), "closed.exe".into()]);
        let cmds = resolve(&keys, &snap(), &Config::default(), None);
        assert_eq!(cmds.len(), 2);
        assert!(cmds.iter().all(|c| matches!(c, Cmd::Mute(_, true))));
    }

    #[test]
    fn front_volume_stops_at_full_and_profiles_wrap() {
        let cfg = Config::default();
        let up = resolve(&Action::FrontUp, &snap(), &cfg, Some("b.exe"));
        assert!(matches!(up.as_slice(), [Cmd::Volume(k, v)] if k == "b.exe" && *v == 1.0));
        assert!(resolve(&Action::FrontUp, &snap(), &cfg, Some("other.exe")).is_empty());
        assert!(matches!(resolve(&Action::NextProfile, &snap(), &cfg, None).as_slice(), [Cmd::Profile(0)]));
    }
}
