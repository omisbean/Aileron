//! Which Fn key does what, and how its signal is recognized. No system calls here.
//!
//! A signal is a short text: `ff02/0400007c` is a report from the keyboard's vendor channel,
//! `wmi/...` an event from the firmware, `keys/5b+50` a burst of ordinary key presses.
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    NextMode,
    Sleep,
    Wifi,
    BrightnessDown,
    BrightnessUp,
    NextFan,
    DisplayOff,
    Dashboard,
    /// Windows or the keyboard does these. Aileron only shows them.
    Volume,
    /// The light under the keys: 0 is off, 3 is the brightest.
    Backlight(u8),
}

impl Action {
    /// Whether Aileron has to do something for it, so nobody else should.
    pub fn ours(self) -> bool {
        !matches!(self, Action::Volume | Action::Backlight(_))
    }
}

/// Keys that work without this app, and only get a pop-out.
fn shown(signal: &str) -> Option<Action> {
    match signal.split_once('/')? {
        // Mute, down and up, as Windows calls them.
        ("keys", "ad" | "ae" | "af") => Some(Action::Volume),
        // The same keys as this keyboard reports them itself: 01 when they go down, 00 when they come up.
        ("ff02", "04000185" | "04000186" | "04000187" | "04000085" | "04000086" | "04000087") => Some(Action::Volume),
        // The four steps of this keyboard: 0, 24, 32 and 50. Zeros at the end are left out.
        ("ff02", "0401") => Some(Action::Backlight(0)),
        ("ff02", "040118") => Some(Action::Backlight(1)),
        ("ff02", "040120") => Some(Action::Backlight(2)),
        ("ff02", "040132") => Some(Action::Backlight(3)),
        _ => None,
    }
}

/// The keys this app acts on. The others already work without it, see `shown`.
/// Signals come from open-source drivers for sister models and from the logs of an AERO 16 OLED BSF.
/// None means that Aileron doesn't need one, or that nobody has written it down.
pub const HANDLED: [(&str, Action, Option<&str>); 8] = [
    ("Esc", Action::NextMode, Some("ff02/04000084")),
    ("F1", Action::Sleep, None),
    ("F2", Action::Wifi, Some("ff02/0400007c")),
    ("F3", Action::BrightnessDown, Some("ff02/0400007d")),
    ("F4", Action::BrightnessUp, Some("ff02/0400007e")),
    // The keyboard types Win+P for this one, see `listen::key`.
    ("F5", Action::NextFan, Some("keys/5b+50")),
    ("F6", Action::DisplayOff, Some("ff02/04000080")),
    ("F12", Action::Dashboard, Some("ff02/04000088")),
];

/// Signals the user taught the app, by key name.
pub type Learned = BTreeMap<String, String>;

pub fn signal_of<'a>(learned: &'a Learned, key: &str) -> Option<&'a str> {
    learned.get(key).map(String::as_str).or_else(|| HANDLED.iter().find(|h| h.0 == key).and_then(|h| h.2))
}

pub fn action_for(learned: &Learned, signal: &str) -> Option<Action> {
    // A taught signal wins over another key's built-in one.
    let taught = HANDLED.iter().find(|h| learned.get(h.0).is_some_and(|s| s == signal));
    taught.or_else(|| HANDLED.iter().find(|h| !learned.contains_key(h.0) && h.2 == Some(signal))).map(|h| h.1).or_else(|| shown(signal))
}

/// Names a raw report. Key releases are all zeros after the report number and give None.
pub fn report_signal(channel: &str, report: &[u8]) -> Option<String> {
    let end = report.iter().rposition(|&b| b != 0)?;
    if channel != "wmi" && end == 0 {
        return None;
    }
    Some(format!("{channel}/{}", report[..=end].iter().map(|b| format!("{b:02x}")).collect::<String>()))
}

/// Picks the most telling signal heard after one key press, skipping those that belong to other keys.
pub fn best<'a>(heard: &'a [String], learned: &Learned, key: &str) -> Option<&'a String> {
    let rank = |s: &str| match s.split('/').next() {
        Some("ff02") => 0,
        Some(c) if c.starts_with("ff") => 1,
        Some("wmi") => 2,
        Some("keys") => 4,
        _ => 3,
    };
    let taken = |s: &str| HANDLED.iter().any(|h| h.0 != key && signal_of(learned, h.0) == Some(s));
    // The Fn key may report itself first, so the last of equals wins.
    heard.iter().rev().filter(|s| !taken(s)).min_by_key(|s| rank(s))
}

/// Longest time between the first and last press of a burst. People are slower than this.
const BURST_MS: u64 = 40;

/// Recognizes key presses that the keyboard types by itself for an Fn key.
#[derive(Default)]
pub struct Bursts {
    held: Vec<(u32, u64)>,
}

impl Bursts {
    pub fn press(&mut self, code: u32, now: u64) -> Option<String> {
        if self.held.iter().any(|h| h.0 == code && now.saturating_sub(h.1) < 2000) {
            return None;
        }
        // Forget keys whose release was never seen, for example behind the lock screen.
        self.held.retain(|h| h.0 != code && now.saturating_sub(h.1) < 2000);
        self.held.push((code, now));
        // F13 to F24, launch keys, and keys without a code of their own.
        let special = matches!(code, 0x7c..=0x87 | 0xa6..=0xac | 0xb4..=0xb7) || code > 0xff;
        let burst = self.held.len() > 1 && now.saturating_sub(self.held[0].1) <= BURST_MS;
        (special || burst).then(|| format!("keys/{}", self.held.iter().map(|h| format!("{:02x}", h.0)).collect::<Vec<_>>().join("+")))
    }
    /// How long ago a key went down that is still held.
    pub fn since(&self, code: u32, now: u64) -> Option<u64> {
        self.held.iter().find(|h| h.0 == code).map(|h| now.saturating_sub(h.1))
    }
    pub fn release(&mut self, code: u32) {
        self.held.retain(|h| h.0 != code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_become_signals() {
        assert_eq!(report_signal("ff02", &[4, 0, 0, 0x7d, 0, 0]).unwrap(), "ff02/0400007d");
        assert_eq!(report_signal("ff02", &[4, 0, 0, 0]), None);
        assert_eq!(report_signal("ff02", &[]), None);
        assert_eq!(report_signal("wmi", &[9]).unwrap(), "wmi/09");
    }

    #[test]
    fn taught_keys_win() {
        let mut l = Learned::new();
        assert_eq!(action_for(&l, "ff02/0400007d"), Some(Action::BrightnessDown));
        assert_eq!(action_for(&l, "ff02/04000099"), None);
        l.insert("F12".into(), "ff02/04000084".into());
        assert_eq!(action_for(&l, "ff02/04000084"), Some(Action::Dashboard));
        l.insert("F6".into(), "ff02/04000085".into());
        assert_eq!(action_for(&l, "ff02/04000080"), None);
    }

    #[test]
    fn keys_of_others_are_only_shown() {
        let l = Learned::new();
        for (signal, action) in [("keys/ae", Action::Volume), ("ff02/04000187", Action::Volume), ("ff02/04000087", Action::Volume), ("ff02/0401", Action::Backlight(0)), ("ff02/040118", Action::Backlight(1)), ("ff02/040132", Action::Backlight(3))] {
            assert_eq!(action_for(&l, signal), Some(action));
            assert!(!action.ours());
        }
        for signal in ["ff02/04000188", "ff02/0401ff", "ff02/04", "keys/5b+ae", "wmi/0401"] {
            assert_eq!(action_for(&l, signal), None, "{signal}");
        }
        assert!(action_for(&l, "keys/5b+50").unwrap().ours());
    }

    #[test]
    fn picks_the_telling_signal() {
        let h = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let l = Learned::new();
        assert_eq!(best(&h(&["keys/5b+50", "ff02/04000088", "wmi/01"]), &l, "F12").unwrap(), "ff02/04000088");
        assert_eq!(best(&h(&["ff02/04000001", "ff02/04000088"]), &l, "F12").unwrap(), "ff02/04000088");
        assert_eq!(best(&h(&["ff02/0400007c"]), &l, "F12"), None);
        assert_eq!(best(&h(&["ff02/0400007c"]), &l, "F2").unwrap(), "ff02/0400007c");
    }

    #[test]
    fn only_the_keyboard_is_fast_enough() {
        let mut b = Bursts::default();
        assert_eq!(b.press(0x5b, 1000), None);
        assert_eq!(b.press(0x50, 1004).unwrap(), "keys/5b+50");
        b.release(0x50);
        b.release(0x5b);
        // A person pressing Win+P.
        assert_eq!(b.press(0x5b, 2000), None);
        assert_eq!(b.press(0x50, 2120), None);
        // The releases were missed; the next burst still counts.
        assert_eq!(b.press(0x5b, 9000), None);
        assert_eq!(b.press(0x50, 9002).unwrap(), "keys/5b+50");
        // Holding a key repeats it without a new burst.
        assert_eq!(b.press(0x50, 9030), None);
        assert_eq!(Bursts::default().press(0x41, 5), None);
        assert_eq!(Bursts::default().press(0x7e, 5).unwrap(), "keys/7e");
    }
}
