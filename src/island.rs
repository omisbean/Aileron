//! The notification: a small island, as black as the screen gets, growing out of its right edge.
//! Drawn by the processor into a picture that Windows then shows, so nothing is kept around for it.
use crate::{config::{Config, Mode}, icons};
use ab_glyph_rasterizer::{Point, Rasterizer, point};
use skrifa::{FontRef, GlyphId, MetadataProvider, instance::{LocationRef, Size}, outline::{DrawSettings, OutlinePen}};
use std::f32::consts::{PI, TAU};

const WHITE: [u8; 3] = [244, 245, 247];
const GREY: [u8; 3] = [178, 181, 189];
const AMBER: [u8; 3] = [255, 190, 120];
const TRACK: [u8; 3] = [46, 47, 52];
const DIM: [u8; 3] = [34, 35, 39];
const INK: [u8; 3] = [10, 13, 20];

/// Stands for the app's own logo, which keeps its colors.
const LOGO: &str = "logo";

/// How a line shines.
#[derive(Clone, Copy, PartialEq)]
enum Light {
    Off,
    /// The same all along.
    Even,
    /// Out of the dark, up to where it ends.
    Rising,
}

/// What the ring around the icon shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Ring {
    #[default]
    Empty,
    /// How far it is filled, from 0 to 1.
    Filled(f32),
    /// Which of how many is on.
    Step(usize, usize),
    /// How many of how many are lit, counted from the start.
    Bars(usize, usize),
    /// Something that is only ever on or off: a lit disc instead of a ring.
    Lamp(bool),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Say {
    pub icon: String,
    pub ring: Ring,
    pub color: [u8; 3],
    pub title: String,
    /// What the user has to do, in a word.
    pub todo: &'static str,
    /// Something went wrong. Makes the island wide enough to read this.
    pub trouble: String,
}

impl Say {
    pub fn mode(cfg: &Config, m: &Mode, restart: bool) -> Self {
        let at = cfg.modes.iter().position(|o| o.id == m.id).unwrap_or(0);
        Self { icon: m.icon.clone(), ring: Ring::Step(at, cfg.modes.len()), color: glowing(cfg.settings.accent), title: m.name.clone(), todo: if restart { "Restart" } else { "" }, ..Default::default() }
    }
    pub fn fans(cfg: &Config, id: u32) -> Self {
        let (part, name) = cfg.curve(id).map_or((0.0, ""), |c| (effort(c), &c.name));
        Self { icon: "fan".into(), ring: Ring::Filled(part), color: glowing(cfg.settings.accent), title: name.into(), ..Default::default() }
    }
    /// Something that is only ever on or off.
    fn lamp(icon: &str, on: bool, title: &str, accent: [u8; 3]) -> Self {
        Self { icon: icon.into(), ring: Ring::Lamp(on), color: glowing(accent), title: title.into(), ..Default::default() }
    }
    /// Something with a level, in percent.
    fn level(icon: &str, part: u8, accent: [u8; 3]) -> Self {
        Self { icon: icon.into(), ring: Ring::Filled(part as f32 / 100.0), color: glowing(accent), title: format!("{part}%"), ..Default::default() }
    }
    pub fn wifi(on: bool, accent: [u8; 3]) -> Self {
        Self::lamp(if on { "wifi" } else { "nowifi" }, on, if on { "Wi-Fi on" } else { "Wi-Fi off" }, accent)
    }
    pub fn touchpad(on: bool, accent: [u8; 3]) -> Self {
        Self::lamp("pad", on, if on { "Touchpad on" } else { "Touchpad off" }, accent)
    }
    pub fn airplane(on: bool, accent: [u8; 3]) -> Self {
        Self::lamp("plane", on, if on { "Airplane mode on" } else { "Airplane mode off" }, accent)
    }
    pub fn volume(part: u8, muted: bool, accent: [u8; 3]) -> Self {
        if muted { Self::lamp("mute", false, "Muted", accent) } else { Self::level(if part < 50 { "voldn" } else { "volup" }, part, accent) }
    }
    pub fn brightness(part: u8, accent: [u8; 3]) -> Self {
        Self::level(if part < 50 { "dim" } else { "sun" }, part, accent)
    }
    /// The light under the keys.
    pub fn backlight(step: u8, accent: [u8; 3]) -> Self {
        let title = ["Off", "Low", "Medium", "Bright"][step.min(3) as usize];
        Self { icon: "keys".into(), ring: Ring::Bars(step as usize, 3), color: glowing(accent), title: title.into(), ..Default::default() }
    }
    pub fn dashboard(accent: [u8; 3]) -> Self {
        Self::lamp("dash", true, "Dashboard", accent)
    }
    /// The window is gone, the rest of the app isn't.
    pub fn in_tray(accent: [u8; 3]) -> Self {
        Self { icon: LOGO.into(), color: glowing(accent), title: "Still in tray".into(), ..Default::default() }
    }
    pub fn failed(why: String) -> Self {
        Self { icon: "warn".into(), color: AMBER, title: "That didn't work".into(), trouble: why, ..Default::default() }
    }
    /// For the log.
    pub fn brief(&self) -> String {
        [self.title.as_str(), self.todo, &self.trouble].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(", ")
    }
    /// How long it stays, in milliseconds. Text takes longer to read.
    pub fn time(&self) -> u32 {
        match (self.trouble.chars().count() as u32, self.todo) {
            (0, "") => 1800,
            (0, _) => 3500,
            (n, _) => (2600 + 30 * n).min(7000),
        }
    }
    /// A click on it leads to the window, where there is something to do about it. Otherwise it only goes away.
    pub fn opens(&self) -> bool {
        !self.todo.is_empty() || !self.trouble.is_empty()
    }
}

/// How hard a curve works the fans while the laptop is busy.
fn effort(c: &crate::config::Curve) -> f32 {
    (50..=90).step_by(5).map(|t| c.duty_at(t as f32)).sum::<f32>() / 900.0
}

/// Lightens a color until it glows on black.
fn glowing(c: [u8; 3]) -> [u8; 3] {
    let mut c = c.map(|v| v as f32);
    while c[0] * 0.21 + c[1] * 0.72 + c[2] * 0.07 < 150.0 {
        c = c.map(|v| v + (255.0 - v) * 0.12);
    }
    c.map(|v| v as u8)
}

/// Pixels as Windows wants them: blue, green, red, opacity, with the colors already dimmed by the opacity.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
    /// A click opens the window.
    pub opens: bool,
}

impl Picture {
    fn put(&mut self, x: usize, y: usize, c: [u8; 3], a: f32) {
        let a = a.clamp(0.0, 1.0);
        if a > 0.0 {
            let p = &mut self.pixels[(y * self.width + x) * 4..][..4];
            for (o, new) in p.iter_mut().zip([c[2], c[1], c[0], 255]) {
                *o = (new as f32 * a + *o as f32 * (1.0 - a) + 0.5) as u8;
            }
        }
    }
    /// Paints what is inside a shape, given the distance to its edge. Only looks at the box around it.
    fn shape(&mut self, around: [f32; 4], c: [u8; 3], edge: impl Fn(f32, f32) -> f32) {
        let (x0, y0) = (around[0].floor().max(0.0) as usize, around[1].floor().max(0.0) as usize);
        let (x1, y1) = ((around[2].ceil().max(0.0) as usize).min(self.width), (around[3].ceil().max(0.0) as usize).min(self.height));
        for y in y0..y1 {
            for x in x0..x1 {
                self.put(x, y, c, 0.5 - edge(x as f32 + 0.5, y as f32 + 0.5));
            }
        }
    }
    /// A thin line with round ends along a circle, like the ones on the dials. Angles go clockwise from the top.
    fn arc(&mut self, (x, y, radius, width): (f32, f32, f32, f32), from: f32, to: f32, c: [u8; 3], light: Light) {
        let (half, middle) = ((to - from) / 2.0, (to + from) / 2.0);
        let end = (radius * half.sin(), -radius * half.cos());
        let lit = light != Light::Off;
        // Its light reaches this far.
        let reach = if lit { width * 3.6 } else { 0.0 };
        // Negative before the middle, positive after it.
        let along = |px: f32, py: f32| ((px - x).atan2(y - py) - middle + PI).rem_euclid(TAU) - PI;
        let away = |px: f32, py: f32| {
            let (r, off) = ((px - x).hypot(py - y), along(px, py).abs());
            if off <= half { (r - radius).abs() } else { (r * off.sin() - end.0).hypot(-r * off.cos() - end.1) }
        };
        let out = radius + width + reach;
        for py in (y - out).max(0.0) as usize..((y + out).ceil() as usize).min(self.height) {
            for px in (x - out).max(0.0) as usize..((x + out).ceil() as usize).min(self.width) {
                let (fx, fy) = (px as f32 + 0.5, py as f32 + 0.5);
                let d = away(fx, fy);
                if d > reach + width {
                    continue;
                }
                let shine = if light == Light::Rising { 0.45 + 0.55 * ((along(fx, fy) + half) / (2.0 * half)).clamp(0.0, 1.0) } else { 1.0 };
                if lit {
                    self.put(px, py, c, 0.42 * shine * (1.0 - d / (reach + width)).max(0.0).powi(3));
                }
                self.put(px, py, c, (0.5 + width / 2.0 - d).clamp(0.0, 1.0) * shine);
            }
        }
    }
    fn ring(&mut self, ring: Ring, x: f32, y: f32, radius: f32, width: f32, c: [u8; 3]) {
        let at = (x, y, radius, width);
        // Open at the bottom.
        const START: f32 = -0.75 * PI;
        match ring {
            Ring::Lamp(on) => {
                let big = radius * 1.06;
                if on {
                    // A soft light around it, gone before the island ends.
                    let reach = radius * 0.5;
                    for py in (y - big - reach).max(0.0) as usize..((y + big + reach).ceil() as usize).min(self.height) {
                        for px in (x - big - reach).max(0.0) as usize..((x + big + reach).ceil() as usize).min(self.width) {
                            let d = ((px as f32 + 0.5 - x).hypot(py as f32 + 0.5 - y) - big) / reach;
                            self.put(px, py, c, 0.4 * (1.0 - d.max(0.0)).max(0.0).powi(3));
                        }
                    }
                }
                self.shape([x - big, y - big, x + big, y + big], if on { c } else { DIM }, |px, py| (px - x).hypot(py - y) - big);
            }
            Ring::Empty => self.arc(at, START, -START, TRACK, Light::Off),
            Ring::Filled(part) => {
                self.arc(at, START, -START, TRACK, Light::Off);
                if part > 0.01 {
                    let end = START + 1.5 * PI * part.min(1.0);
                    self.arc(at, START, end, c, Light::Rising);
                    let (dx, dy) = (x + radius * end.sin(), y - radius * end.cos());
                    let dot = width * 1.25;
                    self.shape([dx - dot, dy - dot, dx + dot, dy + dot].map(|v| v + if v > dx.max(dy) { 1.0 } else { -1.0 }), WHITE, |px, py| (px - dx).hypot(py - dy) - dot);
                }
            }
            Ring::Step(_, of) | Ring::Bars(_, of) => {
                // The gap has to hold the round ends too.
                let gap = if of > 1 { 0.13 + width / radius } else { 0.0 };
                let each = (1.5 * PI - gap * (of.max(1) - 1) as f32) / of.max(1) as f32;
                for i in 0..of.max(1) {
                    let from = START + (each + gap) * i as f32;
                    let lit = match ring {
                        Ring::Bars(on, _) => i < on,
                        Ring::Step(on, _) => i == on,
                        _ => false,
                    };
                    self.arc(at, from, from + each.max(0.02), if lit { c } else { TRACK }, if lit { Light::Even } else { Light::Off });
                }
            }
        }
    }
    fn icon(&mut self, name: &str, x: f32, y: f32, size: f32, c: [u8; 3]) {
        let n = size.round().max(1.0) as u32;
        let own = name == LOGO;
        let i = image::load_from_memory(if own { icons::LOGO } else { icons::find(name).1 }).expect("bundled icon").resize_exact(n, n, image::imageops::FilterType::Triangle).to_rgba8();
        let (left, top) = ((x - n as f32 / 2.0).round() as usize, (y - n as f32 / 2.0).round() as usize);
        for (px, py, p) in i.enumerate_pixels() {
            if left + (px as usize) < self.width && top + (py as usize) < self.height {
                let [r, g, b, a] = p.0;
                self.put(left + px as usize, top + py as usize, if own { [r, g, b] } else { c }, a as f32 / 255.0);
            }
        }
    }
    /// One line of text with its middle at `y`, starting at `x`.
    fn text(&mut self, f: &Font, s: &str, size: f32, x: f32, y: f32, c: [u8; 3]) {
        // Capital letters are a little over 0.7 of the size.
        let base = y + size * 0.36;
        let (w, h) = (self.width, self.height);
        let mut r = Rasterizer::new(w, h);
        f.draw(s, size, x, base, &mut r);
        r.for_each_pixel_2d(|px, py, a| self.put(px as usize, py as usize, c, a));
    }
}

struct Font(FontRef<'static>);

impl Font {
    fn regular() -> Self {
        Self(FontRef::new(include_bytes!("../assets/Lato-Regular.ttf")).expect("bundled font"))
    }
    fn bold() -> Self {
        Self(FontRef::new(include_bytes!("../assets/Lato-Bold.ttf")).expect("bundled font"))
    }
    fn width(&self, s: &str, size: f32) -> f32 {
        let (map, m) = (self.0.charmap(), self.0.glyph_metrics(Size::new(size), LocationRef::default()));
        s.chars().map(|c| m.advance_width(map.map(c).unwrap_or(GlyphId::NOTDEF)).unwrap_or(0.0)).sum()
    }
    fn draw(&self, s: &str, size: f32, mut x: f32, base: f32, to: &mut Rasterizer) {
        let (map, m, shapes) = (self.0.charmap(), self.0.glyph_metrics(Size::new(size), LocationRef::default()), self.0.outline_glyphs());
        for c in s.chars() {
            let id = map.map(c).unwrap_or(GlyphId::NOTDEF);
            if let Some(g) = shapes.get(id) {
                let mut pen = Pen { to, at: point(x, base), start: point(0.0, 0.0), last: point(0.0, 0.0) };
                _ = g.draw(DrawSettings::unhinted(Size::new(size), LocationRef::default()), &mut pen);
            }
            x += m.advance_width(id).unwrap_or(0.0);
        }
    }
    fn fit(&self, s: &str, size: f32, room: f32) -> String {
        if self.width(s, size) <= room {
            return s.into();
        }
        let mut cut: String = s.into();
        while cut.pop().is_some() {
            let short = format!("{}…", cut.trim_end());
            if self.width(&short, size) <= room {
                return short;
            }
        }
        String::new()
    }
    /// Breaks text into at most `max` lines. What doesn't fit ends in ….
    fn lines(&self, s: &str, size: f32, room: f32, max: usize) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for w in s.split_whitespace() {
            let full = out.len() == max;
            match out.last_mut() {
                // Whatever is left stays on the last line, which is then cut.
                Some(l) if full || self.width(&format!("{l} {w}"), size) <= room => {
                    l.push(' ');
                    l.push_str(w);
                }
                _ => out.push(w.into()),
            }
        }
        out.iter().map(|l| self.fit(l, size, room)).collect()
    }
}

struct Pen<'a> {
    to: &'a mut Rasterizer,
    at: Point,
    start: Point,
    last: Point,
}
impl Pen<'_> {
    fn on(&self, x: f32, y: f32) -> Point {
        point(self.at.x + x, self.at.y - y)
    }
}
impl OutlinePen for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.start = self.on(x, y);
        self.last = self.start;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.on(x, y);
        self.to.draw_line(self.last, p);
        self.last = p;
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (c, p) = (self.on(cx, cy), self.on(x, y));
        self.to.draw_quad(self.last, c, p);
        self.last = p;
    }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        let (a, b, p) = (self.on(ax, ay), self.on(bx, by), self.on(x, y));
        self.to.draw_cubic(self.last, a, b, p);
        self.last = p;
    }
    fn close(&mut self) {
        self.to.draw_line(self.last, self.start);
        self.last = self.start;
    }
}

/// The curve where the island meets the edge of the screen.
const HOLLOW: f32 = 13.0;
const CORNER: f32 = 19.0;
/// How wide it is, without and with an explanation.
const SMALL: f32 = 66.0;
const WIDE: f32 = 188.0;

/// How many pixels one point takes on a screen. That is what Windows' display settings say (`dpi`), but never so little
/// that the island is lost on it, like on a 4K screen without scaling.
pub fn scale(width: i32, height: i32, dpi: u32) -> f32 {
    (dpi as f32 / 96.0).max(width.min(height) as f32 / 1440.0)
}

/// `scale` is how many pixels one point takes on this screen.
pub fn draw(say: &Say, scale: f32) -> Picture {
    let (plain, bold) = (Font::regular(), Font::bold());
    let k = scale;
    let wide = !say.trouble.is_empty();
    // Sizes in points first.
    let w = if wide { WIDE } else { SMALL };
    let room = if wide { WIDE - 60.0 } else { SMALL - 11.0 };
    // One long word gets smaller letters before it gets cut.
    let size = if wide { 13.0 } else {
        let longest = say.title.split_whitespace().map(|w| bold.width(w, 12.2)).fold(0.0, f32::max);
        12.2 * (room / longest.max(1.0)).clamp(0.8, 1.0)
    };
    let title = bold.lines(&say.title, size, room, 2);
    let note = plain.lines(&say.trouble, 12.5, room, 6);
    let tall = if wide {
        26.0 + 17.0 * title.len() as f32 + 16.0 * note.len() as f32
    } else {
        66.0 + 15.0 * title.len() as f32 + if say.todo.is_empty() { 0.0 } else { 16.0 }
    };
    let (width, height) = ((w * k).ceil() as usize, ((tall + HOLLOW * 2.0) * k).ceil() as usize);
    let (top, bottom) = (HOLLOW * k, (HOLLOW + tall) * k);
    let right = width as f32;
    let (h, corner) = (HOLLOW * k, CORNER * k);
    let mut p = Picture { width, height, pixels: vec![0; width * height * 4], opens: say.opens() };

    // The body has round corners on the left and runs off the screen on the right.
    let edge = |x: f32, y: f32| {
        let (qx, qy) = (corner - x, (y - (top + bottom) / 2.0).abs() - ((bottom - top) / 2.0 - corner));
        let body = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - corner;
        // Above and below it a hollow leads into the edge of the screen.
        let hollow = |middle: f32, outside: f32| (right - h - x).max(outside).max(h - (x - (right - h)).hypot(y - middle));
        let above = hollow(top - h, (y - top - 3.0 * k).max(top - h - y));
        let below = hollow(bottom + h, (bottom - 3.0 * k - y).max(y - bottom - h));
        body.min(above).min(below)
    };
    // Nothing but black, so these pixels are off on an OLED screen.
    p.shape([0.0, 0.0, right, height as f32], [0, 0, 0], edge);

    if wide {
        p.icon(&say.icon, 26.0 * k, (HOLLOW + 21.5) * k, 20.0 * k, say.color);
        let mut y = HOLLOW + 21.5;
        for l in &title {
            p.text(&bold, l, size * k, 46.0 * k, y * k, WHITE);
            y += 17.0;
        }
        for l in &note {
            p.text(&plain, l, 12.5 * k, 46.0 * k, y * k, GREY);
            y += 16.0;
        }
    } else {
        let x = w / 2.0;
        let center = |p: &mut Picture, s: &str, size: f32, y: f32, c| p.text(&bold, s, size * k, x * k - bold.width(s, size * k) / 2.0, y * k, c);
        // The logo speaks for itself.
        let logo = say.icon == LOGO;
        if !logo {
            p.ring(say.ring, x * k, (HOLLOW + 32.0) * k, 18.5 * k, 2.2 * k, say.color);
        }
        let (size_of_icon, ink) = match say.ring {
            Ring::Lamp(on) => (22.0, if on { INK } else { GREY }),
            _ if logo => (42.0, WHITE),
            _ => (18.0, WHITE),
        };
        p.icon(&say.icon, x * k, (HOLLOW + 32.0) * k, size_of_icon * k, ink);
        let mut y = HOLLOW + 64.0;
        for l in &title {
            center(&mut p, l, size, y, WHITE);
            y += 15.0;
        }
        center(&mut p, say.todo, 11.5, y + 0.5, AMBER);
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(p: &Picture, x: usize, y: usize) -> u8 {
        p.pixels[(y * p.width + x) * 4 + 3]
    }

    #[test]
    fn follows_the_screen_it_is_on() {
        // The laptop's own screen, a 4K monitor with and without scaling, and an ordinary one.
        assert_eq!(scale(3840, 2400, 240), 2.5);
        assert_eq!(scale(3840, 2160, 144), 1.5);
        assert_eq!(scale(3840, 2160, 96), 1.5);
        assert_eq!(scale(2160, 3840, 96), 1.5);
        assert_eq!(scale(1920, 1080, 96), 1.0);
        assert_eq!(scale(1920, 1200, 120), 1.25);
    }

    #[test]
    fn it_grows_out_of_the_edge_and_leaves_the_rest_clear() {
        let mut cfg = Config::default();
        cfg.settings.accent = crate::config::TEAL;
        for scale in [1.0, 1.5, 2.5] {
            for say in [
                Say::mode(&cfg, &cfg.modes[2], true),
                Say::fans(&cfg, 4),
                Say::wifi(false, [1, 2, 3]),
                Say::failed("The laptop didn't answer. ".repeat(12)),
                Say::mode(&cfg, &cfg.modes[0], false),
                Say::mode(&cfg, &cfg.modes[1], false),
                Say::wifi(true, crate::config::TEAL),
                Say::fans(&cfg, 2),
                Say::failed("The fans didn't follow. They are back on the laptop's own preset.".into()),
                Say::in_tray(crate::config::TEAL),
                Say::volume(36, false, crate::config::TEAL),
                Say::volume(100, false, crate::config::TEAL),
                Say::volume(0, true, crate::config::TEAL),
                Say::brightness(70, crate::config::TEAL),
                Say::backlight(0, crate::config::TEAL),
                Say::backlight(1, crate::config::TEAL),
                Say::backlight(2, crate::config::TEAL),
                Say::backlight(3, crate::config::TEAL),
                Say::touchpad(true, crate::config::TEAL),
                Say::touchpad(false, crate::config::TEAL),
                Say::airplane(true, crate::config::TEAL),
                Say::airplane(false, crate::config::TEAL),
                Say::dashboard(crate::config::TEAL),
                Say { title: "W".repeat(60), ring: Ring::Step(7, 40), ..Default::default() },
                Say::default(),
            ] {
                let p = draw(&say, scale);
                assert_eq!(p.pixels.len(), p.width * p.height * 4);
                // Solid along the edge, clear in the outer corners.
                assert_eq!(alpha(&p, p.width - 1, p.height / 2), 255);
                assert_eq!(alpha(&p, 0, 0), 0);
                assert_eq!(alpha(&p, 0, p.height - 1), 0);
                // The corners inside it are perfectly black.
                assert_eq!(p.pixels[((p.height / 2) * p.width + p.width - 1) * 4..][..4], [0, 0, 0, 255]);
                // Colors never outshine their opacity, or Windows draws nonsense.
                assert!(p.pixels.chunks_exact(4).all(|c| c[..3].iter().all(|v| *v <= c[3])));
                if let Ok(dir) = std::env::var("ISLANDS") {
                    let rgba: Vec<u8> = p.pixels.chunks_exact(4).flat_map(|c| [c[2], c[1], c[0], c[3]]).collect();
                    image::save_buffer(format!("{dir}/{}-{scale}-{}-{}.png", say.icon, say.title.len(), say.trouble.len()), &rgba, p.width as u32, p.height as u32, image::ColorType::Rgba8).unwrap();
                }
            }
        }
    }

    #[test]
    fn long_names_are_cut() {
        let f = Font::bold();
        let l = f.lines("An unusually long name for a mode that never ends", 14.5, 86.0, 2);
        assert_eq!(l.len(), 2);
        assert!(l[1].ends_with('…'));
        assert!(l.iter().all(|l| f.width(l, 14.5) <= 86.0));
        assert_eq!(f.lines("Turbo", 14.5, 86.0, 2), ["Turbo"]);
    }
}
