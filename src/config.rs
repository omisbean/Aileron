//! What the user can change, and how it is saved.
use crate::{ec::Fan, icons::FOR_MODES, keys::Learned};
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Power {
    Efficiency,
    Balanced,
    Performance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Display {
    Laptop,
    Duplicate,
    Extend,
    External,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mux {
    Optimus,
    Nvidia,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shade {
    #[default]
    Dark,
    Light,
}

/// A setting a mode may or may not change. The value is kept while it is off,
/// so ticking it again brings the old choice back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opt<T> {
    pub on: bool,
    pub value: T,
}

impl<T: Copy> Opt<T> {
    pub const fn on(value: T) -> Self {
        Self { on: true, value }
    }
    pub const fn off(value: T) -> Self {
        Self { on: false, value }
    }
    pub fn get(&self) -> Option<T> {
        self.on.then_some(self.value)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mode {
    pub id: u32,
    pub name: String,
    /// One of `icons::FOR_MODES`.
    #[serde(default)]
    pub icon: String,
    /// Id of a fan curve.
    pub fan: Opt<u32>,
    pub power: Opt<Power>,
    /// Charge limit in percent. 100 means full capacity.
    pub charge: Opt<u8>,
    pub display: Opt<Display>,
    pub mux: Opt<Mux>,
    /// Switches `Settings::popouts`.
    pub osd: Opt<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Curve {
    pub id: u32,
    pub name: String,
    pub builtin: bool,
    /// (temperature in °C, duty in percent), rising in both.
    pub points: Vec<(u8, u8)>,
}

/// Where the settings live.
pub fn file() -> std::path::PathBuf {
    let folder = std::env::var_os("APPDATA").or_else(|| std::env::var_os("XDG_CONFIG_HOME")).map_or_else(std::env::temp_dir, std::path::PathBuf::from);
    folder.join("Aileron").join("config.toml")
}

/// The color of the aileron in the logo, and of the app until the user picks another.
pub const TEAL: [u8; 3] = [0x62, 0xda, 0xdd];

/// The laptop's controller stores this many fan curve points.
pub const TABLE_POINTS: usize = 15;
/// The controller's full-speed value.
pub const PWM_MAX: u32 = 229;
/// From this temperature on, fans always run at full speed.
pub const SAFE_TEMP: u8 = 95;

impl Curve {
    pub fn duty_at(&self, temp: f32) -> f32 {
        let mut prev = (0.0, self.points.first().map_or(0.0, |p| p.1 as f32));
        for &(t, d) in &self.points {
            let (t, d) = (t as f32, d as f32);
            if temp <= t {
                let span = t - prev.0;
                return if span <= 0.0 { d } else { prev.1 + (d - prev.1) * (temp - prev.0) / span };
            }
            prev = (t, d);
        }
        prev.1
    }

    /// Moves a point, keeping the curve rising.
    pub fn move_point(&mut self, i: usize, temp: f32, duty: f32) {
        let last = self.points.len() - 1;
        let lo = if i == 0 { (0, 0) } else { (self.points[i - 1].0 + 1, self.points[i - 1].1) };
        let hi = if i == last { (100, 100) } else { (self.points[i + 1].0 - 1, self.points[i + 1].1) };
        self.points[i] = (
            temp.round().clamp(lo.0 as f32, hi.0.max(lo.0) as f32) as u8,
            duty.round().clamp(lo.1 as f32, hi.1 as f32) as u8,
        );
    }

    /// The table for the controller: exactly 15 (°C, pwm) steps, always ending at full speed.
    pub fn to_table(&self) -> [(u8, u8); TABLE_POINTS] {
        let mut pts: Vec<(u8, u8)> = self.points.iter().copied().filter(|p| p.0 < SAFE_TEMP).collect();
        pts.push((SAFE_TEMP, 100));
        // Too many points: drop the ones the line barely bends at.
        while pts.len() > TABLE_POINTS {
            let bend = |i: usize| {
                let (a, b, c) = (pts[i - 1], pts[i], pts[i + 1]);
                let k = (b.0 - a.0) as f32 / (c.0 - a.0).max(1) as f32;
                (a.1 as f32 + (c.1 as f32 - a.1 as f32) * k - b.1 as f32).abs()
            };
            let i = (1..pts.len() - 1).min_by(|&a, &b| bend(a).total_cmp(&bend(b))).unwrap();
            pts.remove(i);
        }
        let mut out = [(SAFE_TEMP, PWM_MAX as u8); TABLE_POINTS];
        for (o, p) in out.iter_mut().zip(&pts) {
            *o = (p.0, (p.1.min(100) as u32 * PWM_MAX / 100) as u8);
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The fans were seen to follow a curve. Until then only the laptop's own presets are used.
    pub fans_checked: bool,
    /// The laptop runs its fans at a quarter of their speed or more while they follow a curve.
    pub fan_floor: bool,
    pub keep_in_tray: bool,
    pub temp_in_tray: bool,
    pub fahrenheit: bool,
    pub accent: [u8; 3],
    /// 0 is nearly solid, 100 is almost clear.
    pub transparency: u8,
    pub theme: Shade,
    /// Shows a pop-out when a key or a mode changed something. Modes can switch this too.
    pub popouts: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { fans_checked: false, fan_floor: false, keep_in_tray: true, temp_in_tray: false, fahrenheit: false, accent: TEAL, transparency: 70, theme: Shade::Dark, popouts: true }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Config {
    /// Which edition of the app wrote this last. 0 before there was a logo, 1 before pop-outs had a switch in the settings.
    #[serde(default)]
    edition: u32,
    pub active: u32,
    /// A curve picked with F5, until the next mode change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fan_override: Option<u32>,
    next_id: u32,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub keys: Learned,
    pub modes: Vec<Mode>,
    pub curves: Vec<Curve>,
}

const EDITION: u32 = 2;

pub const ECO: u32 = 1;
pub const NORMAL: u32 = 2;
pub const POWER: u32 = 3;
pub const TURBO: u32 = 4;

impl Default for Config {
    fn default() -> Self {
        let curve = |id, name: &str, builtin, points: &[(u8, u8)]| Curve { id, name: name.into(), builtin, points: points.to_vec() };
        let mode = |id, name: &str, icon: &str, fan, power, charge, display, mux| Mode {
            id, name: name.into(), icon: icon.into(), fan: Opt::on(fan), power: Opt::on(power), charge: Opt::on(charge), display, mux, osd: Opt::off(true),
        };
        Self {
            edition: EDITION,
            active: 12,
            fan_override: None,
            next_id: 20,
            settings: Settings::default(),
            keys: Learned::new(),
            curves: vec![
                // How the laptop's own presets behave. Power is read off the stock app and Turbo is always full speed;
                // the lines for Eco and Normal are estimates.
                curve(ECO, "Eco", true, &[(0, 0), (55, 0), (58, 20), (64, 23), (70, 27), (76, 32), (82, 40), (88, 52), (94, 75), (100, 100)]),
                curve(NORMAL, "Normal", true, &[(0, 0), (50, 0), (53, 23), (60, 28), (67, 33), (74, 39), (80, 46), (86, 58), (92, 78), (96, 100)]),
                curve(POWER, "Power", true, &[(0, 0), (48, 1), (51, 27), (54, 29), (57, 31), (60, 33), (63, 36), (66, 38), (69, 40), (72, 43), (75, 45), (78, 48), (81, 52), (83, 56), (86, 61), (92, 79), (94, 100)]),
                curve(TURBO, "Turbo", true, &[(0, 100), (40, 100), (55, 100), (70, 100), (85, 100), (100, 100)]),
                curve(5, "My curve", false, &[(0, 0), (45, 0), (52, 20), (60, 27), (68, 36), (76, 48), (84, 66), (90, 85), (96, 100)]),
            ],
            modes: vec![
                mode(10, "Eco", "leaf", ECO, Power::Efficiency, 100, Opt::on(Display::Laptop), Opt::on(Mux::Optimus)),
                mode(11, "Everyday", "laptop", NORMAL, Power::Balanced, 80, Opt::off(Display::Laptop), Opt::off(Mux::Optimus)),
                mode(12, "Full power", "zap", POWER, Power::Performance, 100, Opt::off(Display::Laptop), Opt::on(Mux::Nvidia)),
            ],
        }
    }
}

impl Config {
    fn new_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }
    pub fn mode(&self, id: u32) -> Option<&Mode> {
        self.modes.iter().find(|m| m.id == id)
    }
    pub fn mode_mut(&mut self, id: u32) -> Option<&mut Mode> {
        self.modes.iter_mut().find(|m| m.id == id)
    }
    /// Makes a mode the active one. The rest of what it changes is in `hw::plan`.
    pub fn switch(&mut self, id: u32) {
        self.active = id;
        self.fan_override = None;
        if let Some(on) = self.mode(id).and_then(|m| m.osd.get()) {
            self.settings.popouts = on;
        }
    }
    pub fn curve(&self, id: u32) -> Option<&Curve> {
        self.curves.iter().find(|c| c.id == id)
    }
    pub fn curve_mut(&mut self, id: u32) -> Option<&mut Curve> {
        self.curves.iter_mut().find(|c| c.id == id)
    }
    /// The curve the fans follow, if a mode or F5 set one.
    pub fn fan_curve(&self) -> Option<&Curve> {
        self.fan_override.or_else(|| self.mode(self.active).and_then(|m| m.fan.get())).and_then(|id| self.curve(id))
    }
    /// The curve after the current one, for the F5 key.
    pub fn next_curve(&self) -> &Curve {
        let i = self.fan_curve().and_then(|c| self.curves.iter().position(|o| o.id == c.id)).map_or(0, |i| i + 1);
        // The presets are always usable, so there is a next one.
        self.curves.iter().cycle().skip(i).take(self.curves.len()).find(|c| self.fan(c.id).is_some()).unwrap_or(&self.curves[0])
    }
    /// What to tell the laptop for a curve. None until the check has shown that the fans follow curves.
    pub fn fan(&self, id: u32) -> Option<Fan> {
        match id {
            ECO => Some(Fan::Eco),
            NORMAL => Some(Fan::Normal),
            POWER => Some(Fan::Power),
            TURBO => Some(Fan::Turbo),
            _ => self.curve(id).filter(|_| self.settings.fans_checked).map(|c| Fan::Curve(c.to_table())),
        }
    }
    /// The mode after the active one, for the Esc key.
    pub fn next_mode(&self) -> u32 {
        let i = self.modes.iter().position(|m| m.id == self.active).map_or(0, |i| i + 1);
        self.modes[i % self.modes.len()].id
    }
    pub fn add_mode(&mut self) -> u32 {
        let id = self.new_id();
        self.modes.push(Mode {
            id, name: "New mode".into(), icon: "sliders".into(), fan: Opt::on(NORMAL), power: Opt::on(Power::Balanced), charge: Opt::off(100),
            display: Opt::off(Display::Laptop), mux: Opt::off(Mux::Optimus), osd: Opt::off(true),
        });
        id
    }
    pub fn duplicate_mode(&mut self, id: u32) -> Option<u32> {
        let mut m = self.mode(id)?.clone();
        m.id = self.new_id();
        m.name += " copy";
        self.modes.push(m);
        self.modes.last().map(|m| m.id)
    }
    /// The active mode can't be deleted.
    pub fn delete_mode(&mut self, id: u32) -> bool {
        let before = self.modes.len();
        if id != self.active {
            self.modes.retain(|m| m.id != id);
        }
        self.modes.len() < before
    }
    pub fn copy_curve(&mut self, id: u32) -> Option<u32> {
        let mut c = self.curve(id)?.clone();
        c.id = self.new_id();
        c.name += " copy";
        c.builtin = false;
        // Fewer points are easier to drag; keep the one where the fans start.
        if c.points.len() > 12 {
            let last = c.points.len() - 1;
            let mut i = 0;
            c.points.retain(|_| {
                i += 1;
                let k = i - 1;
                k == 1 || k % 2 == 0 || k == last
            });
        }
        self.curves.push(c);
        self.curves.last().map(|c| c.id)
    }

    /// Puts right anything a hand-edited or older file could get wrong.
    fn repair(mut self) -> Self {
        let d = Config::default();
        // The app got a color of its own together with its logo. Whatever is picked after that stays.
        let from = std::mem::replace(&mut self.edition, EDITION);
        if from < 1 {
            self.settings.accent = TEAL;
        }
        // Every mode used to have its own say about pop-outs, and Eco came with them off. Now one switch rules, unless a mode is told to change it.
        if from < 2 {
            self.modes.iter_mut().for_each(|m| m.osd = Opt::off(true));
        }
        if self.modes.is_empty() {
            self.modes = d.modes;
        }
        for b in d.curves.into_iter().filter(|c| c.builtin) {
            match self.curves.iter_mut().find(|c| c.id == b.id) {
                Some(c) => *c = b,
                None => self.curves.push(b),
            }
        }
        self.curves.retain(|c| c.points.len() >= 2 && c.points.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 <= w[1].1) && c.points.iter().all(|p| p.0 <= 100 && p.1 <= 100));
        let ids: Vec<u32> = self.curves.iter().map(|c| c.id).collect();
        for m in &mut self.modes {
            m.charge.value = m.charge.value.clamp(60, 100);
            if !FOR_MODES.iter().any(|i| i.0 == m.icon) {
                m.icon = match m.power.get() {
                    Some(Power::Efficiency) => "leaf",
                    Some(Power::Performance) => "zap",
                    _ => "laptop",
                }
                .into();
            }
            if !ids.contains(&m.fan.value) {
                m.fan.value = NORMAL;
            }
        }
        if self.mode(self.active).is_none() {
            self.active = self.modes[0].id;
        }
        let max = self.modes.iter().map(|m| m.id).chain(ids).max().unwrap_or(0);
        self.next_id = self.next_id.max(max);
        self.settings.transparency = self.settings.transparency.min(100);
        self.fan_override = self.fan_override.filter(|id| self.curve(*id).is_some());
        self
    }

    /// A missing file gives the defaults. A broken one is an error, so it is never overwritten unseen.
    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read_to_string(path) {
            Ok(s) => toml::from_str::<Config>(&s).map(Config::repair).map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }
    /// Writes beside the file and renames, so a crash can't leave half a file.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, toml::to_string_pretty(self).map_err(io::Error::other)?)?;
        fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_safe_for_every_curve() {
        let mut cfg = Config::default();
        cfg.curves.push(Curve { id: 99, name: "Off".into(), builtin: false, points: vec![(0, 0), (100, 0)] });
        for c in &cfg.curves {
            let t = c.to_table();
            assert!(t.windows(2).all(|w| w[0].0 <= w[1].0 && w[0].1 <= w[1].1), "{} {t:?}", c.name);
            assert_eq!(t[TABLE_POINTS - 1], (SAFE_TEMP, 229), "{}", c.name);
        }
    }

    #[test]
    fn dropped_points_barely_change_the_curve() {
        let c = Config::default();
        let c = c.curve(POWER).unwrap();
        let t = Curve { points: c.to_table().iter().map(|p| (p.0, (p.1 as f32 / 2.29).round() as u8)).collect(), ..c.clone() };
        for temp in 0..94 {
            assert!((t.duty_at(temp as f32) - c.duty_at(temp as f32)).abs() <= 2.0, "at {temp}");
        }
    }

    #[test]
    fn duty_matches_the_stock_app() {
        let c = Config::default();
        assert_eq!(c.curve(POWER).unwrap().duty_at(61.0).round(), 34.0);
    }

    #[test]
    fn points_stay_in_order() {
        let mut c = Config::default().curve(5).unwrap().clone();
        c.move_point(3, 200.0, -50.0);
        assert_eq!(c.points[3], (67, 20));
        c.move_point(0, -5.0, 90.0);
        assert_eq!(c.points[0], (0, 0));
        c.move_point(8, 500.0, 500.0);
        assert_eq!(c.points[8], (100, 100));
    }

    #[test]
    fn own_curves_wait_for_the_check() {
        let mut c = Config { active: 12, ..Default::default() };
        assert_eq!((c.fan(TURBO), c.fan(5)), (Some(Fan::Turbo), None));
        // F5 skips them until then.
        c.fan_override = Some(TURBO);
        assert_eq!(c.next_curve().id, ECO);
        c.settings.fans_checked = true;
        assert_eq!(c.next_curve().id, 5);
        c.fan_override = Some(5);
        assert_eq!(c.next_curve().id, ECO);
        assert_eq!(c.fan(5), Some(Fan::Curve(c.curve(5).unwrap().to_table())));
    }

    #[test]
    fn modes_without_a_known_icon_get_one() {
        let mut old = Config::default();
        old.mode_mut(11).unwrap().name = "Mine".into();
        let text = toml::to_string(&old).unwrap();
        let without: String = text.lines().filter(|l| !l.starts_with("icon")).map(|l| format!("{l}\n")).collect();
        let c = toml::from_str::<Config>(&without).unwrap().repair();
        let now: Vec<_> = c.modes.iter().map(|m| (m.name.as_str(), m.icon.as_str())).collect();
        assert_eq!(now, [("Eco", "leaf"), ("Mine", "laptop"), ("Full power", "zap")]);
        assert_eq!(toml::from_str::<Config>(&text).unwrap().repair(), old);
    }

    #[test]
    fn modes_change_pop_outs_only_if_told_to() {
        let mut c = Config::default();
        for id in [10, 11, 12] {
            c.switch(id);
            assert!(c.settings.popouts);
        }
        c.mode_mut(10).unwrap().osd = Opt::on(false);
        c.switch(10);
        c.switch(11);
        assert_eq!((c.active, c.settings.popouts), (11, false));
        // Files from before the switch lose the old choices once.
        let text = toml::to_string(&c).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap().repair().modes[0].osd, Opt::on(false));
        let old = text.replace("edition = 2\n", "edition = 1\n").replace("popouts = false\n", "");
        let c = toml::from_str::<Config>(&old).unwrap().repair();
        assert!(c.settings.popouts && c.modes.iter().all(|m| !m.osd.on));
    }

    #[test]
    fn modes_cycle_and_the_active_one_stays() {
        let mut c = Config::default();
        assert_eq!(c.next_mode(), 10);
        assert!(!c.delete_mode(12));
        assert!(c.delete_mode(10));
        assert_eq!(c.next_mode(), 11);
    }

    #[test]
    fn saves_loads_and_repairs() {
        let dir = std::env::temp_dir().join(format!("aileron-{}", std::process::id()));
        let p = dir.join("config.toml");
        assert_eq!(Config::load(&p).unwrap(), Config::default());
        let mut c = Config::default();
        c.modes[0].name = "Uni".into();
        let copy = c.copy_curve(POWER).unwrap();
        c.save(&p).unwrap();
        assert_eq!(Config::load(&p).unwrap(), c);
        c.curves.retain(|c| c.id != copy);
        c.modes[0].fan.value = copy;
        c.modes[1].charge.value = 5;
        c.active = 777;
        c.save(&p).unwrap();
        let r = Config::load(&p).unwrap();
        assert_eq!((r.modes[0].fan.value, r.modes[1].charge.value, r.active), (NORMAL, 60, 10));
        // A file from before the logo turns teal once, and a color picked later stays.
        c.settings.accent = [1, 2, 3];
        c.save(&p).unwrap();
        assert_eq!(Config::load(&p).unwrap().settings.accent, [1, 2, 3]);
        let old = fs::read_to_string(&p).unwrap().replace(&format!("edition = {EDITION}\n"), "");
        fs::write(&p, old).unwrap();
        assert_eq!(Config::load(&p).unwrap().settings.accent, TEAL);
        fs::write(&p, "nonsense =").unwrap();
        assert!(Config::load(&p).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
