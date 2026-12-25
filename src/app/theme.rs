//! The themes. Colors are functions because the theme can change while BVM runs; Retro and
//! Frutiger Aero also redraw the widgets' frames and the panel's background.

use crate::config::Theme;
use crate::win;
use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};
use std::sync::RwLock;

type Rgb = [u8; 3];

/// How things are drawn, beyond their colors.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Skin {
    Flat,
    /// Windows 95/98: square, silver, bevelled.
    Retro,
    /// Frutiger Aero: sky, bubbles and glossy glass.
    Aero,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    pub skin: Skin,
    pub light: bool,
    /// Dark, Light and Windows keep egui's own widget grays; the other themes color those too.
    pub tinted: bool,
    bg: Rgb,
    text: Rgb,
    text_dim: Rgb,
    track: Rgb,
    accent: Rgb,
    danger: Rgb,
}

const fn look(light: bool, bg: Rgb, text: Rgb, text_dim: Rgb, track: Rgb, accent: Rgb) -> Look {
    let danger = if light { [205, 60, 50] } else { [255, 122, 110] };
    Look { skin: Skin::Flat, light, tinted: true, bg, text, text_dim, track, accent, danger }
}

const DARK: Look = Look { tinted: false, ..look(false, [28, 28, 32], [222, 222, 228], [141, 141, 150], [46, 46, 53], [63, 169, 245]) };
const LIGHT: Look = Look { tinted: false, ..look(true, [232, 233, 238], [28, 28, 34], [92, 92, 104], [205, 207, 216], [0, 120, 212]) };
// The muted color is amber here, so it doesn't pass for the red accent.
const RED: Look = Look { danger: [255, 176, 84], ..look(false, [40, 20, 24], [247, 230, 232], [200, 156, 162], [70, 36, 43], [240, 100, 112]) };
const BLUE: Look = look(false, [17, 28, 48], [227, 237, 251], [146, 167, 199], [35, 52, 84], [88, 166, 255]);
const GREEN: Look = look(false, [18, 33, 27], [227, 243, 234], [142, 178, 159], [35, 60, 48], [82, 201, 138]);
const PINK: Look = look(true, [252, 229, 239], [64, 18, 42], [132, 66, 100], [240, 196, 216], [199, 40, 112]);
const PURPLE: Look = look(false, [32, 23, 48], [237, 230, 250], [172, 156, 203], [57, 43, 83], [171, 130, 255]);
const BLACK: Look = look(false, [0, 0, 0], [232, 232, 236], [142, 142, 150], [36, 36, 40], [63, 169, 245]);
const AERO: Look = Look { skin: Skin::Aero, ..look(true, [214, 238, 252], [8, 36, 64], [34, 72, 104], [182, 212, 236], [0, 108, 188]) };
const RETRO: Look =
    Look { skin: Skin::Retro, danger: [170, 0, 0], ..look(true, [192, 192, 192], [0, 0, 0], [56, 56, 56], [255, 255, 255], [0, 0, 128]) };

static LOOK: RwLock<Look> = RwLock::new(DARK);

pub fn current() -> Look {
    *LOOK.read().unwrap()
}

pub fn set(look: Look) {
    *LOOK.write().unwrap() = look;
}

pub fn resolve(theme: Theme) -> Look {
    match theme {
        Theme::Dark => DARK,
        Theme::Light => LIGHT,
        Theme::Windows => {
            let (light, accent) = win::system_theme();
            let base = if light { LIGHT } else { DARK };
            Look { accent: readable(accent.unwrap_or(base.accent), light), ..base }
        }
        Theme::Red => RED,
        Theme::Blue => BLUE,
        Theme::Green => GREEN,
        Theme::Pink => PINK,
        Theme::Purple => PURPLE,
        Theme::Black => BLACK,
        Theme::Aero => AERO,
        Theme::Retro => RETRO,
    }
}

/// A user's accent can be nearly black or nearly white; nudge it so bars stay visible on the background.
fn readable([r, g, b]: Rgb, light: bool) -> Rgb {
    let luma = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
    let (toward, amount) = if light {
        (0.0, ((luma - 150.0) / 105.0).clamp(0.0, 1.0) * 0.5)
    } else {
        (255.0, ((110.0 - luma) / 110.0).clamp(0.0, 1.0) * 0.6)
    };
    let mix = |c: u8| (f32::from(c) + (toward - f32::from(c)) * amount).round() as u8;
    [mix(r), mix(g), mix(b)]
}

fn rgb([r, g, b]: Rgb) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
    Color32::from_rgb(m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2]))
}

pub fn light() -> bool {
    current().light
}

pub fn accent() -> Color32 {
    rgb(current().accent)
}

/// The volume bars; Aero's are the glossy green of its time.
pub fn bar() -> Color32 {
    if current().skin == Skin::Aero { Color32::from_rgb(52, 160, 40) } else { accent() }
}

pub fn bg() -> Color32 {
    rgb(current().bg)
}

pub fn track() -> Color32 {
    rgb(current().track)
}

pub fn text() -> Color32 {
    rgb(current().text)
}

pub fn text_dim() -> Color32 {
    rgb(current().text_dim)
}

pub fn danger() -> Color32 {
    rgb(current().danger)
}

pub fn warning() -> Color32 {
    if light() { Color32::from_rgb(150, 90, 0) } else { Color32::from_rgb(230, 170, 60) }
}

/// Text and strokes that stand out most: white on dark, near-black on light.
pub fn strong() -> Color32 {
    if light() { Color32::from_rgb(10, 10, 14) } else { Color32::WHITE }
}

/// White or near-black, whichever reads on the accent color.
pub fn on_accent() -> Color32 {
    if luminance(current().accent) < 0.37 { Color32::WHITE } else { Color32::from_rgb(16, 16, 20) }
}

fn luminance([r, g, b]: Rgb) -> f32 {
    let lin = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/// A surface written as a dark-theme gray (buttons, tiles, hover fills). Light surfaces are
/// lighter than the background, like cards, and darken a little as they get more prominent.
pub fn shade(dark_gray: u8) -> Color32 {
    let l = current();
    let g = f32::from(dark_gray);
    if l.skin == Skin::Retro {
        if dark_gray <= 44 { rgb(l.bg) } else { Color32::from_rgb(214, 211, 205) }
    } else if l.light {
        let deep = if l.tinted { l.accent } else { [0, 0, 0] };
        mix([255; 3], deep, ((g - 40.0) * 1.1 / 255.0).min(105.0 / 255.0))
    } else if l.tinted {
        mix(l.bg, [255; 3], (g - 20.0) / 235.0)
    } else {
        Color32::from_gray(dark_gray)
    }
}

/// A gray for marks (muted bar, disabled icon) written for the dark theme; light themes get its mirror.
pub fn ink(dark_gray: u8) -> Color32 {
    let l = current();
    if l.skin == Skin::Retro {
        Color32::from_gray(128)
    } else if l.light {
        let deep = if l.tinted { l.text } else { [0, 0, 0] };
        mix([255; 3], deep, f32::from(dark_gray) / 255.0)
    } else if l.tinted {
        shade(dark_gray.saturating_add(12))
    } else {
        Color32::from_gray(dark_gray)
    }
}

/// The faint panel behind a group of rows.
pub fn card() -> Color32 {
    let l = current();
    match l.skin {
        Skin::Retro => Color32::TRANSPARENT,
        Skin::Aero => Color32::from_white_alpha(120),
        Skin::Flat if l.light && l.tinted => Color32::from_white_alpha(130),
        Skin::Flat if l.light => Color32::from_black_alpha(16),
        Skin::Flat => Color32::from_white_alpha(8),
    }
}

pub fn round(radius: u8) -> CornerRadius {
    CornerRadius::same(if current().skin == Skin::Retro { 0 } else { radius })
}

// Retro and Aero widgets get these outline colors; `decorate` finds them and draws the real frame.
const RAISED: Color32 = Color32::from_rgb(128, 128, 129);
const SUNKEN: Color32 = Color32::from_rgb(128, 129, 128);

/// The outline of a button the app paints itself; none in the flat themes.
pub fn edge(pressed: bool) -> Stroke {
    match current().skin {
        Skin::Flat => Stroke::NONE,
        _ => Stroke::new(1.0, if pressed { SUNKEN } else { RAISED }),
    }
}

/// The outline of a card.
pub fn card_edge() -> Stroke {
    match current().skin {
        Skin::Flat => Stroke::NONE,
        Skin::Retro => Stroke::new(1.0, SUNKEN),
        Skin::Aero => Stroke::new(1.0, Color32::from_white_alpha(220)),
    }
}

/// Widget colors and shapes for the themes that need more than the shared setup.
pub fn restyle_visuals(v: &mut egui::Visuals) {
    v.selection.stroke.color = on_accent();
    let l = current();
    if !l.tinted {
        return;
    }
    let w = &mut v.widgets;
    w.noninteractive.fg_stroke.color = text();
    w.noninteractive.bg_stroke = Stroke::new(1.0, if l.skin == Skin::Retro { ink(80) } else { track() });
    w.inactive.fg_stroke.color = text();
    w.open.fg_stroke.color = text();
    w.hovered.fg_stroke.color = strong();
    w.active.fg_stroke.color = strong();
    if l.light {
        w.inactive.bg_stroke = Stroke::new(1.0, shade(96));
    }
    (w.open.weak_bg_fill, w.open.bg_fill) = (shade(62), shade(62));
    w.open.bg_stroke = Stroke::new(1.0, shade(84));
    v.hyperlink_color = accent();
    v.weak_text_color = Some(text_dim());
    v.window_fill = shade(34);
    v.window_stroke = Stroke::new(1.0, shade(84));
    v.extreme_bg_color = if l.light { Color32::WHITE } else { mix(l.bg, [0; 3], 0.35) };
    match l.skin {
        Skin::Flat => {}
        Skin::Retro => {
            for (s, fill, field, stroke) in [
                (&mut w.inactive, rgb(l.bg), Color32::WHITE, RAISED),
                (&mut w.hovered, shade(60), Color32::WHITE, RAISED),
                (&mut w.active, rgb(l.bg), rgb(l.bg), SUNKEN),
                (&mut w.open, rgb(l.bg), Color32::WHITE, SUNKEN),
            ] {
                (s.weak_bg_fill, s.bg_fill, s.bg_stroke) = (fill, field, Stroke::new(1.0, stroke));
                (s.corner_radius, s.expansion) = (CornerRadius::ZERO, 0.0);
            }
            (v.window_corner_radius, v.menu_corner_radius) = (CornerRadius::ZERO, CornerRadius::ZERO);
            (v.window_fill, v.window_stroke) = (rgb(l.bg), Stroke::new(1.0, RAISED));
            (v.popup_shadow, v.window_shadow) = (egui::Shadow::NONE, egui::Shadow::NONE);
        }
        Skin::Aero => {
            for (s, fill, stroke) in [
                (&mut w.inactive, Color32::from_rgb(200, 229, 250), RAISED),
                (&mut w.hovered, Color32::from_rgb(166, 216, 250), RAISED),
                (&mut w.active, Color32::from_rgb(140, 200, 244), SUNKEN),
                (&mut w.open, Color32::from_rgb(166, 216, 250), RAISED),
            ] {
                (s.weak_bg_fill, s.bg_fill, s.bg_stroke) = (fill, Color32::WHITE, Stroke::new(1.0, stroke));
                s.corner_radius = CornerRadius::same(8);
            }
            v.window_fill = Color32::from_rgb(238, 248, 255);
            v.window_stroke = Stroke::new(1.0, Color32::from_rgb(112, 168, 208));
        }
    }
}

/// Retro and Aero use the Windows fonts of their time, with egui's own behind them for missing symbols.
pub fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let file = match current().skin {
        Skin::Flat => return fonts,
        Skin::Retro => "micross.ttf",
        Skin::Aero => "segoeui.ttf",
    };
    let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    let path = std::path::Path::new(&windows).join("Fonts").join(file);
    match std::fs::read(&path) {
        Ok(bytes) => {
            fonts.font_data.insert(file.into(), FontData::from_owned(bytes).into());
            fonts.families.entry(FontFamily::Proportional).or_default().insert(0, file.into());
        }
        Err(e) => crate::log(&format!("reading the theme font {}: {e}", path.display())),
    }
    fonts
}

/// A rectangle with a color per corner: top left, top right, bottom right, bottom left.
fn gradient(r: Rect, colors: [Color32; 4]) -> Shape {
    let mut mesh = egui::Mesh::default();
    for (at, color) in [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()].into_iter().zip(colors) {
        mesh.colored_vertex(at, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    Shape::mesh(mesh)
}

/// The two-pixel 3D border of Windows 95.
fn bevel(r: Rect, sunken: bool) -> Vec<Shape> {
    let gray = Color32::from_gray;
    let [outer_top, outer_bottom, inner_top, inner_bottom] = if sunken {
        [gray(128), gray(255), gray(32), gray(223)]
    } else {
        [gray(255), gray(0), gray(223), gray(128)]
    };
    let mut shapes = Vec::with_capacity(8);
    for (r, top, bottom) in [(r, outer_top, outer_bottom), (r.shrink(1.0), inner_top, inner_bottom)] {
        let line = |min: Pos2, size: Vec2, color| Shape::rect_filled(Rect::from_min_size(min, size), CornerRadius::ZERO, color);
        shapes.push(line(r.min, Vec2::new(r.width(), 1.0), top));
        shapes.push(line(r.min, Vec2::new(1.0, r.height()), top));
        shapes.push(line(Pos2::new(r.left(), r.bottom() - 1.0), Vec2::new(r.width(), 1.0), bottom));
        shapes.push(line(Pos2::new(r.right() - 1.0, r.top()), Vec2::new(1.0, r.height()), bottom));
    }
    shapes
}

/// The white shine over the top half of an Aero surface.
pub fn gloss(r: Rect, radius: CornerRadius, alpha: u8) -> Shape {
    let top = Rect::from_min_max(r.min + Vec2::splat(1.0), Pos2::new(r.right() - 1.0, r.center().y));
    let radius = CornerRadius { nw: radius.nw, ne: radius.ne, sw: 2, se: 2 };
    Shape::rect_filled(top, radius, Color32::from_white_alpha(alpha))
}

fn redraw(shape: &mut Shape, skin: Skin) {
    let framed = match shape {
        Shape::Vec(shapes) => return shapes.iter_mut().for_each(|s| redraw(s, skin)),
        Shape::Rect(r) if r.stroke.color == RAISED || r.stroke.color == SUNKEN => r.clone(),
        _ => return,
    };
    let mut base = framed.clone();
    let mut parts = Vec::new();
    if skin == Skin::Retro {
        base.stroke = Stroke::NONE;
        // A white fill is a text field or checkbox, which Windows 95 draws sunken.
        let sunken = framed.stroke.color == SUNKEN || framed.fill == Color32::WHITE;
        parts.push(Shape::Rect(base));
        parts.extend(bevel(framed.rect, sunken));
    } else {
        base.stroke = Stroke::new(1.0, Color32::from_rgb(96, 154, 198));
        parts.push(Shape::Rect(base));
        if framed.fill != Color32::WHITE {
            // Weaker on dark fills, so their white text stays readable.
            let [r, g, b, _] = framed.fill.to_array();
            let alpha = if luminance([r, g, b]) < 0.37 { 50 } else { 105 };
            parts.push(gloss(framed.rect, framed.corner_radius, alpha));
        }
    }
    *shape = Shape::Vec(parts);
}

/// Call after drawing the panel: turns the marked outlines, popups included, into the skin's frames.
pub fn decorate(ctx: &egui::Context) {
    let skin = current().skin;
    if skin == Skin::Flat {
        return;
    }
    let mut layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    layers.push(egui::LayerId::background());
    ctx.graphics_mut(|graphics| {
        for layer in layers {
            if let Some(list) = graphics.get_mut(layer) {
                for i in 0..list.next_idx().0 {
                    list.mutate_shape(egui::layers::ShapeIdx(i), |c| redraw(&mut c.shape, skin));
                }
            }
        }
    });
}

/// The color the window is cleared to.
pub fn window_fill(opacity: f32) -> Color32 {
    // Aero's sky covers everything; a second layer behind it would make it less see-through than asked.
    if current().skin == Skin::Aero && opacity < 1.0 { Color32::TRANSPARENT } else { bg().gamma_multiply(opacity) }
}

/// Outlines text and line icons in the background color as the background fades, so they stay readable
/// over anything. Those on a solid surface, such as a button, already have a background. Popups are solid.
pub fn outline(ctx: &egui::Context, opacity: f32) {
    if opacity >= 1.0 {
        return;
    }
    let color = bg().gamma_multiply(((1.0 - opacity) * 1.5).min(1.0) * 0.5);
    ctx.graphics_mut(|graphics| {
        let Some(list) = graphics.get_mut(egui::LayerId::background()) else { return };
        let mut solid = Vec::new();
        for i in 0..list.next_idx().0 {
            list.mutate_shape(egui::layers::ShapeIdx(i), |c| outline_shape(&mut c.shape, color, &mut solid));
        }
    });
}

/// `solid` collects the opaque rectangles painted so far.
fn outline_shape(shape: &mut Shape, color: Color32, solid: &mut Vec<Rect>) {
    let mut halo = match shape {
        Shape::Vec(shapes) => return shapes.iter_mut().for_each(|s| outline_shape(s, color, solid)),
        Shape::Rect(r) => {
            if r.fill.is_opaque() {
                solid.push(r.rect);
            }
            return;
        }
        Shape::Text(t) => {
            let mut t = t.clone();
            t.override_text_color = Some(color);
            Shape::Text(t)
        }
        Shape::Path(_) | Shape::LineSegment { .. } => {
            let mut s = shape.clone();
            egui::epaint::shape_transform::adjust_colors(&mut s, move |c| {
                if *c != Color32::TRANSPARENT {
                    *c = color;
                }
            });
            s
        }
        _ => return,
    };
    let area = shape.visual_bounding_rect();
    let separator = !matches!(shape, Shape::Text(_)) && area.width() > 60.0;
    if separator || !area.is_finite() || solid.iter().any(|r| r.contains(area.center())) {
        return;
    }
    let mut parts = Vec::with_capacity(9);
    let mut at = Vec2::ZERO;
    for (x, y) in [(-1.0, -1.0), (0.0, -1.0), (1.0, -1.0), (-1.0, 0.0), (1.0, 0.0), (-1.0, 1.0), (0.0, 1.0), (1.0, 1.0)] {
        let to = Vec2::new(x, y);
        halo.translate(to - at);
        at = to;
        parts.push(halo.clone());
    }
    parts.push(std::mem::replace(shape, Shape::Noop));
    *shape = Shape::Vec(parts);
}

/// What lies behind everything: Retro's window border, Aero's sky, meadow and bubbles.
pub fn backdrop(p: &egui::Painter, area: Rect, opacity: f32) {
    match current().skin {
        Skin::Flat => {}
        Skin::Retro => p.extend(bevel(area, false)),
        Skin::Aero => {
            let mut p = p.clone();
            p.multiply_opacity(opacity);
            let sky = Color32::from_rgb(150, 205, 248);
            let haze = Color32::from_rgb(236, 249, 255);
            let meadow = Color32::from_rgb(186, 230, 160);
            let split = area.top() + area.height() * 0.45;
            let upper = Rect::from_min_max(area.min, Pos2::new(area.right(), split));
            let lower = Rect::from_min_max(Pos2::new(area.left(), split), area.max);
            p.add(gradient(upper, [sky, sky, haze, haze]));
            p.add(gradient(lower, [haze, haze, meadow, meadow]));
            let shine = Rect::from_min_size(area.min, Vec2::new(area.width(), 46.0));
            let (lit, clear) = (Color32::from_white_alpha(120), Color32::TRANSPARENT);
            p.add(gradient(shine, [lit, lit, clear, clear]));
            for (x, y, r) in [(0.87, 0.13, 36.0), (0.08, 0.58, 24.0), (0.72, 0.74, 15.0), (0.95, 0.47, 10.0), (0.36, 0.93, 30.0)] {
                let c = area.min + Vec2::new(area.width() * x, area.height() * y);
                p.circle(c, r, Color32::from_white_alpha(45), Stroke::new(1.2, Color32::from_white_alpha(170)));
                p.circle_filled(c - Vec2::splat(r * 0.42), r * 0.17, Color32::from_white_alpha(220));
            }
        }
    }
}

/// Retro's blue title bar, taking its own room above the header.
pub fn title_bar(ui: &mut egui::Ui, width: f32) {
    if current().skin != Skin::Retro {
        return;
    }
    let bar = Rect::from_min_size(Pos2::new(3.0, 3.0), Vec2::new(width - 6.0, 20.0));
    let (navy, sky) = (Color32::from_rgb(0, 0, 128), Color32::from_rgb(16, 132, 208));
    // Marks the area as solid for `outline`.
    ui.painter().rect_filled(bar, CornerRadius::ZERO, navy);
    ui.painter().add(gradient(bar, [navy, sky, sky, navy]));
    let at = bar.left_center() + Vec2::new(6.0, 0.0);
    ui.painter().text(at, egui::Align2::LEFT_CENTER, crate::TITLE, egui::FontId::proportional(12.5), Color32::WHITE);
    ui.add_space(16.0);
}

/// A slider's handle in the current skin.
pub fn handle(p: &egui::Painter, r: Rect) {
    match current().skin {
        Skin::Flat => {
            p.rect_filled(r, CornerRadius::same(2), strong());
        }
        Skin::Retro => {
            let r = r.expand2(Vec2::new(2.5, 0.0));
            p.rect_filled(r, CornerRadius::ZERO, bg());
            p.extend(bevel(r, false));
        }
        Skin::Aero => {
            let r = r.expand2(Vec2::new(2.5, 0.0));
            let radius = CornerRadius::same(4);
            p.rect(r, radius, Color32::from_rgb(226, 242, 253), Stroke::new(1.0, Color32::from_rgb(52, 110, 158)), StrokeKind::Inside);
            p.add(gloss(r, radius, 105));
        }
    }
}

/// Retro's sunken groove with the level in separate blocks, like its progress bars.
pub fn retro_bar(p: &egui::Painter, groove: Rect, fill: f32, live: f32, muted: bool) {
    p.rect_filled(groove, CornerRadius::ZERO, Color32::WHITE);
    let inner = groove.shrink(2.0);
    let dim = if muted { Color32::from_gray(160) } else { Color32::from_rgb(150, 158, 214) };
    let bright = accent();
    let mut x = inner.left();
    while x < inner.left() + inner.width() * fill {
        let block = Rect::from_min_max(Pos2::new(x, inner.top()), Pos2::new((x + 5.0).min(inner.right()), inner.bottom()));
        let playing = !muted && x < inner.left() + inner.width() * fill * live;
        p.rect_filled(block, CornerRadius::ZERO, if playing { bright } else { dim });
        x += 7.0;
    }
    p.extend(bevel(groove, true));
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

    /// WCAG contrast ratio.
    fn contrast(a: Rgb, b: Rgb) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_theme_is_readable() {
        for theme in Theme::ALL.into_iter().filter(|&t| t != Theme::Windows) {
            let l = resolve(theme);
            assert!(contrast(l.text, l.bg) >= 7.0, "{theme:?} text");
            assert!(contrast(l.text_dim, l.bg) >= 4.5, "{theme:?} dim text");
            assert!(contrast(l.accent, l.bg) >= 3.0, "{theme:?} accent");
            let on = if luminance(l.accent) < 0.37 { [255; 3] } else { [16, 16, 20] };
            assert!(contrast(on, l.accent) >= 2.5, "{theme:?} text on accent");
        }
    }
}
