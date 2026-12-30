//! What the window is made of: one pane of glass, lighter panels on it, and dials that glow.
use crate::config::{Shade, TEAL};
use egui::{self, *};
use std::{cell::Cell, f32::consts::PI};

#[derive(Clone, Copy)]
pub struct Look {
    pub dark: bool,
    pane: [Color32; 2],
    /// How solid the pane is over the blurred desktop.
    solid: f32,
    panel: Color32,
    edge: Color32,
    shadow: Color32,
    /// Fields and tracks, something the pointer is on, and something that is picked.
    pub field: Color32,
    pub hover: Color32,
    pub pick: Color32,
    pub pick_edge: Color32,
    pub line: Color32,
    pub ink: Color32,
    pub sub: Color32,
    /// The accent for lines and small marks, and for the glow around the dials.
    pub accent: Color32,
    pub glow: Color32,
    pub warm: Color32,
    /// The one button that acts at once.
    pub main: [Color32; 2],
    /// The inside of a dial, and what is written there.
    pool: Color32,
    pub on_pool: Color32,
    pub sub_on_pool: Color32,
}

const HOT: Color32 = Color32::from_rgb(255, 146, 64);

thread_local! {
    static NOW: Cell<Look> = Cell::new(Look::new(Shade::Dark, TEAL, None));
    static GLOW: Cell<TextureId> = const { Cell::new(TextureId::Managed(0)) };
}

pub fn look() -> Look {
    NOW.get()
}

fn light_of(c: Color32) -> f32 {
    let f = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}
/// How well two colors can be told apart: 1 is not at all, 21 is black on white.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (light_of(a), light_of(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The same color with more life in it, as light has.
fn vivid(c: [u8; 3]) -> Color32 {
    let mut h = ecolor::Hsva::from_srgb(c);
    if h.s > 0.08 {
        h.s = h.s.max(0.66);
    }
    h.v = h.v.max(0.95);
    h.into()
}
fn deeper(c: [u8; 3], on: Color32, enough: f32) -> Color32 {
    let mut h = ecolor::Hsva::from_srgb(c);
    if h.s > 0.08 {
        h.s = h.s.max(0.7);
    }
    while contrast(h.into(), on) < enough && h.v > 0.05 {
        h.v *= 0.95;
    }
    h.into()
}
fn lighter(c: [u8; 3], on: Color32, enough: f32) -> Color32 {
    let mut c = Color32::from_rgb(c[0], c[1], c[2]);
    while contrast(c, on) < enough {
        c = c.lerp_to_gamma(Color32::WHITE, 0.1);
    }
    c
}

impl Look {
    /// `transparency` is None when nothing shows through the window.
    pub fn new(shade: Shade, accent: [u8; 3], transparency: Option<u8>) -> Self {
        let rgb = Color32::from_rgb;
        let (white, black) = (Color32::from_white_alpha, Color32::from_black_alpha);
        let navy = |a| Color32::from_rgba_unmultiplied(24, 38, 74, a);
        let clear = transparency.map_or(0.0, |t| t.min(100) as f32 / 100.0);
        match shade {
            Shade::Dark => Self {
                dark: true,
                pane: [rgb(19, 24, 33), rgb(10, 13, 19)],
                solid: if transparency.is_some() { 0.98 - clear * 0.66 } else { 1.0 },
                panel: white(11),
                edge: white(24),
                shadow: Color32::TRANSPARENT,
                field: black(72),
                hover: white(12),
                pick: white(26),
                pick_edge: white(34),
                line: white(18),
                ink: rgb(240, 244, 250),
                sub: rgb(170, 179, 194),
                accent: lighter(accent, rgb(24, 29, 38), 7.0),
                glow: vivid(accent),
                warm: rgb(255, 178, 104),
                main: [rgb(236, 241, 249), rgb(16, 21, 32)],
                pool: rgb(3, 4, 7),
                on_pool: rgb(246, 248, 252),
                sub_on_pool: rgb(158, 166, 182),
            },
            Shade::Light => Self {
                dark: false,
                pane: [rgb(226, 234, 242), rgb(211, 222, 233)],
                solid: if transparency.is_some() { 0.98 - clear * 0.3 } else { 1.0 },
                panel: white(118),
                edge: white(190),
                shadow: navy(20),
                field: navy(20),
                hover: white(80),
                pick: white(180),
                pick_edge: white(230),
                line: navy(26),
                ink: rgb(17, 22, 42),
                sub: rgb(71, 82, 104),
                accent: deeper(accent, rgb(226, 234, 242), 3.6),
                // At full strength it would look like neon on light glass.
                glow: vivid(accent).lerp_to_gamma(deeper(accent, rgb(226, 234, 242), 3.6), 0.22),
                warm: rgb(166, 72, 6),
                main: [rgb(20, 26, 50), rgb(246, 248, 252)],
                pool: rgb(229, 234, 241),
                on_pool: rgb(17, 22, 42),
                sub_on_pool: rgb(80, 91, 113),
            },
        }
    }

    /// Makes this the look of everything drawn from now on.
    pub fn wear(self, ctx: &Context) {
        NOW.set(self);
        ctx.set_theme(if self.dark { egui::Theme::Dark } else { egui::Theme::Light });
        ctx.all_styles_mut(|s| {
            let v = &mut s.visuals;
            v.dark_mode = self.dark;
            v.override_text_color = Some(self.ink);
            let base = if self.dark { Color32::from_rgb(28, 34, 45) } else { Color32::from_rgb(240, 245, 250) };
            v.window_fill = base;
            v.panel_fill = base;
            v.window_stroke = Stroke::new(1.0, self.edge);
            v.window_corner_radius = 12.into();
            v.menu_corner_radius = 12.into();
            v.popup_shadow = Shadow { offset: [0, 8], blur: 26, spread: 0, color: Color32::from_black_alpha(if self.dark { 120 } else { 34 }) };
            v.text_cursor.stroke = Stroke::new(1.5, self.ink);
            v.extreme_bg_color = self.field;
            v.selection.bg_fill = self.accent.gamma_multiply(0.3);
            v.selection.stroke = Stroke::new(1.0, self.ink);
            for (w, fill) in [(&mut v.widgets.inactive, Color32::TRANSPARENT), (&mut v.widgets.hovered, self.line), (&mut v.widgets.active, self.line), (&mut v.widgets.open, self.line)] {
                w.corner_radius = 8.into();
                w.bg_stroke = Stroke::NONE;
                w.fg_stroke = Stroke::new(1.4, self.ink);
                w.weak_bg_fill = fill;
                w.bg_fill = fill;
            }
        });
    }

    /// The pane everything lies on.
    pub fn pane(&self, p: &Painter, all: Rect) {
        let mut m = Mesh::default();
        for (at, c) in [(all.left_top(), 0), (all.right_top(), 0), (all.right_bottom(), 1), (all.left_bottom(), 1)] {
            m.colored_vertex(at, self.pane[c].gamma_multiply(self.solid));
        }
        m.add_triangle(0, 1, 2);
        m.add_triangle(0, 2, 3);
        p.add(m);
    }

    /// A lighter piece of glass on the pane.
    pub fn panel(&self, p: &Painter, r: Rect) {
        let mut shapes = vec![];
        self.panel_shapes(r, &mut shapes);
        p.extend(shapes);
    }
    pub fn panel_shapes(&self, r: Rect, to: &mut Vec<Shape>) {
        if self.shadow != Color32::TRANSPARENT {
            to.push(Shadow { offset: [0, 5], blur: 22, spread: 0, color: self.shadow }.as_shape(r, 18).into());
        }
        to.push(epaint::RectShape::new(r, 18.0, self.panel, Stroke::new(1.0, self.edge), StrokeKind::Inside).into());
    }

    /// What is picked: in the menu, in a list or in a row of choices.
    pub fn picked(&self, p: &Painter, r: Rect, radius: f32) {
        p.rect(r, radius, self.pick, Stroke::new(1.0, self.pick_edge), StrokeKind::Inside);
    }

    pub fn focus(&self, p: &Painter, r: Rect, radius: f32) {
        p.rect_stroke(r.expand(2.0), radius + 2.0, Stroke::new(1.6, self.accent), StrokeKind::Outside);
    }
}

// --- The glow. Three soft pictures, tinted and turned as needed. ---

const SIDE: usize = 256;
/// How much of a picture's half the black inside of the dial takes.
const DISC: f32 = 0.56;

fn picture() -> ColorImage {
    let half = SIDE as f32 / 2.0;
    let mut pixels = vec![Color32::TRANSPARENT; SIDE * 3 * SIDE];
    for (i, out) in pixels.iter_mut().enumerate() {
        let (x, y) = (i % (SIDE * 3), i / (SIDE * 3));
        let v = vec2((x % SIDE) as f32 + 0.5 - half, y as f32 + 0.5 - half) / half;
        let (r, toward) = (v.length(), v.normalized().x);
        // Distance from the rim, in parts of the disc's radius.
        let d = r / DISC - 1.0;
        let fade = ((1.0 - r) / 0.25).clamp(0.0, 1.0);
        let out_of = |a: f32, b: f32| (-d.max(0.0) / a).exp() * b;
        // Bright on the right, gone on the left.
        let side = ((1.0 + toward) / 2.0).powf(2.6);
        let a = match x / SIDE {
            0 => (out_of(0.05, 0.4) + out_of(0.24, 0.42)) * fade,
            1 => (out_of(0.09, 0.62) + out_of(0.33, 0.38)) * fade * side,
            _ if d < 0.0 => ((d / 0.06).exp() * 0.5 + (d / 0.27).exp() * 0.42) * side,
            _ => 0.0,
        };
        // A little noise keeps wide fades from showing steps on a dark screen.
        let noise = (((x * 73_856_093) ^ (y * 19_349_663)) % 997) as f32 / 997.0;
        *out = Color32::from_white_alpha((a * 255.0 + noise) as u8);
    }
    ColorImage::new([SIDE * 3, SIDE], pixels)
}

/// Call once at the start and keep what it returns.
pub fn prepare(ctx: &Context) -> TextureHandle {
    let t = ctx.load_texture("glow", picture(), TextureOptions::LINEAR);
    GLOW.set(t.id());
    t
}

/// Puts one of the pictures around a disc, turned so that its bright side looks toward `angle`.
fn glow(p: &Painter, c: Pos2, radius: f32, which: usize, angle: f32, tint: Color32) {
    let half = radius / DISC;
    let turn = emath::Rot2::from_angle(angle);
    let mut m = Mesh::with_texture(GLOW.get());
    // Half a pixel in, so the neighbor doesn't shine through.
    let inset = 0.5 / SIDE as f32;
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0f32)] {
        let u = ((x + 1.0) / 2.0f32).clamp(inset, 1.0 - inset);
        m.vertices.push(epaint::Vertex { pos: c + turn * vec2(x, y) * half, uv: pos2((which as f32 + u) / 3.0, (y + 1.0) / 2.0), color: tint });
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(m);
}

/// A thin arc whose color changes along the way.
fn arc(p: &Painter, c: Pos2, radius: f32, width: f32, from: f32, to: f32, color: impl Fn(f32) -> Color32) {
    let n = ((to - from).abs() * radius / 5.0).ceil().max(2.0) as u32;
    let soft = 0.9 / p.pixels_per_point();
    let mut m = Mesh::default();
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let (d, color) = (Vec2::angled(egui::lerp(from..=to, t)), color(t));
        for (r, color) in [(-width / 2.0 - soft, Color32::TRANSPARENT), (-width / 2.0, color), (width / 2.0, color), (width / 2.0 + soft, Color32::TRANSPARENT)] {
            m.colored_vertex(c + d * (radius + r), color);
        }
        if i > 0 {
            for k in 0..3 {
                let a = (i - 1) * 4 + k;
                m.add_triangle(a, a + 1, a + 5);
                m.add_triangle(a, a + 5, a + 4);
            }
        }
    }
    p.add(m);
}

/// Where the arc around a dial starts, and how far it goes. The gap at the bottom is for its name.
const START: f32 = 0.75 * PI;
const SWEEP: f32 = 1.5 * PI;

/// A pool, black or white as the theme is, with light around it. The light gathers where the value is.
/// `value` goes from 0 to 1. Takes about 1.25 times the radius on each side, and the glow a little more.
pub fn dial(p: &Painter, c: Pos2, radius: f32, value: f32, hot: bool) {
    let l = look();
    let value = value.clamp(0.0, 1.0);
    let at = START + SWEEP * value;
    let light = if hot { HOT } else { l.glow };
    let strong = 0.5 + 0.5 * value;
    // Light doesn't show on light glass, so there it is a colored shine instead.
    let (all, side, inside, rim) = if l.dark { (0.42, 1.0, 0.55, light.lerp_to_gamma(Color32::WHITE, 0.55)) } else { (0.6, 1.0, 0.62, light) };
    glow(p, c, radius, 0, 0.0, light.gamma_multiply(all * strong));
    glow(p, c, radius, 1, at, light.gamma_multiply(side * strong));
    p.circle_filled(c, radius, l.pool);
    glow(p, c, radius, 2, at, light.gamma_multiply(inside * strong));
    glow(p, c, radius, 2, at + PI, light.gamma_multiply(0.16));
    // The rim catches the light too.
    arc(p, c, radius, 1.4, at - PI, at + PI, |t| rim.gamma_multiply(0.1 + 0.9 * (1.0 - (t * 2.0 - 1.0).abs()).powi(3)));

    let far = radius * 1.2;
    let end = l.on_pool;
    arc(p, c, far, 1.1, START, START + SWEEP, |_| end.gamma_multiply(0.2));
    if value > 0.004 {
        arc(p, c, far, 2.2, START, at, |t| end.gamma_multiply(0.12 + 0.88 * t));
    }
    // The hand reaches from the arc into the pool.
    let d = Vec2::angled(at);
    p.line_segment([c + d * far, c + d * radius * 0.8], Stroke::new(1.5, end));
    p.circle_filled(c + d * far, 3.4, end);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_can_be_read_in_both_themes() {
        let accents = [TEAL, [0xa3, 0xbc, 0xff], [0xff, 0xc5, 0x8a], [0, 0, 0], [255, 255, 255], [120, 0, 0]];
        let over = |below: Color32, tint: Color32| {
            let k = 1.0 - tint.a() as f32 / 255.0;
            let mix = |b: u8, t: u8| (b as f32 * k + t as f32).min(255.0) as u8;
            Color32::from_rgb(mix(below.r(), tint.r()), mix(below.g(), tint.g()), mix(below.b(), tint.b()))
        };
        for shade in [Shade::Dark, Shade::Light] {
            for accent in accents {
                // As solid as it gets, and as clear as it gets over a desktop that suits the theme least.
                for (clear, desktop, big, small) in [(None, 0, 7.0, 4.5), (Some(67), if shade == Shade::Dark { 120 } else { 60 }, 5.0, 3.0)] {
                    let l = Look::new(shade, accent, clear);
                    for pane in l.pane {
                        let pane = over(Color32::from_gray(desktop), pane.gamma_multiply(l.solid));
                        for on in [pane, over(pane, l.panel)] {
                            assert!(contrast(l.ink, on) >= big, "{shade:?} text {} on {on:?}", contrast(l.ink, on));
                            assert!(contrast(l.sub, on) >= small, "{shade:?} small text {} on {on:?}", contrast(l.sub, on));
                            if clear.is_none() {
                                assert!(contrast(l.accent, on) >= 3.0, "{shade:?} {accent:?} {}", contrast(l.accent, on));
                                assert!(contrast(l.warm, on) >= 4.0, "{shade:?} warm {}", contrast(l.warm, on));
                            }
                        }
                    }
                }
            }
        }
    }
}
