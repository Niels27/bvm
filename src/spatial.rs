//! Spatial sound (Windows Sonic, Dolby Atmos, DTS) for an output device,
//! through the same WinRT API the Settings app uses.

use windows::Media::Audio::{SetDefaultSpatialAudioFormatStatus, SpatialAudioDeviceConfiguration, SpatialAudioFormatSubtype};
use windows::core::HSTRING;

#[derive(Clone, PartialEq, Debug, Default)]
pub struct SpatialState {
    /// (label, format id) for every format this device can use; "Off" first.
    pub formats: Vec<(String, String)>,
    /// Format id in use; OFF when off.
    pub current: String,
}

/// What Windows reports, and accepts, for "no spatial sound".
pub const OFF: &str = "{00000000-0000-0000-0000-000000000000}";

type FormatId = fn() -> windows::core::Result<HSTRING>;

const FORMATS: [(&str, FormatId); 7] = [
    ("Windows Sonic for Headphones", SpatialAudioFormatSubtype::WindowsSonic),
    ("Dolby Atmos for Headphones", SpatialAudioFormatSubtype::DolbyAtmosForHeadphones),
    ("Dolby Atmos for Home Theater", SpatialAudioFormatSubtype::DolbyAtmosForHomeTheater),
    ("Dolby Atmos for Speakers", SpatialAudioFormatSubtype::DolbyAtmosForSpeakers),
    ("DTS Headphone:X", SpatialAudioFormatSubtype::DTSHeadphoneX),
    ("DTS:X Ultra", SpatialAudioFormatSubtype::DTSXUltra),
    ("DTS:X for Home Theater", SpatialAudioFormatSubtype::DTSXForHomeTheater),
];

/// WinRT names an output by its device interface path; Core Audio by its endpoint id.
fn interface_path(endpoint: &str) -> String {
    format!(r"\\?\SWD#MMDEVAPI#{endpoint}#{{e6327cad-dcec-4949-ae8a-991e976a79d2}}")
}

fn config(endpoint: &str) -> windows::core::Result<SpatialAudioDeviceConfiguration> {
    SpatialAudioDeviceConfiguration::GetForDeviceId(&HSTRING::from(interface_path(endpoint)))
}

/// None when the device doesn't support spatial sound at all.
pub fn state(endpoint: &str) -> Option<SpatialState> {
    let cfg = config(endpoint).ok()?;
    if !cfg.IsSpatialAudioSupported().ok()? {
        return None;
    }
    let mut formats = vec![("Off".to_string(), OFF.to_string())];
    for (label, id) in FORMATS {
        // Older Windows builds lack some subtypes; skip those instead of failing.
        let Ok(id) = id() else { continue };
        if cfg.IsSpatialAudioFormatSupported(&id).unwrap_or(false) {
            formats.push((label.to_string(), id.to_string_lossy()));
        }
    }
    let current = cfg.DefaultSpatialAudioFormat().map(|s| s.to_string_lossy()).unwrap_or_default();
    let current = if current.is_empty() { OFF.to_string() } else { current };
    Some(SpatialState { formats, current })
}

/// Sets the spatial format of an output device; OFF turns it off.
pub fn set(endpoint: &str, format: &str) -> Result<(), String> {
    let cfg = config(endpoint).map_err(|e| e.message())?;
    let result = cfg.SetDefaultSpatialAudioFormatAsync(&HSTRING::from(format)).and_then(|op| op.join());
    let status = result.and_then(|r| r.Status()).map_err(|e| e.message())?;
    if status == SetDefaultSpatialAudioFormatStatus::Succeeded {
        Ok(())
    } else {
        Err(match status {
            SetDefaultSpatialAudioFormatStatus::AccessDenied => "Windows refused the change.".into(),
            SetDefaultSpatialAudioFormatStatus::LicenseExpired => "The license for this format has expired.".into(),
            SetDefaultSpatialAudioFormatStatus::LicenseNotValidForAudioEndpoint => {
                "This format isn't licensed for this device.".into()
            }
            SetDefaultSpatialAudioFormatStatus::NotSupportedOnAudioEndpoint => "This device doesn't support it.".into(),
            other => format!("Windows returned status {}.", other.0),
        })
    }
}

#[cfg(test)]
mod tests {
    /// Reads the real default device. Run with: cargo test spatial -- --ignored --nocapture
    #[test]
    #[ignore]
    fn print_spatial_state() {
        let id = windows::Media::Devices::MediaDevice::GetDefaultAudioRenderId(windows::Media::Devices::AudioDeviceRole::Default).unwrap();
        let endpoint = id.to_string_lossy().split('#').nth(2).unwrap().to_string();
        assert_eq!(super::interface_path(&endpoint).to_lowercase(), id.to_string_lossy().to_lowercase());
        println!("{:?}", super::state(&endpoint));
    }
}
