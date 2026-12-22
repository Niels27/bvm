//! The colors: dark, light, or following Windows. They are functions because the theme can change
//! while BVM runs.

use crate::config::Theme;
use crate::win;
use eframe::egui::Color32;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// What the colors are built from: light or dark, and the accent for bars, icons and links.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    pub light: bool,
    pub accent: [u8; 3],
}

static LIGHT: AtomicBool = AtomicBool::new(false);
static ACCENT: AtomicU32 = AtomicU32::new(0x3F_A9_F5);

pub fn current() -> Look {
    let a = ACCENT.load(Ordering::Relaxed);
    Look { light: LIGHT.load(Ordering::Relaxed), accent: [(a >> 16) as u8, (a >> 8) as u8, a as u8] }
}

pub fn set(look: Look) {
    LIGHT.store(look.light, Ordering::Relaxed);
    let [r, g, b] = look.accent;
    ACCENT.store(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b), Ordering::Relaxed);
}

pub fn resolve(theme: Theme) -> Look {
    match theme {
        Theme::Dark => Look { light: false, accent: [63, 169, 245] },
        Theme::Light => Look { light: true, accent: [0, 120, 212] },
        Theme::Windows => {
            let (light, accent) = win::system_theme();
            let accent = accent.unwrap_or(if light { [0, 120, 212] } else { [63, 169, 245] });
            Look { light, accent: readable(accent, light) }
        }
    }
}

/// A user's accent can be nearly black or nearly white; nudge it so bars stay visible on the background.
fn readable([r, g, b]: [u8; 3], light: bool) -> [u8; 3] {
    let luma = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
    let (toward, amount) = if light {
        (0.0, ((luma - 150.0) / 105.0).clamp(0.0, 1.0) * 0.5)
    } else {
        (255.0, ((110.0 - luma) / 110.0).clamp(0.0, 1.0) * 0.6)
    };
    let mix = |c: u8| (f32::from(c) + (toward - f32::from(c)) * amount).round() as u8;
    [mix(r), mix(g), mix(b)]
}

pub fn light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

fn pick(dark: Color32, light_theme: Color32) -> Color32 {
    if light() { light_theme } else { dark }
}

pub fn accent() -> Color32 {
    let [r, g, b] = current().accent;
    Color32::from_rgb(r, g, b)
}

pub fn bg() -> Color32 {
    pick(Color32::from_rgb(28, 28, 32), Color32::from_rgb(232, 233, 238))
}

pub fn track() -> Color32 {
    pick(Color32::from_rgb(46, 46, 53), Color32::from_rgb(205, 207, 216))
}

pub fn text() -> Color32 {
    pick(Color32::from_rgb(222, 222, 228), Color32::from_rgb(28, 28, 34))
}

pub fn text_dim() -> Color32 {
    pick(Color32::from_rgb(141, 141, 150), Color32::from_rgb(92, 92, 104))
}

pub fn danger() -> Color32 {
    pick(Color32::from_rgb(255, 122, 110), Color32::from_rgb(205, 60, 50))
}

/// Text and strokes that stand out most: white on dark, near-black on light.
pub fn strong() -> Color32 {
    pick(Color32::WHITE, Color32::from_rgb(10, 10, 14))
}

/// A surface gray written for the dark theme (buttons, tiles, hover fills). Light surfaces are
/// lighter than the background, like cards, and darken a little as they get more prominent.
pub fn shade(dark_gray: u8) -> Color32 {
    if light() {
        Color32::from_gray((255.0 - (f32::from(dark_gray) - 40.0) * 1.1).clamp(150.0, 255.0) as u8)
    } else {
        Color32::from_gray(dark_gray)
    }
}

/// A gray for marks (muted bar, disabled icon) written for the dark theme; the light theme gets its mirror.
pub fn ink(dark_gray: u8) -> Color32 {
    Color32::from_gray(if light() { 255 - dark_gray } else { dark_gray })
}

/// The faint panel behind a group of rows.
pub fn card() -> Color32 {
    pick(Color32::from_white_alpha(8), Color32::from_black_alpha(16))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extreme_accents_are_nudged_and_good_ones_kept() {
        assert_eq!(readable([63, 169, 245], false), [63, 169, 245]);
        assert!(readable([0, 0, 40], false)[2] > 40);
        assert_eq!(readable([0, 120, 212], true), [0, 120, 212]);
        assert!(readable([250, 250, 120], true)[0] < 250);
    }
}
