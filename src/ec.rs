//! What to tell the laptop's controller, and how to make sure it listened. No system calls here, so a pretend
//! controller can test it. Every write is read back, and a fan change that fails puts the old fan setting back.
//!
//! The commands are the ones Gigabyte's own app uses on this laptop. Two open-source projects, gigabyte-laptop-wmi
//! and aeroctl, agree on those for the fans and for charging.
use crate::{
    config::{Mux, PWM_MAX, SAFE_TEMP, TABLE_POINTS},
    hw::{Result, rpm},
};
use std::time::Duration;

pub type Table = [(u8, u8); TABLE_POINTS];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fan {
    /// The laptop's own presets.
    Eco,
    Normal,
    Power,
    /// Full speed all the time.
    Turbo,
    Curve(Table),
}

/// The controller. Names are the firmware's own, without Get or Set.
/// A plain value takes about 20 ms, but reading one curve point back takes more than 200.
pub trait Ec {
    fn get(&mut self, name: &str) -> Result<u16>;
    fn set(&mut self, name: &str, value: u8) -> Result<()>;
    /// One point of the fan table: temperature in °C and speed from 0 to 229.
    fn point(&mut self, i: u8) -> Result<(u8, u8)>;
    fn set_point(&mut self, i: u8, to: (u8, u8)) -> Result<()>;
    /// The curve that was last written in full, so it doesn't have to be read back.
    fn known(&self) -> Option<Table>;
    fn remember(&mut self, table: Option<Table>);
    /// Ends early when a newer fan setting is waiting.
    fn wait(&mut self, time: Duration);
    /// A newer fan setting is waiting.
    fn overtaken(&self) -> bool;
    fn note(&mut self, line: String);
}

/// What a fan change says when a newer one took its place. Not worth telling the user.
pub const OVERTAKEN: &str = "A newer fan setting took over.";

/// Charge policies.
const FULL: u8 = 0;
const STOP_AT_LIMIT: u8 = 4;

/// Sets a value and reads it back. Some firmware reports an error although it obeyed, so only the reading counts.
fn settle(ec: &mut dyn Ec, name: &str, to: u8) -> Result<()> {
    if ec.get(name)? == u16::from(to) {
        return Ok(());
    }
    let answer = ec.set(name, to);
    let mut now = 0;
    for _ in 0..4 {
        now = ec.get(name)?;
        if now == u16::from(to) {
            return Ok(());
        }
        ec.wait(Duration::from_millis(60));
    }
    ec.note(format!("{name} stayed {now} instead of {to}, answer {answer:?}"));
    Err(format!("The laptop didn't accept the change ({name})."))
}

/// For values this laptop may not be able to tell back. Nothing depends on them, so failing is only noted.
fn push(ec: &mut dyn Ec, name: &str, to: u8) {
    if let Err(e) = ec.set(name, to) {
        ec.note(format!("{name} {to}: {e}"));
    }
}

pub fn set_charge(ec: &mut dyn Ec, limit: u8) -> Result<()> {
    if limit >= 100 {
        if ec.get("ChargePolicy")? != u16::from(FULL) {
            settle(ec, "ChargePolicy", FULL)?;
            // Reads back as 97 on this laptop, and doesn't matter without a limit.
            push(ec, "ChargeStop", 100);
        }
        return Ok(());
    }
    settle(ec, "ChargePolicy", STOP_AT_LIMIT)?;
    settle(ec, "ChargeStop", limit.max(60)).map_err(|_| format!("The laptop didn't accept {limit}% as its charge limit."))
}

/// Which GPU drives the screen, or None if the laptop doesn't say.
pub fn mux(ec: &mut dyn Ec) -> Option<Mux> {
    ec.get("PEG2orSG2").ok().map(|v| if v == 1 { Mux::Nvidia } else { Mux::Optimus })
}

/// Takes effect with the next restart, so reading it back right away proves nothing.
pub fn set_mux(ec: &mut dyn Ec, to: Mux) -> Result<()> {
    let to = u8::from(to == Mux::Nvidia);
    let answer = ec.set("PEG2orSG2", to);
    let now = ec.get("PEG2orSG2");
    ec.note(format!("MUX set to {to}: {answer:?}, reads {now:?}"));
    if answer.is_ok() || now == Ok(to.into()) { Ok(()) } else { Err("The laptop didn't accept the GPU switch, so it wasn't restarted.".into()) }
}

/// The switches that decide who controls the fans.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Flags {
    fixed: u8,
    step: u8,
    auto: u8,
    nv: u8,
}

impl Flags {
    fn now(ec: &mut dyn Ec) -> Result<Self> {
        let mut get = |name| ec.get(name).map(|v| v as u8);
        Ok(Self { fixed: get("FixedFanStatus")?, step: get("StepFanStatus")?, auto: get("AutoFanStatus")?, nv: get("NvThermalTarget")? })
    }
    fn of(fan: &Fan) -> Self {
        let (fixed, step, auto, nv) = match fan {
            Fan::Eco => (0, 0, 0, 1),
            Fan::Normal => (0, 0, 0, 0),
            Fan::Power => (0, 0, 1, 0),
            Fan::Turbo => (1, 1, 0, 0),
            Fan::Curve(_) => (0, 1, 0, 0),
        };
        Self { fixed, step, auto, nv }
    }
    fn set(self, ec: &mut dyn Ec) -> Result<()> {
        settle(ec, "FixedFanStatus", self.fixed)?;
        settle(ec, "StepFanStatus", self.step)?;
        settle(ec, "AutoFanStatus", self.auto)?;
        settle(ec, "NvThermalTarget", self.nv)
    }
    fn follows_curve(self) -> bool {
        self.fixed == 0 && self.step == 1
    }
}

/// A quarter of full speed. The stock app allows nothing slower in a curve.
const FLOOR: u8 = 57;

fn raised(t: &Table) -> Table {
    t.map(|p| (p.0, p.1.max(FLOOR)))
}

/// Writes the points that differ from the curve the laptop holds. The stock app leaves the same pauses.
fn write_table(ec: &mut dyn Ec, want: &Table) -> Result<()> {
    let known = ec.known();
    ec.remember(None);
    for (i, p) in want.iter().enumerate().filter(|(i, p)| known.is_none_or(|k| k[*i] != **p)) {
        if ec.overtaken() {
            return Err(OVERTAKEN.into());
        }
        if let Err(e) = ec.set_point(i as u8, *p) {
            ec.note(format!("point {i}: {e}"));
        }
        ec.wait(Duration::from_millis(50));
    }
    ec.remember(Some(*want));
    Ok(())
}

/// Hands the fans to a preset or a curve. The controller carries on by itself from then on.
/// True if a curve was written, which `Proof` can look over once nobody is waiting.
pub fn set_fans(ec: &mut dyn Ec, fan: &Fan) -> Result<bool> {
    // Whatever a curve says, a hot laptop gets full speed.
    if let Fan::Curve(t) = fan
        && (t.last() != Some(&(SAFE_TEMP, PWM_MAX as u8)) || t.windows(2).any(|w| w[0].0 > w[1].0 || w[0].1 > w[1].1))
    {
        return Err("That fan curve isn't safe, so it wasn't used.".into());
    }
    let (before, want) = (Flags::now(ec)?, Flags::of(fan));
    let mut written = false;
    if let Fan::Curve(t) = fan && ec.known() != Some(*t) {
        // Before the switches, so the fans never start on another curve.
        write_table(ec, t)?;
        written = true;
    }
    if before == want {
        return Ok(written);
    }
    push(ec, "CurrentFanStep", 0);
    if *fan == Fan::Turbo {
        push(ec, "FixedFanSpeed", PWM_MAX as u8);
        push(ec, "GPUFanDuty", PWM_MAX as u8);
    }
    if let Err(e) = want.set(ec) {
        put_back(ec, before);
        return Err(e);
    }
    push(ec, "TppStatus", u8::from(*fan == Fan::Turbo));
    Ok(written)
}

/// Makes sure the fans still have their setting after waking up or signing in. Usually that writes nothing.
pub fn renew_fans(ec: &mut dyn Ec, fan: &Fan) -> Result<bool> {
    if Flags::now(ec)? != Flags::of(fan) {
        // The controller lost its switches, so it may have lost the curve too.
        ec.remember(None);
    }
    set_fans(ec, fan)
}

/// Only the switches: a curve that didn't work out is replaced by the laptop's own Normal preset.
fn put_back(ec: &mut dyn Ec, before: Flags) {
    let to = if before.follows_curve() { Flags::of(&Fan::Normal) } else { before };
    if let Err(e) = to.set(ec) {
        ec.note(format!("putting {to:?} back: {e}"));
    }
}

/// Reads a written curve back, one slow point at a time, and mends it if needed.
pub struct Proof {
    want: Table,
    /// What should be there. Changes if the laptop turns out to refuse slow points.
    goal: Table,
    round: u8,
    i: usize,
    wrong: Vec<usize>,
}

impl Proof {
    pub fn new(want: Table) -> Self {
        Self { want, goal: want, round: 0, i: 0, wrong: vec![] }
    }

    /// Looks at one more point. False once there is nothing left to do.
    pub fn step(&mut self, ec: &mut dyn Ec) -> Result<bool> {
        // Another curve was written since.
        if ec.known() != Some(self.want) {
            return Ok(false);
        }
        if self.i < TABLE_POINTS {
            if ec.point(self.i as u8)? != self.goal[self.i] {
                self.wrong.push(self.i);
            }
            self.i += 1;
            return Ok(true);
        }
        if self.wrong.is_empty() {
            ec.note(format!("the curve is in place{}", if self.goal == self.want { "" } else { ", with its slow parts raised" }));
            return Ok(false);
        }
        self.round += 1;
        ec.note(format!("curve points {:?} are wrong, round {}", self.wrong, self.round));
        let pause = match self.round {
            1 => 300,
            2 => 50,
            3 => 900,
            _ => {
                ec.remember(None);
                if Flags::now(ec)?.follows_curve() {
                    put_back(ec, Flags::of(&Fan::Curve(self.want)));
                }
                return Err("The laptop didn't keep the fan curve, so its Normal preset is on.".into());
            }
        };
        if self.round >= 2 {
            self.goal = raised(&self.want);
            self.wrong = (0..TABLE_POINTS).filter(|i| self.wrong.contains(i) || self.goal[*i] != self.want[*i]).collect();
        }
        for i in std::mem::take(&mut self.wrong) {
            if ec.overtaken() {
                return Ok(false);
            }
            if let Err(e) = ec.set_point(i as u8, self.goal[i]) {
                ec.note(format!("point {i}: {e}"));
            }
            ec.wait(Duration::from_millis(pause));
        }
        self.i = 0;
        Ok(true)
    }
}

/// How the check of the fan curves is going.
#[derive(Clone, Debug, PartialEq)]
pub enum Check {
    Running(String),
    /// True if the controller refuses the slow parts of curves.
    Passed(bool),
    Failed(String),
}

/// Speeds the fans up for a few seconds to prove they follow a curve, then hands them the wanted fan setting.
/// True if the controller refuses the slow parts of curves.
pub fn check_fans(ec: &mut dyn Ec, then: &Fan, say: &mut dyn FnMut(String)) -> Result<bool> {
    const LOUD: u8 = 183; // 80%
    /// Both fans pass 3,000 rpm at a third of their speed and 6,400 at 80%.
    const FAST: u32 = 4300;
    /// Or this much faster than before, in case they top out lower than expected.
    const FASTER: u32 = 700;
    let before = Flags::now(ec)?;
    let start = speeds(ec)?;
    ec.note(format!("fan check: {start:?} rpm, {before:?}"));
    let mut loud = [(SAFE_TEMP, PWM_MAX as u8); TABLE_POINTS];
    loud[0] = (0, LOUD);
    loud[1] = (90, LOUD);
    let fast = |now: [u32; 2]| [0, 1].map(|i| now[i] >= FAST || now[i] >= start[i] + FASTER);
    let mut run = || {
        set_fans(ec, &Fan::Curve(loud))?;
        let mut now = start;
        for _ in 0..28 {
            ec.wait(Duration::from_millis(500));
            if ec.overtaken() {
                return Err("The check stopped because another fan setting was picked.".to_string());
            }
            now = speeds(ec)?;
            say(format!("Fans at {} and {} rpm", now[0], now[1]));
            if fast(now) == [true; 2] {
                break;
            }
        }
        let duty = [ec.get("CPUFanDuty"), ec.get("GPUFanDuty")];
        ec.note(format!("fan check: {now:?} rpm after speeding up, duty {duty:?}"));
        match fast(now) {
            [true, true] => {
                // A curve that stops the fans below 50 °C shows whether the controller takes slow points.
                let mut still = loud;
                still[0] = (0, 0);
                still[1] = (50, 0);
                write_table(ec, &still)?;
                let refused = ec.point(0)? != still[0] || ec.point(1)? != still[1];
                if refused {
                    ec.remember(None);
                }
                set_fans(ec, then).map(|_| refused)
            }
            [true, false] => Err("Only fan 1 followed the curve. The laptop's own fan setting is back.".to_string()),
            [false, true] => Err("Only fan 2 followed the curve. The laptop's own fan setting is back.".into()),
            [false, false] => Err("The fans didn't follow the curve. The laptop's own fan setting is back.".into()),
        }
    };
    let done = run();
    if done.is_err() {
        put_back(ec, before);
    }
    done
}

fn speeds(ec: &mut dyn Ec) -> Result<[u32; 2]> {
    Ok([rpm(ec.get("Rpm1")?), rpm(ec.get("Rpm2")?)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, POWER};
    use std::collections::HashMap;

    /// A controller made of a few numbers.
    struct Pretend {
        v: HashMap<String, u16>,
        t: Table,
        /// Names that ignore writes, and whether the table does.
        deaf: Vec<&'static str>,
        deaf_table: bool,
        /// Ignores curve points slower than this.
        floor: u8,
        /// Loses this many of the next curve points.
        lossy: usize,
        /// Fans that follow the table.
        works: [bool; 2],
        /// Complains about every write but obeys.
        grumpy: bool,
        writes: Vec<String>,
        reads: usize,
        slow_reads: usize,
        known: Option<Table>,
        overtaken: bool,
    }
    const OLD: Table = [(83, 77); TABLE_POINTS];

    impl Pretend {
        fn new() -> Self {
            // Read off the laptop while Gigabyte's app was set to Power.
            let v = [("AutoFanStatus", 1), ("FixedFanStatus", 0), ("StepFanStatus", 0), ("NvThermalTarget", 0), ("ChargePolicy", 0), ("ChargeStop", 97), ("CPUFanDuty", 73), ("GPUFanDuty", 73), ("PEG2orSG2", 1)];
            Self { v: v.map(|(k, v)| (k.to_string(), v)).into(), t: OLD, deaf: vec![], deaf_table: false, floor: 0, lossy: 0, works: [true; 2], grumpy: false, writes: vec![], reads: 0, slow_reads: 0, known: None, overtaken: false }
        }
        fn flags(&self) -> [u16; 4] {
            ["FixedFanStatus", "StepFanStatus", "AutoFanStatus", "NvThermalTarget"].map(|n| self.v[n])
        }
        fn is_as_before(&self) -> bool {
            self.flags() == [0, 0, 1, 0]
        }
        fn prove(&mut self, t: Table) -> Result<()> {
            let mut p = Proof::new(t);
            while p.step(self)? {}
            Ok(())
        }
    }

    impl Ec for Pretend {
        fn get(&mut self, name: &str) -> Result<u16> {
            self.reads += 1;
            if let Some(i) = ["Rpm1", "Rpm2"].iter().position(|n| *n == name) {
                let duty = if self.v["StepFanStatus"] == 1 && self.works[i] { self.t[0].1 as u16 } else { 73 };
                return Ok((duty * 42).swap_bytes());
            }
            self.v.get(name).copied().ok_or_else(|| format!("no {name}"))
        }
        fn set(&mut self, name: &str, value: u8) -> Result<()> {
            self.writes.push(name.into());
            // These can't be read back.
            if ["CurrentFanStep", "FixedFanSpeed", "TppStatus"].contains(&name) {
                return Ok(());
            }
            assert!(self.v.contains_key(name), "unknown command {name}");
            if !self.deaf.contains(&name) {
                self.v.insert(name.into(), value.into());
            }
            if self.grumpy { Err("invalid object".into()) } else { Ok(()) }
        }
        fn known(&self) -> Option<Table> {
            self.known
        }
        fn remember(&mut self, table: Option<Table>) {
            self.known = table;
        }
        fn overtaken(&self) -> bool {
            self.overtaken
        }
        fn point(&mut self, i: u8) -> Result<(u8, u8)> {
            self.slow_reads += 1;
            Ok(self.t[i as usize])
        }
        fn set_point(&mut self, i: u8, to: (u8, u8)) -> Result<()> {
            if self.lossy > 0 {
                self.lossy -= 1;
            } else if !self.deaf_table && to.1 >= self.floor {
                self.t[i as usize] = to;
            }
            Ok(())
        }
        fn wait(&mut self, _: Duration) {}
        fn note(&mut self, _: String) {}
    }

    fn table_of(id: u32) -> Table {
        Config::default().curve(id).unwrap().to_table()
    }
    fn mine() -> Fan {
        Fan::Curve(table_of(5))
    }

    #[test]
    fn presets_are_the_stock_ones() {
        // Fixed, step, auto and the quieter GPU target.
        for (fan, flags) in [(Fan::Eco, [0, 0, 0, 1]), (Fan::Normal, [0, 0, 0, 0]), (Fan::Power, [0, 0, 1, 0]), (Fan::Turbo, [1, 1, 0, 0])] {
            let mut ec = Pretend::new();
            // From a curve, and from full speed.
            for from in [mine(), Fan::Turbo] {
                set_fans(&mut ec, &from).unwrap();
                assert_eq!(set_fans(&mut ec, &fan), Ok(false));
                assert_eq!(ec.flags(), flags, "{fan:?}");
            }
        }
    }

    #[test]
    fn a_click_never_waits_for_the_curve_to_be_read() {
        let mut ec = Pretend::new();
        for fan in [Fan::Eco, Fan::Turbo, mine(), Fan::Normal, mine(), Fan::Power] {
            (ec.reads, ec.slow_reads) = (0, 0);
            ec.writes.clear();
            set_fans(&mut ec, &fan).unwrap();
            assert_eq!(ec.slow_reads, 0);
            // At 20 ms each this stays under half a second.
            assert!(ec.reads + ec.writes.len() <= 20, "{fan:?}: {} reads, {:?}", ec.reads, ec.writes);
        }
    }

    #[test]
    fn fans_follow_the_curve() {
        let mut ec = Pretend::new();
        assert_eq!(set_fans(&mut ec, &mine()), Ok(true));
        assert_eq!((ec.flags(), ec.t), ([0, 1, 0, 0], table_of(5)));
        ec.prove(table_of(5)).unwrap();
        // Waking up with everything in place writes nothing.
        ec.writes.clear();
        assert_eq!(renew_fans(&mut ec, &mine()), Ok(false));
        set_charge(&mut ec, 100).unwrap();
        assert!(ec.writes.is_empty());
        // Unless the controller forgot.
        ec.v.insert("StepFanStatus".into(), 0);
        ec.t = OLD;
        assert_eq!(renew_fans(&mut ec, &mine()), Ok(true));
        assert_eq!((ec.flags(), ec.t), ([0, 1, 0, 0], table_of(5)));
    }

    #[test]
    fn slow_points_are_raised_if_the_laptop_refuses_them() {
        let mut ec = Pretend::new();
        ec.floor = 57;
        set_fans(&mut ec, &mine()).unwrap();
        ec.prove(table_of(5)).unwrap();
        assert_eq!(ec.t, table_of(5).map(|p| (p.0, p.1.max(57))));
    }

    #[test]
    fn lost_points_are_written_again() {
        let mut ec = Pretend::new();
        ec.lossy = 3;
        set_fans(&mut ec, &mine()).unwrap();
        assert_ne!(ec.t, table_of(5));
        ec.prove(table_of(5)).unwrap();
        assert_eq!(ec.t, table_of(5));
    }

    #[test]
    fn a_failed_fan_change_is_undone() {
        for deaf in ["StepFanStatus", "AutoFanStatus"] {
            let mut ec = Pretend::new();
            ec.deaf = vec![deaf];
            assert!(set_fans(&mut ec, &mine()).is_err());
            assert!(ec.is_as_before(), "{deaf}");
        }
        // A curve that never arrives ends on the laptop's Normal preset.
        let mut ec = Pretend::new();
        ec.deaf_table = true;
        set_fans(&mut ec, &mine()).unwrap();
        assert!(ec.prove(table_of(5)).is_err());
        assert_eq!((ec.flags(), ec.known), ([0; 4], None));
    }

    #[test]
    fn a_newer_setting_stops_the_current_one() {
        let mut ec = Pretend::new();
        ec.overtaken = true;
        assert_eq!(set_fans(&mut ec, &mine()), Err(OVERTAKEN.into()));
        assert!(ec.is_as_before() && ec.known.is_none());
        // The newer one still writes everything it needs.
        ec.overtaken = false;
        set_fans(&mut ec, &mine()).unwrap();
        assert_eq!(ec.t, table_of(5));
    }

    #[test]
    fn every_curve_the_editor_can_make_is_accepted() {
        let mut c = Config::default();
        for c in &c.curves {
            set_fans(&mut Pretend::new(), &Fan::Curve(c.to_table())).unwrap();
        }
        let c = c.curve_mut(5).unwrap();
        for i in 0..c.points.len() {
            c.move_point(i, 100.0, 0.0);
            c.move_point(i, 0.0, 100.0);
            set_fans(&mut Pretend::new(), &Fan::Curve(c.to_table())).unwrap();
        }
    }

    #[test]
    fn unsafe_curves_are_refused() {
        let mut ec = Pretend::new();
        assert!(set_fans(&mut ec, &Fan::Curve([(0, 0); TABLE_POINTS])).is_err());
        let mut t = table_of(POWER);
        t[4].1 = 0;
        assert!(set_fans(&mut ec, &Fan::Curve(t)).is_err());
        assert!(ec.is_as_before() && ec.writes.is_empty());
    }

    #[test]
    fn the_check_needs_both_fans() {
        for works in [[true, true], [true, false], [false, true], [false, false]] {
            let mut ec = Pretend::new();
            ec.works = works;
            let mut said = 0;
            let r = check_fans(&mut ec, &mine(), &mut |_| said += 1);
            assert!(said > 0);
            if works == [true, true] {
                assert_eq!((r, ec.t, ec.flags()), (Ok(false), table_of(5), [0, 1, 0, 0]));
            } else {
                assert!(r.is_err() && ec.is_as_before(), "{works:?}");
            }
        }
    }

    #[test]
    fn the_check_notices_a_speed_floor_and_ends_on_the_mode() {
        let mut ec = Pretend::new();
        ec.floor = 57;
        assert_eq!(check_fans(&mut ec, &Fan::Eco, &mut |_| {}), Ok(true));
        assert_eq!(ec.flags(), [0, 0, 0, 1]);
    }

    #[test]
    fn charging_stops_where_asked() {
        let mut ec = Pretend::new();
        set_charge(&mut ec, 80).unwrap();
        assert_eq!((ec.v["ChargePolicy"], ec.v["ChargeStop"]), (4, 80));
        set_charge(&mut ec, 5).unwrap();
        assert_eq!(ec.v["ChargeStop"], 60);
        ec.deaf = vec!["ChargeStop"];
        assert!(set_charge(&mut ec, 75).is_err());
        // Full doesn't depend on the limit, which reads 97 on the laptop.
        set_charge(&mut ec, 100).unwrap();
        assert_eq!(ec.v["ChargePolicy"], 0);
        ec.deaf = vec!["ChargePolicy"];
        assert!(set_charge(&mut ec, 80).is_err());
    }

    #[test]
    fn the_gpu_switch_uses_the_stock_values() {
        let mut ec = Pretend::new();
        assert_eq!(mux(&mut ec), Some(Mux::Nvidia));
        set_mux(&mut ec, Mux::Optimus).unwrap();
        assert_eq!((ec.v["PEG2orSG2"], mux(&mut ec)), (0, Some(Mux::Optimus)));
        // Accepted now, visible after the restart.
        ec.deaf = vec!["PEG2orSG2"];
        assert!(set_mux(&mut ec, Mux::Nvidia).is_ok());
        ec.grumpy = true;
        assert!(set_mux(&mut ec, Mux::Nvidia).is_err());
        ec.v.clear();
        assert_eq!(mux(&mut ec), None);
    }

    #[test]
    fn only_the_reading_counts() {
        let mut ec = Pretend::new();
        ec.grumpy = true;
        set_charge(&mut ec, 80).unwrap();
        set_fans(&mut ec, &mine()).unwrap();
    }
}
