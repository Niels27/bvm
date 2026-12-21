//! Background thread that owns all Core Audio objects: lists app audio sessions,
//! applies the user's changes, and restores saved volumes whenever a session appears.

use crate::config::{AppVolume, Config};
use crate::win::{self, IconRgba};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::core::{GUID, Interface};

/// How long after a session first appears we keep forcing the saved volume onto it.
/// Many apps (games especially) reset their own volume while starting up.
const RESTORE_WINDOW: Duration = Duration::from_secs(8);
const SYSTEM_KEY: &str = "#system";

#[derive(Clone, PartialEq, Debug)]
pub struct AppRow {
    pub key: String,
    pub name: String,
    pub volume: f32,
    pub muted: bool,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Snapshot {
    /// Default output device: (volume, muted).
    pub master: Option<(f32, bool)>,
    pub apps: Vec<AppRow>,
}

pub enum Cmd {
    Volume(String, f32),
    Mute(String, bool),
    MasterVolume(f32),
    MasterMute(bool),
    /// Wake the thread so the list is fresh when the panel opens.
    Refresh,
}

pub struct Shared {
    pub config: Mutex<Config>,
    pub snapshot: Mutex<Snapshot>,
    pub icons: Mutex<HashMap<String, Arc<IconRgba>>>,
    pub visible: AtomicBool,
    pub ctx: OnceLock<eframe::egui::Context>,
}

struct Live {
    key: String,
    volume: ISimpleAudioVolume,
}

struct Seen {
    id: String,
    key: String,
    vol: f32,
    muted: bool,
    restoring: bool,
    control: ISimpleAudioVolume,
}

pub fn spawn(shared: Arc<Shared>, rx: Receiver<Cmd>) {
    std::thread::Builder::new()
        .name("audio".into())
        .spawn(move || {
            if let Err(e) = run(&shared, &rx) {
                crate::log(&format!("audio thread stopped: {e}"));
            }
        })
        .expect("spawn audio thread");
}

fn run(shared: &Shared, rx: &Receiver<Cmd>) -> windows::core::Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };

    let mut live: Vec<Live> = Vec::new();
    let mut first_seen: HashMap<String, Instant> = HashMap::new();
    let mut names: HashMap<String, String> = HashMap::new();
    let mut master: Option<IAudioEndpointVolume> = None;
    let mut dirty = false;
    let mut last_save = Instant::now();

    loop {
        let wait = if shared.visible.load(Ordering::Relaxed) { 250 } else { 1000 };
        let mut next = rx.recv_timeout(Duration::from_millis(wait));
        loop {
            match next {
                Ok(cmd) => dirty |= apply(shared, &live, master.as_ref(), cmd),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            next = rx.try_recv().map_err(|e| match e {
                std::sync::mpsc::TryRecvError::Empty => RecvTimeoutError::Timeout,
                std::sync::mpsc::TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
            });
        }

        master = default_endpoint_volume(&enumerator);
        let seen = scan(&enumerator, &mut first_seen, &mut names, shared);
        dirty |= reconcile_all(shared, &seen);
        live = seen.into_iter().map(|s| Live { key: s.key, volume: s.control }).collect();

        let snap = snapshot(shared, &names, &live, master.as_ref());
        let changed = {
            let mut cur = shared.snapshot.lock().unwrap();
            let changed = *cur != snap;
            *cur = snap;
            changed
        };
        if changed && shared.visible.load(Ordering::Relaxed)
            && let Some(ctx) = shared.ctx.get() {
                ctx.request_repaint();
            }

        // Debounced so dragging a slider does not rewrite the file 60 times a second.
        if dirty && last_save.elapsed() >= Duration::from_secs(1) {
            crate::config::save(&shared.config.lock().unwrap());
            dirty = false;
            last_save = Instant::now();
        }
    }
}

/// Applies a user command. Returns true when the saved config changed.
fn apply(shared: &Shared, live: &[Live], master: Option<&IAudioEndpointVolume>, cmd: Cmd) -> bool {
    let ctx = std::ptr::null::<GUID>();
    match cmd {
        Cmd::Volume(key, v) => {
            let v = v.clamp(0.0, 1.0);
            for s in live.iter().filter(|s| s.key == key) {
                log_err("SetMasterVolume", unsafe { s.volume.SetMasterVolume(v, ctx) });
            }
            update_saved(shared, &key, |a| a.volume = v)
        }
        Cmd::Mute(key, m) => {
            for s in live.iter().filter(|s| s.key == key) {
                log_err("SetMute", unsafe { s.volume.SetMute(m, ctx) });
            }
            update_saved(shared, &key, |a| a.muted = m)
        }
        Cmd::MasterVolume(v) => {
            if let Some(m) = master {
                log_err("SetMasterVolumeLevelScalar", unsafe { m.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), ctx) });
            }
            false
        }
        Cmd::MasterMute(mute) => {
            if let Some(m) = master {
                log_err("endpoint SetMute", unsafe { m.SetMute(mute, ctx) });
            }
            false
        }
        Cmd::Refresh => false,
    }
}

fn update_saved(shared: &Shared, key: &str, f: impl FnOnce(&mut AppVolume)) -> bool {
    let mut cfg = shared.config.lock().unwrap();
    let entry = cfg.apps.entry(key.to_string()).or_insert(AppVolume { volume: 1.0, muted: false });
    f(entry);
    true
}

fn default_endpoint_volume(e: &IMMDeviceEnumerator) -> Option<IAudioEndpointVolume> {
    unsafe {
        let dev = e.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
        dev.Activate(CLSCTX_ALL, None).ok()
    }
}

/// Every live session on every active output device.
// shortcut: re-enumerates devices every tick (a few ms); switch to IMMNotificationClient if it ever shows up in a profile.
fn scan(
    e: &IMMDeviceEnumerator,
    first_seen: &mut HashMap<String, Instant>,
    names: &mut HashMap<String, String>,
    shared: &Shared,
) -> Vec<Seen> {
    let mut out = Vec::new();
    let now = Instant::now();
    let Ok(devices) = (unsafe { e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }) else { return out };
    let count = unsafe { devices.GetCount() }.unwrap_or(0);
    for d in 0..count {
        let Ok(dev) = (unsafe { devices.Item(d) }) else { continue };
        let Ok(mgr) = (unsafe { dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) }) else { continue };
        let Ok(sessions) = (unsafe { mgr.GetSessionEnumerator() }) else { continue };
        let n = unsafe { sessions.GetCount() }.unwrap_or(0);
        for i in 0..n {
            let Ok(s) = (unsafe { sessions.GetSession(i) }) else { continue };
            if let Some(seen) = read_session(&s, now, first_seen, names, shared) {
                out.push(seen);
            }
        }
    }
    first_seen.retain(|id, _| out.iter().any(|s| &s.id == id));
    out
}

fn read_session(
    s: &IAudioSessionControl,
    now: Instant,
    first_seen: &mut HashMap<String, Instant>,
    names: &mut HashMap<String, String>,
    shared: &Shared,
) -> Option<Seen> {
    unsafe {
        if s.GetState().ok()? == AudioSessionStateExpired {
            return None;
        }
        let s2: IAudioSessionControl2 = s.cast().ok()?;
        let system = s2.IsSystemSoundsSession().0 == 0; // S_OK = yes, S_FALSE = no
        let (key, exe) = if system {
            (SYSTEM_KEY.to_string(), None)
        } else {
            let exe = win::process_path(s2.GetProcessId().ok()?)?;
            let file = exe.rsplit('\\').next()?.to_lowercase();
            (file, Some(exe))
        };
        let id = take_pwstr(s2.GetSessionInstanceIdentifier().ok()?);
        let control: ISimpleAudioVolume = s.cast().ok()?;
        let vol = control.GetMasterVolume().ok()?;
        let muted = control.GetMute().ok()?.as_bool();

        if !names.contains_key(&key) {
            let session_name = take_pwstr(s.GetDisplayName().unwrap_or_default());
            let name = if system {
                "System sounds".to_string()
            } else if !session_name.is_empty() && !session_name.starts_with('@') {
                session_name
            } else {
                exe.as_deref().and_then(win::file_description).unwrap_or_else(|| stem(&key))
            };
            if let Some(icon) = exe.as_deref().and_then(win::file_icon) {
                shared.icons.lock().unwrap().insert(key.clone(), Arc::new(icon));
            }
            names.insert(key.clone(), name);
        }

        let since = *first_seen.entry(id.clone()).or_insert(now);
        Some(Seen { id, key, vol, muted, restoring: now - since < RESTORE_WINDOW, control })
    }
}

/// Brings every session in line with the saved volume for its app. Returns true if the config changed.
fn reconcile_all(shared: &Shared, seen: &[Seen]) -> bool {
    let mut cfg = shared.config.lock().unwrap();
    let mut dirty = false;
    let mut keys: Vec<&str> = seen.iter().map(|s| s.key.as_str()).collect();
    keys.sort_unstable();
    keys.dedup();
    for key in keys {
        let group: Vec<&Seen> = seen.iter().filter(|s| s.key == key).collect();
        let states: Vec<SessionState> =
            group.iter().map(|s| SessionState { vol: s.vol, muted: s.muted, restoring: s.restoring }).collect();
        let saved = cfg.apps.get(key).copied();
        let target = reconcile(saved, &states);
        if saved != Some(target) {
            cfg.apps.insert(key.to_string(), target);
            dirty = true;
        }
        for s in group {
            let ctx = std::ptr::null::<GUID>();
            if (s.vol - target.volume).abs() > EPS {
                log_err("restore volume", unsafe { s.control.SetMasterVolume(target.volume, ctx) });
            }
            if s.muted != target.muted {
                log_err("restore mute", unsafe { s.control.SetMute(target.muted, ctx) });
            }
        }
    }
    dirty
}

const EPS: f32 = 0.005;

#[derive(Clone, Copy)]
struct SessionState {
    vol: f32,
    muted: bool,
    /// Still inside RESTORE_WINDOW after first appearing.
    restoring: bool,
}

/// The volume all sessions of one app should have.
/// - Nothing saved yet: remember what the app has now.
/// - A settled session differs from what is saved: the user changed it elsewhere
///   (e.g. the Windows mixer), so adopt that and keep it for next boot.
/// - Otherwise the saved value wins, which is what restores volumes after a reboot.
fn reconcile(saved: Option<AppVolume>, sessions: &[SessionState]) -> AppVolume {
    let as_volume = |s: &SessionState| AppVolume { volume: s.vol, muted: s.muted };
    let Some(saved) = saved else { return as_volume(&sessions[0]) };
    sessions
        .iter()
        .find(|s| !s.restoring && ((s.vol - saved.volume).abs() > EPS || s.muted != saved.muted))
        .map(as_volume)
        .unwrap_or(saved)
}

fn snapshot(
    shared: &Shared,
    names: &HashMap<String, String>,
    live: &[Live],
    master: Option<&IAudioEndpointVolume>,
) -> Snapshot {
    let cfg = shared.config.lock().unwrap();
    let mut apps: Vec<AppRow> = Vec::new();
    for l in live {
        if apps.iter().any(|a| a.key == l.key) {
            continue;
        }
        let saved = cfg.apps.get(&l.key).copied().unwrap_or(AppVolume { volume: 1.0, muted: false });
        let name = names.get(&l.key).cloned().unwrap_or_else(|| stem(&l.key));
        apps.push(AppRow { key: l.key.clone(), name, volume: saved.volume, muted: saved.muted });
    }
    // System sounds last, apps alphabetically: a stable order so rows don't jump around.
    apps.sort_by_cached_key(|a| (a.key == SYSTEM_KEY, a.name.to_lowercase()));
    let master = master.and_then(|m| unsafe {
        Some((m.GetMasterVolumeLevelScalar().ok()?, m.GetMute().ok()?.as_bool()))
    });
    Snapshot { master, apps }
}

fn stem(file: &str) -> String {
    let s = file.strip_suffix(".exe").unwrap_or(file);
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn take_pwstr(p: windows::core::PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

fn log_err(what: &str, r: windows::core::Result<()>) {
    if let Err(e) = r {
        crate::log(&format!("{what}: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(vol: f32, muted: bool, restoring: bool) -> SessionState {
        SessionState { vol, muted, restoring }
    }
    const SAVED: AppVolume = AppVolume { volume: 0.3, muted: false };

    #[test]
    fn new_app_keeps_its_current_volume() {
        let t = reconcile(None, &[s(0.8, true, true)]);
        assert_eq!(t, AppVolume { volume: 0.8, muted: true });
    }

    #[test]
    fn restarting_app_gets_saved_volume_back() {
        // Windows/the app reset it to 100% after a reboot: saved value wins.
        assert_eq!(reconcile(Some(SAVED), &[s(1.0, false, true)]), SAVED);
    }

    #[test]
    fn change_made_in_windows_mixer_is_adopted() {
        let t = reconcile(Some(SAVED), &[s(0.3, false, false), s(0.6, false, false)]);
        assert_eq!(t, AppVolume { volume: 0.6, muted: false });
    }

    #[test]
    fn new_second_session_does_not_override_settled_one() {
        assert_eq!(reconcile(Some(SAVED), &[s(0.3, false, false), s(1.0, false, true)]), SAVED);
    }

    #[test]
    fn stem_is_readable() {
        assert_eq!(stem("spotify.exe"), "Spotify");
    }
}
