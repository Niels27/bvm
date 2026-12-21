//! Output and input devices: listing, levels, making one the default, a test tone, and opening Windows' settings.

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::HWND;
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{GUID, HSTRING, PCWSTR, w};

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
}

pub struct LiveDevice {
    pub id: String,
    pub volume: IAudioEndpointVolume,
    pub meter: Option<IAudioMeterInformation>,
}

/// Every active output, then every active input, each with its controls.
pub fn list(e: &IMMDeviceEnumerator) -> (Vec<DeviceRow>, Vec<LiveDevice>) {
    let (mut rows, mut live) = (Vec::new(), Vec::new());
    for (flow, input) in [(eRender, false), (eCapture, true)] {
        let default_id = unsafe { e.GetDefaultAudioEndpoint(flow, eConsole) }.ok().and_then(|d| id_of(&d));
        let Ok(devices) = (unsafe { e.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) }) else { continue };
        for i in 0..unsafe { devices.GetCount() }.unwrap_or(0) {
            let Ok(dev) = (unsafe { devices.Item(i) }) else { continue };
            let Some(id) = id_of(&dev) else { continue };
            let Ok(volume) = (unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }) else { continue };
            let level = unsafe { volume.GetMasterVolumeLevelScalar() }.unwrap_or(0.0);
            let muted = unsafe { volume.GetMute() }.map(|b| b.as_bool()).unwrap_or(false);
            rows.push(DeviceRow {
                name: friendly_name(&dev).unwrap_or_else(|| "Unknown device".into()),
                default: default_id.as_deref() == Some(id.as_str()),
                id: id.clone(),
                input,
                volume: level,
                muted,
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
    use windows::core::{HRESULT, IUnknown, PCWSTR, interface};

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
        fn SetEndpointVisibility(&self) -> HRESULT;
    }

    pub fn set_default_endpoint(p: &IPolicyConfig, id: PCWSTR, role: ERole) -> HRESULT {
        unsafe { p.SetDefaultEndpoint(id, role) }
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

/// The output to switch to from the tray: the next favourite after the current default,
/// or the next output of all when fewer than two are favourites.
pub fn next_output(devices: &[DeviceRow], favorites: &[String]) -> Option<String> {
    let outputs: Vec<&DeviceRow> = devices.iter().filter(|d| !d.input).collect();
    let favs: Vec<&DeviceRow> = outputs.iter().copied().filter(|d| favorites.contains(&d.id)).collect();
    let pool = if favs.len() >= 2 { favs } else { outputs };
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
        DeviceRow { id: id.into(), name: id.into(), input: false, volume: 1.0, muted: false, default }
    }

    #[test]
    fn cycles_through_favourites_only() {
        let d = [out("a", true), out("b", false), out("c", false)];
        let favs = ["a".to_string(), "c".to_string()];
        assert_eq!(next_output(&d, &favs).as_deref(), Some("c"));
        let d = [out("a", false), out("b", false), out("c", true)];
        assert_eq!(next_output(&d, &favs).as_deref(), Some("a"));
    }

    #[test]
    fn without_two_favourites_cycles_all_outputs() {
        let d = [out("a", false), out("b", true), out("c", false)];
        assert_eq!(next_output(&d, &["a".to_string()]).as_deref(), Some("c"));
        assert_eq!(next_output(&d[1..2], &[]), None);
    }

    #[test]
    fn default_not_among_favourites_goes_to_first_favourite() {
        let d = [out("a", false), out("b", true), out("c", false)];
        assert_eq!(next_output(&d, &["a".into(), "c".into()]).as_deref(), Some("a"));
    }

    #[test]
    fn chime_stays_in_range() {
        assert!(chime(48_000, 28_800).iter().all(|s| s.abs() <= 0.25));
    }
}
