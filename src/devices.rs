//! Output and input devices: listing, levels, making one the default, a test tone, and opening Windows' settings.

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::HWND;
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{GUID, HSTRING, PCWSTR, w};

use crate::spatial::SpatialState;

#[derive(Clone, PartialEq, Debug)]
pub struct DeviceRow {
    /// Windows endpoint id, e.g. "{0.0.0.00000000}.{…}".
    pub id: String,
    pub name: String,
    /// A microphone (capture device) rather than an output.
    pub input: bool,
    pub volume: f32,
    pub muted: bool,
    /// Windows' default device for its direction.
    pub default: bool,
    /// False for a device disabled in Windows; it has no volume or level then.
    pub enabled: bool,
    /// Outputs only; None when the device has no spatial sound support.
    pub spatial: Option<SpatialState>,
    /// Microphone enhancements (such as Voice clarity) that can be switched on or off.
    pub effects: Vec<Effect>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Effect {
    pub id: GUID,
    pub name: String,
    pub on: bool,
}

pub struct LiveDevice {
    pub id: String,
    pub volume: IAudioEndpointVolume,
    pub meter: Option<IAudioMeterInformation>,
}

/// Every active (and disabled) output, then every input, each with its controls.
/// spatial and ffects are left empty: they are slow to read, so the audio thread caches them.
pub fn list(e: &IMMDeviceEnumerator) -> (Vec<DeviceRow>, Vec<LiveDevice>) {
    let (mut rows, mut live) = (Vec::new(), Vec::new());
    for (flow, input) in [(eRender, false), (eCapture, true)] {
        let default_id = unsafe { e.GetDefaultAudioEndpoint(flow, eConsole) }.ok().and_then(|d| id_of(&d));
        let states = DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_DISABLED.0);
        let Ok(devices) = (unsafe { e.EnumAudioEndpoints(flow, states) }) else { continue };
        for i in 0..unsafe { devices.GetCount() }.unwrap_or(0) {
            let Ok(dev) = (unsafe { devices.Item(i) }) else { continue };
            let Some(id) = id_of(&dev) else { continue };
            let name = friendly_name(&dev).unwrap_or_else(|| "Unknown device".into());
            if unsafe { dev.GetState() }.is_ok_and(|s| s == DEVICE_STATE_DISABLED) {
                rows.push(DeviceRow { name, id, input, volume: 0.0, muted: false, default: false, enabled: false, spatial: None, effects: Vec::new() });
                continue;
            }
            let Ok(volume) = (unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }) else { continue };
            let level = unsafe { volume.GetMasterVolumeLevelScalar() }.unwrap_or(0.0);
            let muted = unsafe { volume.GetMute() }.map(|b| b.as_bool()).unwrap_or(false);
            rows.push(DeviceRow {
                name,
                default: default_id.as_deref() == Some(id.as_str()),
                id: id.clone(),
                input,
                volume: level,
                muted,
                enabled: true,
                spatial: None,
                effects: Vec::new(),
            });
            let meter = unsafe { dev.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) }.ok();
            live.push(LiveDevice { id, volume, meter });
        }
    }
    (rows, live)
}

fn id_of(dev: &IMMDevice) -> Option<String> {
    unsafe {
        let p = dev.GetId().ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

fn friendly_name(dev: &IMMDevice) -> Option<String> {
    unsafe {
        let store = dev.OpenPropertyStore(STGM_READ).ok()?;
        let value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        let s = value.to_string();
        (!s.is_empty()).then_some(s)
    }
}

// Windows has no public API for changing the default device. Every switcher (Audio Switcher,
// SoundSwitch, EarTrumpet) uses this undocumented interface, which has been stable since Windows 7.
// Only SetDefaultEndpoint is called; the other slots are placeholders that keep the vtable order.
#[allow(non_snake_case)]
mod policy {
    use windows::Win32::Media::Audio::ERole;
    use windows::core::{BOOL, HRESULT, IUnknown, PCWSTR, interface};

    #[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    pub unsafe trait IPolicyConfig: IUnknown {
        fn GetMixFormat(&self) -> HRESULT;
        fn GetDeviceFormat(&self) -> HRESULT;
        fn ResetDeviceFormat(&self) -> HRESULT;
        fn SetDeviceFormat(&self) -> HRESULT;
        fn GetProcessingPeriod(&self) -> HRESULT;
        fn SetProcessingPeriod(&self) -> HRESULT;
        fn GetShareMode(&self) -> HRESULT;
        fn SetShareMode(&self) -> HRESULT;
        fn GetPropertyValue(&self) -> HRESULT;
        fn SetPropertyValue(&self) -> HRESULT;
        fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
        fn SetEndpointVisibility(&self, id: PCWSTR, visible: BOOL) -> HRESULT;
    }

    pub fn set_default_endpoint(p: &IPolicyConfig, id: PCWSTR, role: ERole) -> HRESULT {
        unsafe { p.SetDefaultEndpoint(id, role) }
    }

    pub fn set_endpoint_visibility(p: &IPolicyConfig, id: PCWSTR, visible: BOOL) -> HRESULT {
        unsafe { p.SetEndpointVisibility(id, visible) }
    }
}
use policy::IPolicyConfig;

const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// Makes `id` the default device for everything: games and music, and calls. Call on a COM thread.
pub fn set_default(id: &str) -> Result<(), String> {
    unsafe {
        let policy: IPolicyConfig =
            CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL).map_err(|e| e.message())?;
        let id = HSTRING::from(id);
        for role in [eConsole, eMultimedia, eCommunications] {
            policy::set_default_endpoint(&policy, PCWSTR(id.as_ptr()), role).ok().map_err(|e| e.message())?;
        }
    }
    Ok(())
}

/// Enables or disables a device, like the Enable/Disable buttons in Windows' sound settings.
pub fn set_enabled(id: &str, enabled: bool) -> Result<(), String> {
    unsafe {
        let policy: IPolicyConfig =
            CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL).map_err(|e| e.message())?;
        let id = HSTRING::from(id);
        policy::set_endpoint_visibility(&policy, PCWSTR(id.as_ptr()), enabled.into()).ok().map_err(|e| e.message())
    }
}

/// Switchable enhancements of a device, through the Windows 11 audio effects API.
/// Empty on older Windows or when the driver offers nothing to switch.
pub fn effects(e: &IMMDeviceEnumerator, id: &str) -> Vec<Effect> {
    unsafe {
        let Ok(dev) = e.GetDevice(&HSTRING::from(id)) else { return Vec::new() };
        let Ok(manager) = dev.Activate::<IAudioEffectsManager>(CLSCTX_ALL, None) else { return Vec::new() };
        let (mut list, mut count) = (std::ptr::null_mut(), 0u32);
        if manager.GetAudioEffects(&mut list, &mut count).is_err() || list.is_null() {
            return Vec::new();
        }
        let out = std::slice::from_raw_parts(list, count as usize)
            .iter()
            .filter(|fx| fx.canSetState.as_bool())
            .map(|fx| Effect { id: fx.id, name: effect_name(&fx.id).into(), on: fx.state == AUDIO_EFFECT_STATE_ON })
            .collect();
        CoTaskMemFree(Some(list as *const _));
        out
    }
}

pub fn set_effect(e: &IMMDeviceEnumerator, id: &str, effect: GUID, on: bool) -> Result<(), String> {
    unsafe {
        let dev = e.GetDevice(&HSTRING::from(id)).map_err(|e| e.message())?;
        let manager: IAudioEffectsManager = dev.Activate(CLSCTX_ALL, None).map_err(|e| e.message())?;
        let state = if on { AUDIO_EFFECT_STATE_ON } else { AUDIO_EFFECT_STATE_OFF };
        manager.SetAudioEffectState(effect, state).map_err(|e| e.message())
    }
}

/// Names for the AUDIO_EFFECT_TYPE_* ids in ksmedia.h. Windows' Voice clarity is deep noise suppression.
fn effect_name(id: &GUID) -> &'static str {
    const NAMES: [&str; 19] = [
        "Echo cancellation", "Noise suppression", "Automatic gain control", "Beamforming", "Tone removal",
        "Equalizer", "Loudness equalization", "Bass boost", "Virtual surround", "Virtual headphones",
        "Speaker fill", "Room correction", "Bass management", "Environmental effects", "Speaker protection",
        "Speaker compensation", "Dynamic range compression", "Far-field beamforming", "Voice clarity",
    ];
    let base = GUID::from_u128(0x6f64adbe_8211_11e2_8c70_2c27d7f001fa);
    let same_tail = id.data2 == base.data2 && id.data3 == base.data3 && id.data4 == base.data4;
    match id.data1.checked_sub(base.data1) {
        Some(i) if same_tail => NAMES.get(i as usize).copied().unwrap_or("Enhancement"),
        _ => "Enhancement",
    }
}

/// Keeps a microphone open so its level meter moves, for the mic test. Stops when dropped.
pub struct MicTest {
    pub id: String,
    client: IAudioClient,
    capture: IAudioCaptureClient,
}

impl MicTest {
    pub fn start(e: &IMMDeviceEnumerator, id: &str) -> windows::core::Result<MicTest> {
        unsafe {
            let client: IAudioClient = e.GetDevice(&HSTRING::from(id))?.Activate(CLSCTX_ALL, None)?;
            let fmt = client.GetMixFormat()?;
            let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 10_000_000, 0, fmt, None);
            CoTaskMemFree(Some(fmt as *const _));
            init?;
            let capture: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            Ok(MicTest { id: id.to_string(), client, capture })
        }
    }

    /// Throws the captured audio away; nothing is recorded or kept.
    pub fn drain(&self) {
        unsafe {
            while self.capture.GetNextPacketSize().is_ok_and(|n| n > 0) {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                if self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None).is_err() {
                    break;
                }
                let _ = self.capture.ReleaseBuffer(frames);
            }
        }
    }
}

impl Drop for MicTest {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

/// Plays a short two-note chime on one output device, on its own thread.
pub fn test_tone(id: String) {
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        if let Err(e) = play_chime(&id) {
            crate::log(&format!("test tone on {id}: {e}"));
        }
    });
}

fn play_chime(id: &str) -> windows::core::Result<()> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let client: IAudioClient = e.GetDevice(&HSTRING::from(id))?.Activate(CLSCTX_ALL, None)?;
        let fmt = client.GetMixFormat()?;
        let (rate, channels, bits) = ((*fmt).nSamplesPerSec, (*fmt).nChannels as usize, (*fmt).wBitsPerSample);
        // One second of buffer holds the whole chime, so it is written once and left to play.
        let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 10_000_000, 0, fmt, None);
        CoTaskMemFree(Some(fmt as *const _));
        init?;
        let render: IAudioRenderClient = client.GetService()?;
        let frames = client.GetBufferSize()?.min(rate * 6 / 10);
        let buf = render.GetBuffer(frames)?;
        for (i, sample) in chime(rate, frames).into_iter().enumerate() {
            for c in 0..channels {
                let at = i * channels + c;
                // The shared-mode mix format is 32-bit float on every current Windows; 16-bit is the old fallback.
                match bits {
                    32 => *(buf as *mut f32).add(at) = sample,
                    16 => *(buf as *mut i16).add(at) = (sample * i16::MAX as f32) as i16,
                    _ => {}
                }
            }
        }
        render.ReleaseBuffer(frames, if bits == 32 || bits == 16 { 0 } else { AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 })?;
        client.Start()?;
        std::thread::sleep(std::time::Duration::from_millis(frames as u64 * 1000 / rate as u64 + 80));
        client.Stop()?;
    }
    Ok(())
}

/// Two soft notes (E5 then A5) with short fades so they don't click.
fn chime(rate: u32, frames: u32) -> Vec<f32> {
    let half = frames / 2;
    (0..frames)
        .map(|i| {
            let (freq, j) = if i < half { (659.25, i) } else { (880.0, i - half) };
            let t = j as f32 / rate as f32;
            let len = half as f32 / rate as f32;
            let fade = (t / 0.01).min(1.0) * ((len - t) / 0.06).clamp(0.0, 1.0);
            0.25 * fade * (std::f32::consts::TAU * freq * t).sin()
        })
        .collect()
}

/// Opens Windows' own settings for one device: the Settings app page, or the classic Sound control panel.
pub fn open_settings(id: &str, input: bool, legacy: bool) {
    let (file, args) = if legacy {
        // The classic panel can't be opened on one device; open its Playback or Recording tab.
        (HSTRING::from("control.exe"), HSTRING::from(if input { "mmsys.cpl,,1" } else { "mmsys.cpl,,0" }))
    } else {
        (HSTRING::from(format!("ms-settings:sound-properties?endpointId={id}")), HSTRING::new())
    };
    let r = unsafe { ShellExecuteW(Some(HWND::default()), w!("open"), &file, &args, PCWSTR::null(), SW_SHOWNORMAL) };
    if r.0 as isize <= 32 {
        crate::log(&format!("opening sound settings for {id}: code {}", r.0 as isize));
    }
}

/// The output (or microphone) to switch to: the next of `chosen` after the current default.
/// With nothing chosen, or none of it connected, every one takes part.
pub fn next_device(devices: &[DeviceRow], input: bool, chosen: &[String]) -> Option<String> {
    let outputs: Vec<&DeviceRow> = devices.iter().filter(|d| d.input == input && d.enabled).collect();
    let picked: Vec<&DeviceRow> = outputs.iter().copied().filter(|d| chosen.contains(&d.id)).collect();
    let pool = if picked.is_empty() { outputs } else { picked };
    let current = pool.iter().position(|d| d.default);
    let next = match current {
        Some(i) => pool.get((i + 1) % pool.len()),
        None => pool.first(),
    };
    next.filter(|d| !d.default).map(|d| d.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(id: &str, default: bool) -> DeviceRow {
        DeviceRow {
            id: id.into(),
            name: id.into(),
            input: false,
            volume: 1.0,
            muted: false,
            default,
            enabled: true,
            spatial: None,
            effects: Vec::new(),
        }
    }

    #[test]
    fn cycles_through_favourites_only() {
        let d = [out("a", true), out("b", false), out("c", false)];
        let favs = ["a".to_string(), "c".to_string()];
        assert_eq!(next_device(&d, false, &favs).as_deref(), Some("c"));
        let d = [out("a", false), out("b", false), out("c", true)];
        assert_eq!(next_device(&d, false, &favs).as_deref(), Some("a"));
    }

    #[test]
    fn nothing_chosen_cycles_all_outputs() {
        let d = [out("a", false), out("b", true), out("c", false)];
        assert_eq!(next_device(&d, false, &[]).as_deref(), Some("c"));
        assert_eq!(next_device(&d, false, &["unplugged".to_string()]).as_deref(), Some("c"));
        assert_eq!(next_device(&d, false, &["a".to_string()]).as_deref(), Some("a"));
        assert_eq!(next_device(&d[1..2], false, &[]), None);
    }

    #[test]
    fn default_not_among_favourites_goes_to_first_favourite() {
        let d = [out("a", false), out("b", true), out("c", false)];
        assert_eq!(next_device(&d, false, &["a".into(), "c".into()]).as_deref(), Some("a"));
    }

    #[test]
    fn disabled_outputs_are_skipped() {
        let mut d = [out("a", true), out("b", false), out("c", false)];
        d[1].enabled = false;
        assert_eq!(next_device(&d, false, &[]).as_deref(), Some("c"));
    }

    #[test]
    fn effect_names() {
        assert_eq!(effect_name(&GUID::from_u128(0x6f64add0_8211_11e2_8c70_2c27d7f001fa)), "Voice clarity");
        assert_eq!(effect_name(&GUID::from_u128(0x6f64adbe_8211_11e2_8c70_2c27d7f001fa)), "Echo cancellation");
        assert_eq!(effect_name(&GUID::from_u128(0x1234)), "Enhancement");
    }

    /// Reads the real devices. Run with: cargo test print_effects -- --ignored --nocapture
    #[test]
    #[ignore]
    fn print_effects() {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
        let e: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap() };
        for d in list(&e).0.iter().filter(|d| d.enabled) {
            println!("{} {}: {:?}", if d.input { "in" } else { "out" }, d.name, effects(&e, &d.id));
        }
    }

    #[test]
    fn chime_stays_in_range() {
        assert!(chime(48_000, 28_800).iter().all(|s| s.abs() <= 0.25));
    }
}
