//! The only door to the hardware. The window and the tray know nothing below this.
use crate::{
    config::{Config, Curve, Display, Mux, Power},
    ec::{Check, Fan},
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Readings {
    pub cpu_temp: f32,
    pub gpu_temp: f32,
    pub cpu_load: u8,
    /// None while the GPU sleeps.
    pub gpu_load: Option<u8>,
    pub mem_used: u8,
    pub battery: u8,
    pub plugged_in: bool,
    pub rpm: [u32; 2],
    /// None if the laptop doesn't say.
    pub mux: Option<Mux>,
    /// Gigabyte's own app is running and may undo changes.
    pub rival: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Drive {
    pub label: String,
    pub model: String,
    pub firmware: String,
    pub healthy: bool,
    pub life_left: Option<u8>,
    pub temp: Option<f32>,
    /// Name and value, ready to show.
    pub smart: Vec<(&'static str, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Fans(Fan),
    Power(Power),
    Charge(u8),
    Display(Display),
    Mux(Mux),
}

pub type Result<T> = std::result::Result<T, String>;

pub trait Hardware {
    /// What the user should know about where the numbers come from.
    fn notice(&self) -> Option<&'static str> {
        None
    }
    /// Called from any thread when there is news, so the window can draw it at once.
    fn wake_with(&mut self, _wake: Box<dyn Fn() + Send>) {}
    /// Asks for new readings.
    fn ask(&mut self);
    /// The newest readings, or None if there is nothing new yet. Nothing in this trait may block.
    fn read(&mut self) -> Result<Option<Readings>>;
    /// Starts looking at the drives. `drives` has them once they answered.
    fn look_at_drives(&mut self) {}
    fn drives(&mut self) -> Option<Vec<Drive>> {
        None
    }
    fn apply(&mut self, change: Change) -> Result<()>;
    /// Changes that were accepted by `apply` but went wrong since the last call.
    fn failures(&mut self) -> Vec<String> {
        vec![]
    }
    /// Starts the check that the fans follow. `check` tells how it goes, and its result once.
    fn check_fans(&mut self, then: Fan);
    fn check(&mut self) -> Option<Check>;
    /// Asks whether the app starts with Windows. `autostart` has the answer once it is there.
    fn look_at_autostart(&mut self) {}
    fn autostart(&mut self) -> Option<bool> {
        None
    }
    fn set_autostart(&mut self, _on: bool) {}
    /// Starts or stops listening for an Fn key to teach. The tray leaves keys alone meanwhile.
    fn learn(&mut self, _on: bool) {}
    /// Signals heard since the last call.
    fn heard(&mut self) -> Vec<String> {
        vec![]
    }
    /// The settings file changed.
    fn saved(&mut self) {}
    /// False if the part that handles the Fn keys is gone.
    fn keys_running(&self) -> bool {
        true
    }
    /// The settings are saved and the window can go from the screen, before the rest is put away.
    fn leaving(&mut self) {}
    /// The window is closing; `quit` also ends the tray.
    fn closing(&mut self, _quit: bool) {}
}

/// The controller sends fan speeds with their two bytes swapped.
pub fn rpm(raw: u16) -> u32 {
    raw.swap_bytes() as u32
}

/// What a mode changes. The MUX is left out: it needs a restart, so it is asked about first.
pub fn plan(cfg: &Config, mode: u32) -> Vec<Change> {
    let Some(m) = cfg.mode(mode) else { return vec![] };
    [
        m.fan.get().and_then(|id| cfg.fan(id)).map(Change::Fans),
        m.power.get().map(Change::Power),
        m.charge.get().map(Change::Charge),
        m.display.get().map(Change::Display),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Applies everything it can and returns what failed, instead of stopping halfway.
pub fn apply_mode(hw: &mut dyn Hardware, cfg: &Config, mode: u32) -> Vec<String> {
    plan(cfg, mode).into_iter().filter_map(|c| hw.apply(c).err()).collect()
}

/// What the controller may forget when it loses power: the fan curve and the charge limit.
pub fn refresh(cfg: &Config) -> Vec<Change> {
    let mut all = plan(cfg, cfg.active);
    all.retain(|c| matches!(c, Change::Fans(_) | Change::Charge(_)));
    if let Some(fan) = cfg.fan_override.and_then(|id| cfg.fan(id)) {
        all.retain(|c| !matches!(c, Change::Fans(_)));
        all.push(Change::Fans(fan));
    }
    all
}

/// The MUX position this mode wants, if the laptop says it isn't there.
pub fn mux_needed(now: Option<Mux>, cfg: &Config, mode: u32) -> Option<Mux> {
    let want = cfg.mode(mode)?.mux.get()?;
    now.is_some_and(|now| now != want).then_some(want)
}

/// Stands in for the laptop when trying the window elsewhere. The values are made up.
pub struct Sim {
    pub mux: Mux,
    pub log: Vec<Change>,
    fans: Fan,
    tick: f32,
    listening: bool,
    checking: u8,
    asked: bool,
    autostart: Option<bool>,
    drives_asked: bool,
}

impl Default for Sim {
    fn default() -> Self {
        Self { mux: Mux::Nvidia, log: vec![], fans: Fan::Power, tick: 0.0, listening: false, checking: 0, asked: false, autostart: Some(false), drives_asked: false }
    }
}

impl Hardware for Sim {
    fn notice(&self) -> Option<&'static str> {
        Some("Preview with sample readings. Nothing on the laptop changes.")
    }
    fn ask(&mut self) {
        self.asked = true;
    }
    fn read(&mut self) -> Result<Option<Readings>> {
        if !std::mem::take(&mut self.asked) {
            return Ok(None);
        }
        self.tick += 1.0;
        let wave = (self.tick * 0.37).sin() * 1.4 + (self.tick * 0.93).sin();
        let cpu_temp = 61.0 + wave;
        let duty = match self.fans {
            Fan::Eco => 21.0,
            Fan::Normal => 28.0,
            Fan::Power => 34.0,
            Fan::Turbo => 100.0,
            Fan::Curve(t) => Curve { id: 0, name: String::new(), builtin: false, points: t.to_vec() }.duty_at(cpu_temp) / 2.29,
        };
        Ok(Some(Readings {
            cpu_temp,
            gpu_temp: 53.0 + wave * 0.5,
            cpu_load: 7,
            gpu_load: Some(0),
            mem_used: 64,
            battery: 100,
            plugged_in: true,
            rpm: [(duty * 107.6) as u32, (duty * 103.8) as u32],
            mux: Some(self.mux),
            rival: false,
        }))
    }
    fn autostart(&mut self) -> Option<bool> {
        self.autostart.take()
    }
    fn set_autostart(&mut self, on: bool) {
        self.autostart = Some(on);
    }
    fn look_at_drives(&mut self) {
        self.drives_asked = true;
    }
    fn drives(&mut self) -> Option<Vec<Drive>> {
        if !std::mem::take(&mut self.drives_asked) {
            return None;
        }
        let s = |v: &str| v.to_string();
        Some(vec![
            Drive {
                label: s("C: 1 TB"), model: s("Sample SSD 1 TB"), firmware: s("1.0"), healthy: true, life_left: Some(94), temp: Some(37.9),
                smart: vec![("Critical warning", s("None")), ("Available spare", s("100%")), ("Spare threshold", s("5%")), ("Percentage used", s("6%")),
                    ("Data read", s("18.4 TB")), ("Data written", s("12.8 TB")), ("Power-on time", s("3,210 hours"))],
            },
            Drive { label: s("D: 512 GB"), model: s("Sample SSD 512 GB"), firmware: s("1.0"), healthy: true, life_left: Some(99), temp: Some(35.0), smart: vec![] },
        ])
    }
    fn apply(&mut self, change: Change) -> Result<()> {
        if let Change::Fans(t) = change {
            self.fans = t;
        }
        self.log.push(change);
        Ok(())
    }
    fn check_fans(&mut self, then: Fan) {
        self.fans = then;
        self.checking = 40;
    }
    fn check(&mut self) -> Option<Check> {
        self.checking = self.checking.checked_sub(1)?;
        Some(if self.checking == 0 { Check::Passed(true) } else { Check::Running("Fans at 4,512 and 4,390 rpm".into()) })
    }
    fn learn(&mut self, on: bool) {
        self.listening = on;
    }
    fn heard(&mut self) -> Vec<String> {
        if std::mem::take(&mut self.listening) { vec!["ff02/04000099".into()] } else { vec![] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fan_speeds_match_the_laptop() {
        // Raw values read off an AERO 16 OLED BSF.
        assert_eq!([rpm(55307), rpm(8716)], [3032, 3106]);
    }

    #[test]
    fn unticked_settings_are_left_alone() {
        let cfg = Config::default();
        let p = plan(&cfg, 11);
        assert!(p.contains(&Change::Charge(80)) && p.contains(&Change::Power(Power::Balanced)));
        assert!(!p.iter().any(|c| matches!(c, Change::Display(_) | Change::Mux(_))));
    }

    #[test]
    fn mux_is_asked_about_never_applied() {
        let (cfg, mut hw) = (Config::default(), Sim::default());
        let now = Some(Mux::Nvidia);
        assert_eq!(mux_needed(now, &cfg, 10), Some(Mux::Optimus));
        assert_eq!(mux_needed(now, &cfg, 11), None);
        assert_eq!(mux_needed(now, &cfg, 12), None);
        assert_eq!(mux_needed(None, &cfg, 10), None);
        assert!(apply_mode(&mut hw, &cfg, 10).is_empty());
        assert!(!hw.log.iter().any(|c| matches!(c, Change::Mux(_))));
    }

    #[test]
    fn one_failure_does_not_stop_the_rest() {
        struct Flaky(usize);
        impl Hardware for Flaky {
            fn read(&mut self) -> Result<Option<Readings>> { Ok(None) }
            fn ask(&mut self) {}
            fn check_fans(&mut self, _: Fan) {}
            fn check(&mut self) -> Option<Check> { None }
            fn apply(&mut self, c: Change) -> Result<()> {
                self.0 += 1;
                if matches!(c, Change::Power(_)) { Err("power".into()) } else { Ok(()) }
            }
        }
        let mut hw = Flaky(0);
        assert_eq!(apply_mode(&mut hw, &Config::default(), 10), vec!["power"]);
        assert_eq!(hw.0, 4);
    }

    #[test]
    fn own_curves_wait_for_the_check() {
        let mut c = Config::default();
        c.fan_override = Some(5);
        assert_eq!(refresh(&c), vec![Change::Fans(Fan::Power), Change::Charge(100)]);
        c.settings.fans_checked = true;
        assert_eq!(refresh(&c), vec![Change::Charge(100), Change::Fans(Fan::Curve(c.curve(5).unwrap().to_table()))]);
    }
}
