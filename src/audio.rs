//! Background thread that owns all Core Audio objects: lists app audio sessions,
//! applies the user's changes, switches profiles, and restores saved volumes whenever a session appears.

use crate::config::{AppVolume, PROFILES};
use crate::devices::{self, DeviceRow, LiveDevice};
use crate::spatial::{self, SpatialState};
use windows::core::GUID as EffectId;
use crate::win::{self, IconRgba};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::core::{GUID, Interface};

/// How long after a session first appears we keep forcing the saved volume onto it.
/// Many apps (games especially) reset their own volume while starting up.
const RESTORE_WINDOW: Duration = Duration::from_secs(8);
const SYSTEM_KEY: &str = "#system";
pub const MASTER_KEY: &str = "#master";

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
    pub profile: usize,
    /// The microphone being tested, if any.
    pub mic_test: Option<String>,
    /// Active outputs, then active inputs.
    pub devices: Vec<DeviceRow>,
}

pub enum Cmd {
    Volume(String, f32),
    Mute(String, bool),
    MasterVolume(f32),
    MasterMute(bool),
    Profile(usize),
    /// Spatial sound format id for an output; spatial::OFF turns it off.
    Spatial(String, String),
    /// Switch a device enhancement on or off.
    Effect(String, EffectId, bool),
    /// Enable or disable a device in Windows.
    SetEnabled(String, bool),
    /// Keep this microphone open so its level shows; None stops the test.
    MicTest(Option<String>),
    /// Wake the thread so the list is fresh when the panel opens.
    Refresh,
    /// Endpoint volume / mute of any output or input device, by endpoint id.
    DeviceVolume(String, f32),
    DeviceMute(String, bool),
    /// Make this device Windows' default for its direction.
    SetDefault(String),
    /// Play a short chime on this output device.
    TestTone(String),
}

pub struct Shared {
    pub config: Mutex<crate::config::Config>,
    pub snapshot: Mutex<Snapshot>,
    pub icons: Mutex<HashMap<String, Arc<IconRgba>>>,
    /// Current peak level (0..1) per app key, MASTER_KEY and device_key(id), updated only while the panel is open.
    pub levels: Mutex<HashMap<String, f32>>,
    /// A problem to show the user once (e.g. spatial sound refused).
    pub notice: Mutex<Option<String>>,
    pub visible: AtomicBool,
    pub ctx: OnceLock<eframe::egui::Context>,
}

struct Live {
    key: String,
    volume: ISimpleAudioVolume,
    meter: Option<IAudioMeterInformation>,
}

struct Seen {
    id: String,
    key: String,
    vol: f32,
    muted: bool,
    restoring: bool,
    control: ISimpleAudioVolume,
    meter: Option<IAudioMeterInformation>,
}

struct Master {
    volume: IAudioEndpointVolume,
    meter: Option<IAudioMeterInformation>,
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
    let mut master: Option<Master> = None;
    let mut live_devices: Vec<LiveDevice> = Vec::new();
    let mut device_rows: Vec<DeviceRow>;
    // Spatial formats and enhancements per endpoint id; slow to read, so read once per device and after changes.
    let mut extras: HashMap<String, (Option<SpatialState>, Vec<devices::Effect>)> = HashMap::new();
    let mut mic_test: Option<devices::MicTest> = None;
    // When each device id first showed up, so one that was just plugged in gets re-read.
    let mut arrived: HashMap<String, Instant> = HashMap::new();
    let mut dirty = false;
    let mut last_save = Instant::now();
    let mut last_scan = Instant::now() - Duration::from_secs(10);
    // A saved rule_return means a rule was active at shutdown: treat it as still active so it gets undone.
    let mut rule_wanted = shared.config.lock().unwrap().rule_return.map(|_| usize::MAX);

    loop {
        let visible = shared.visible.load(Ordering::Relaxed);
        // ~30 fps for the level meters while the panel is open, otherwise one tick a second.
        let mut next = rx.recv_timeout(Duration::from_millis(if visible { 33 } else { 1000 }));
        let mut force_scan = false;
        loop {
            match next {
                Ok(Cmd::Refresh) => {
                    extras.clear();
                    force_scan = true;
                }
                Ok(Cmd::Spatial(id, format)) => {
                    if let Err(e) = spatial::set(&id, &format) {
                        crate::log(&format!("spatial sound {format} on {id}: {e}"));
                        *shared.notice.lock().unwrap() = Some(format!("Couldn't change spatial sound. {e}"));
                    }
                    extras.remove(&id);
                    force_scan = true;
                }
                Ok(Cmd::Effect(id, effect, on)) => {
                    if let Err(e) = devices::set_effect(&enumerator, &id, effect, on) {
                        crate::log(&format!("enhancement {effect:?} on {id}: {e}"));
                        *shared.notice.lock().unwrap() = Some(format!("Couldn't change the enhancement. {e}"));
                    }
                    extras.remove(&id);
                    force_scan = true;
                }
                Ok(Cmd::SetEnabled(id, on)) => {
                    if let Err(e) = devices::set_enabled(&id, on) {
                        crate::log(&format!("enable {on} {id}: {e}"));
                        *shared.notice.lock().unwrap() = Some(format!("Couldn't change the device. {e}"));
                    }
                    extras.remove(&id);
                    force_scan = true;
                }
                Ok(Cmd::MicTest(id)) => {
                    mic_test = id.and_then(|id| match devices::MicTest::start(&enumerator, &id) {
                        Ok(t) => Some(t),
                        Err(e) => {
                            crate::log(&format!("mic test {id}: {e}"));
                            *shared.notice.lock().unwrap() = Some("Couldn't open the microphone.".into());
                            None
                        }
                    });
                    force_scan = true;
                }
                Ok(Cmd::SetDefault(id)) => {
                    if let Err(e) = devices::set_default(&id) {
                        crate::log(&format!("set default device {id}: {e}"));
                        *shared.notice.lock().unwrap() = Some(format!("Couldn't switch device. {e}"));
                    }
                    force_scan = true;
                }
                Ok(Cmd::TestTone(id)) => devices::test_tone(id),
                Ok(cmd) => {
                    dirty |= apply(shared, &live, master.as_ref(), &live_devices, cmd);
                    force_scan = true;
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            next = rx.try_recv().map_err(|e| match e {
                std::sync::mpsc::TryRecvError::Empty => RecvTimeoutError::Timeout,
                std::sync::mpsc::TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
            });
        }

        let scan_every = Duration::from_millis(if visible { 250 } else { 1000 });
        if force_scan || last_scan.elapsed() >= scan_every {
            last_scan = Instant::now();
            master = default_endpoint(&enumerator);
            (device_rows, live_devices) = devices::list(&enumerator);
            // Logged so a device that fails to show up can be traced to Windows or to the panel.
            for d in &device_rows {
                if !arrived.contains_key(&d.id) {
                    crate::log(&format!("device found: {}", d.name));
                }
            }
            arrived.retain(|id, _| device_rows.iter().any(|d| &d.id == id));
            extras.retain(|id, _| arrived.contains_key(id));
            for d in &device_rows {
                let since = arrived.entry(d.id.clone()).or_insert_with(Instant::now);
                // Right after it is plugged in, Windows may not report its spatial sound or effects yet.
                if since.elapsed() < RESTORE_WINDOW {
                    extras.remove(&d.id);
                }
            }            for d in device_rows.iter_mut().filter(|d| d.enabled) {
                let (sp, fx) = extras.entry(d.id.clone()).or_insert_with(|| {
                    if d.input { (None, devices::effects(&enumerator, &d.id)) } else { (spatial::state(&d.id), Vec::new()) }
                });
                (d.spatial, d.effects) = (sp.clone(), fx.clone());
            }
            if !visible || mic_test.as_ref().is_some_and(|t| !device_rows.iter().any(|d| d.id == t.id && d.enabled)) {
                mic_test = None;
            }
            let seen = scan(&enumerator, &mut first_seen, &mut names, shared);
            dirty |= reconcile_all(shared, &seen);
            live = seen
                .into_iter()
                .map(|s| Live { key: s.key, volume: s.control, meter: s.meter })
                .collect();
            dirty |= check_rules(shared, &live, &mut rule_wanted);

            let testing = mic_test.as_ref().map(|t| t.id.clone());
            let idle = idle_apps(shared, &live, &mut names);
            let snap = snapshot(shared, &names, &live, &idle, master.as_ref(), testing, &device_rows);
            let changed = {
                let mut cur = shared.snapshot.lock().unwrap();
                let changed = *cur != snap;
                *cur = snap;
                changed
            };
            if changed && visible && let Some(ctx) = shared.ctx.get() {
                ctx.request_repaint();
            }
        }

        if let Some(t) = &mic_test {
            t.drain();
        }
        if visible {
            update_levels(shared, &live, master.as_ref(), &live_devices);
            if let Some(ctx) = shared.ctx.get() {
                ctx.request_repaint();
            }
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
fn apply(shared: &Shared, live: &[Live], master: Option<&Master>, devs: &[LiveDevice], cmd: Cmd) -> bool {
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
                log_err("SetMasterVolumeLevelScalar", unsafe { m.volume.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), ctx) });
            }
            false
        }
        Cmd::MasterMute(mute) => {
            if let Some(m) = master {
                log_err("endpoint SetMute", unsafe { m.volume.SetMute(mute, ctx) });
            }
            false
        }
        Cmd::DeviceVolume(id, v) => {
            for d in devs.iter().filter(|d| d.id == id) {
                log_err("device volume", unsafe { d.volume.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), ctx) });
            }
            false
        }
        Cmd::DeviceMute(id, m) => {
            for d in devs.iter().filter(|d| d.id == id) {
                log_err("device mute", unsafe { d.volume.SetMute(m, ctx) });
            }
            false
        }
        Cmd::Profile(p) => switch_profile(shared, live, p),
        Cmd::Spatial(..) | Cmd::Effect(..) | Cmd::SetEnabled(..) | Cmd::MicTest(_) | Cmd::Refresh | Cmd::SetDefault(_) | Cmd::TestTone(_) => false,
    }
}

fn update_saved(shared: &Shared, key: &str, f: impl FnOnce(&mut AppVolume)) -> bool {
    let mut cfg = shared.config.lock().unwrap();
    let entry = cfg.volumes_mut().entry(key.to_string()).or_insert(AppVolume { volume: 1.0, muted: false });
    f(entry);
    true
}

/// Makes `profile` active and pushes its volumes onto every running app. Returns true if anything changed.
fn switch_profile(shared: &Shared, live: &[Live], profile: usize) -> bool {
    let target = {
        let mut cfg = shared.config.lock().unwrap();
        if profile >= PROFILES || profile == cfg.profile {
            return false;
        }
        let previous = cfg.volumes().clone();
        cfg.profile = profile;
        // Apps this profile has never seen keep the volume they have now.
        for (key, v) in previous {
            cfg.volumes_mut().entry(key).or_insert(v);
        }
        cfg.volumes().clone()
    };
    let ctx = std::ptr::null::<GUID>();
    for s in live {
        if let Some(t) = target.get(&s.key) {
            log_err("profile volume", unsafe { s.volume.SetMasterVolume(t.volume, ctx) });
            log_err("profile mute", unsafe { s.volume.SetMute(t.muted, ctx) });
        }
    }
    true
}

/// Switches to a rule's profile while its app runs, and back when it stops. Returns true if the config changed.
/// `wanted` is the profile the rules asked for last time, so a manual switch mid-game isn't undone every second.
fn check_rules(shared: &Shared, live: &[Live], wanted: &mut Option<usize>) -> bool {
    let rules = shared.config.lock().unwrap().rules.clone();
    if rules.is_empty() && wanted.is_none() {
        return false;
    }
    let running = if rules.is_empty() { Default::default() } else { win::running_exes() };
    let now = pick_rule(&rules, &running);
    if now == *wanted {
        return false;
    }
    *wanted = now;
    let to = {
        let mut cfg = shared.config.lock().unwrap();
        match now {
            Some(p) => {
                if cfg.rule_return.is_none() {
                    cfg.rule_return = Some(cfg.profile);
                }
                Some(p)
            }
            None => cfg.rule_return.take(),
        }
    };
    if let Some(p) = to {
        switch_profile(shared, live, p);
    }
    true
}

/// The first rule (in list order) whose app is running decides.
fn pick_rule(rules: &[crate::config::Rule], running: &std::collections::HashSet<String>) -> Option<usize> {
    rules.iter().find(|r| running.contains(&r.exe)).map(|r| r.profile)
}

/// Key for a device's level in Shared::levels.
pub fn device_key(id: &str) -> String {
    format!("dev:{id}")
}

fn update_levels(shared: &Shared, live: &[Live], master: Option<&Master>, devs: &[LiveDevice]) {
    let peak = |m: &IAudioMeterInformation| unsafe { m.GetPeakValue() }.unwrap_or(0.0);
    let mut levels: HashMap<String, f32> = HashMap::new();
    for l in live {
        if let Some(m) = &l.meter {
            let e = levels.entry(l.key.clone()).or_insert(0.0);
            *e = e.max(peak(m));
        }
    }
    if let Some(m) = master.and_then(|m| m.meter.as_ref()) {
        levels.insert(MASTER_KEY.into(), peak(m));
    }
    for d in devs {
        if let Some(m) = &d.meter {
            levels.insert(device_key(&d.id), peak(m));
        }
    }
    *shared.levels.lock().unwrap() = levels;
}

fn default_endpoint(e: &IMMDeviceEnumerator) -> Option<Master> {
    unsafe {
        let dev = e.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
        Some(Master { volume: dev.Activate(CLSCTX_ALL, None).ok()?, meter: dev.Activate(CLSCTX_ALL, None).ok() })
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
            let pid = s2.GetProcessId().ok()?;
            // BVM's own test sounds give it a session; it is the mixer, not one of the apps.
            if pid == std::process::id() {
                return None;
            }
            let mut exe = win::process_path(pid)?;
            let mut file = exe.rsplit('\\').next()?.to_lowercase();
            // Apps built on WebView2 (the new Teams, Outlook, Widgets) play sound from msedgewebview2.exe
            // helpers; credit the app that started them so each gets its own row and saved volume.
            if file == "msedgewebview2.exe"
                && let Some(host) = win::webview_host(pid).and_then(win::process_path)
                && let Some(name) = host.rsplit('\\').next()
            {
                file = name.to_lowercase();
                exe = host;
            }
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
        let meter = s.cast().ok();
        Some(Seen { id, key, vol, muted, restoring: now - since < RESTORE_WINDOW, control, meter })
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
        let saved = cfg.volumes().get(key).copied();
        let target = reconcile(saved, &states);
        if saved != Some(target) {
            cfg.volumes_mut().insert(key.to_string(), target);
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
    idle: &[String],
    master: Option<&Master>,
    mic_test: Option<String>,
    devices: &[DeviceRow],
) -> Snapshot {
    let cfg = shared.config.lock().unwrap();
    let mut apps: Vec<AppRow> = Vec::new();
    for key in live.iter().map(|l| &l.key).chain(idle) {
        if apps.iter().any(|a| &a.key == key) {
            continue;
        }
        let elsewhere = || cfg.profiles.iter().find_map(|p| p.get(key).copied());
        let saved = cfg.volumes().get(key).copied().or_else(elsewhere).unwrap_or(AppVolume { volume: 1.0, muted: false });
        let name = names.get(key).cloned().unwrap_or_else(|| stem(key));
        apps.push(AppRow { key: key.clone(), name, volume: saved.volume, muted: saved.muted });
    }
    // System sounds last, apps alphabetically: a stable order so rows don't jump around.
    apps.sort_by_cached_key(|a| (a.key == SYSTEM_KEY, a.name.to_lowercase()));
    let master = master.and_then(|m| unsafe {
        Some((m.volume.GetMasterVolumeLevelScalar().ok()?, m.volume.GetMute().ok()?.as_bool()))
    });
    Snapshot { master, apps, profile: cfg.profile, mic_test, devices: devices.to_vec() }
}

/// Apps BVM knows that are running but silent. Windows drops their audio session (Teams does so
/// between calls), yet their volume should stay visible and adjustable.
fn idle_apps(shared: &Shared, live: &[Live], names: &mut HashMap<String, String>) -> Vec<String> {
    let running = win::running();
    let mut saved: Vec<String> = shared.config.lock().unwrap().profiles.iter().flat_map(|p| p.keys().cloned()).collect();
    saved.sort_unstable();
    saved.dedup();
    let mut idle = Vec::new();
    for key in saved {
        // msedgewebview2.exe is only a helper; it was saved before BVM credited its host app.
        if key == "msedgewebview2.exe" || key == "bvm.exe" || live.iter().any(|l| l.key == key) {
            continue;
        }
        let Some(&pid) = running.get(&key) else { continue };
        if !names.contains_key(&key) {
            let exe = win::process_path(pid);
            if let Some(icon) = exe.as_deref().and_then(win::file_icon) {
                shared.icons.lock().unwrap().insert(key.clone(), Arc::new(icon));
            }
            names.insert(key.clone(), exe.as_deref().and_then(win::file_description).unwrap_or_else(|| stem(&key)));
        }
        idle.push(key);
    }
    idle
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
    fn first_running_rule_wins() {
        use crate::config::Rule;
        let rules = vec![Rule { exe: "game.exe".into(), profile: 1 }, Rule { exe: "obs64.exe".into(), profile: 3 }];
        let running = |names: &[&str]| names.iter().map(|n| n.to_string()).collect();
        assert_eq!(pick_rule(&rules, &running(&["explorer.exe"])), None);
        assert_eq!(pick_rule(&rules, &running(&["obs64.exe"])), Some(3));
        assert_eq!(pick_rule(&rules, &running(&["obs64.exe", "game.exe"])), Some(1));
    }

    #[test]
    fn stem_is_readable() {
        assert_eq!(stem("spotify.exe"), "Spotify");
    }
}
