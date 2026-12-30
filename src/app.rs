//! The window. It only runs while it is open.
mod screens;

use crate::{config::*, ec::{Check, Fan}, hw::*, keys, look::{self, Look}, widgets::{Icons, fonts}};
use egui::*;
use std::{path::{Path, PathBuf}, time::{Duration, Instant, SystemTime}};

/// How much of the window the user can see.
#[derive(Clone, Copy, PartialEq)]
pub enum Seen {
    InFront,
    Behind,
    Not,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Screen {
    Dashboard,
    Modes,
    Fans,
    Storage,
    Keys,
    Settings,
}

/// Printed key, icon, name, what it does.
const KEYS: [(&str, &str, &str, &str); 14] = [
    ("Esc", "modes", "Mode control", "Steps to your next mode"),
    ("F1", "moon", "Sleep", "Puts the laptop to sleep"),
    ("F2", "wifi", "Wi-Fi", "Turns Wi-Fi on or off"),
    ("F3", "dim", "Brightness down", "Dims the screen one step"),
    ("F4", "sun", "Brightness up", "Brightens the screen one step"),
    ("F5", "fan", "Fan control", "Steps to the next fan curve"),
    ("F6", "off", "Display off", "Turns the screen off"),
    ("F7", "mute", "Mute", "Mutes or unmutes sound"),
    ("F8", "voldn", "Volume down", "Lowers the volume one step"),
    ("F9", "volup", "Volume up", "Raises the volume one step"),
    ("F10", "pad", "Touchpad lock", "Turns the touchpad on or off"),
    ("F11", "plane", "Airplane mode", "Turns all wireless on or off"),
    ("F12", "dash", "Dashboard", "Opens or closes this dashboard"),
    ("PrtSc", "ins", "Insert", "Sends the Insert key"),
];

const ACCENTS: [[u8; 3]; 6] = [TEAL, [0xa3, 0xbc, 0xff], [0xcc, 0xb5, 0xff], [0xff, 0xb1, 0xc6], [0xa2, 0xe3, 0xb7], [0xff, 0xc5, 0x8a]];

/// Changes are saved once they pause for this long, not for every step of a slider.
const SAVE_AFTER: Duration = Duration::from_millis(600);

/// Waiting for the user to press one Fn key.
struct Teach {
    key: &'static str,
    since: Instant,
    heard: Vec<String>,
    first: Option<Instant>,
}

fn modified(path: &Path) -> Option<SystemTime> {
    path.metadata().and_then(|m| m.modified()).ok()
}

pub struct App {
    cfg: Config,
    path: PathBuf,
    /// Set when the settings file can't be read: nothing is saved over it.
    locked: bool,
    dirty: Option<Instant>,
    hw: Box<dyn Hardware>,
    now: Readings,
    drives: Vec<Drive>,
    /// The laptop has answered at least once.
    answered: bool,
    last_read: Option<Instant>,
    message: Option<String>,
    restart_for: Option<Mux>,
    /// What the running fan check says.
    checking: Option<String>,
    /// Whether it starts with Windows, once Settings has asked.
    autostart: Option<bool>,
    /// When the settings file was last read or written, to notice changes made with the Fn keys.
    seen: Option<SystemTime>,
    teach: Option<Teach>,
    taught: Option<String>,
    /// What the mode did before the charge slider was grabbed.
    charge_from: Option<Vec<Change>>,
    icons: Icons,
    pub screen: Screen,
    edit: u32,
    curve: u32,
    drag: Option<usize>,
    drive: usize,
    key: &'static str,
    pub glass: bool,
    /// The look the window wears now, and the picture its glow comes from.
    worn: Option<(Shade, [u8; 3], Option<u8>)>,
    _glow: TextureHandle,
    /// Stands in for a blurred desktop while trying out the glass on another system.
    #[cfg(debug_assertions)]
    backdrop: Option<TextureHandle>,
}

impl App {
    /// `wake` is called from other threads when there is something for `tick`.
    pub fn new(ctx: &Context, path: PathBuf, mut hw: Box<dyn Hardware>, wake: Box<dyn Fn() + Send>) -> Self {
        fonts(ctx);
        let (cfg, message) = match Config::load(&path) {
            Ok(c) => (c, None),
            Err(e) => (Config::default(), Some(format!("Your settings file can't be read, so changes won't be saved. {}", e.to_string().lines().next().unwrap_or("")))),
        };
        hw.wake_with(wake);
        hw.look_at_drives();
        hw.look_at_autostart();
        let curve = cfg.mode(cfg.active).map_or(NORMAL, |m| m.fan.value);
        Self {
            locked: message.is_some(), message, dirty: None, now: Readings::default(), drives: vec![], answered: false, last_read: None, restart_for: None, checking: None, autostart: None,
            seen: modified(&path), teach: None, taught: None, charge_from: None, icons: Icons::default(), screen: Screen::Dashboard, edit: cfg.active, curve, drag: None, drive: 0, key: "Esc", glass: false, worn: None, _glow: look::prepare(ctx),
            #[cfg(debug_assertions)]
            backdrop: std::env::var("BACKDROP").ok().and_then(|f| image::open(f).ok()).map(|i| ctx.load_texture("backdrop", ColorImage::from_rgb([i.width() as usize, i.height() as usize], i.to_rgb8().as_raw()), Default::default())),
            cfg, path, hw,
        }
    }

    fn temp(&self, c: f32) -> String {
        if self.cfg.settings.fahrenheit { format!("{:.0}°", c * 1.8 + 32.0) } else { format!("{c:.0}°") }
    }
    fn changed(&mut self) {
        self.dirty = Some(Instant::now());
    }
    fn report(&mut self, errors: Vec<String>) {
        if !errors.is_empty() {
            self.message = Some(errors.join(" "));
        }
    }
    fn use_mode(&mut self, id: u32) {
        self.cfg.switch(id);
        self.changed();
        let e = apply_mode(self.hw.as_mut(), &self.cfg, id);
        self.report(e);
        self.restart_for = mux_needed(self.now.mux, &self.cfg, id);
    }
    /// Applies only what an edit to the active mode changed, so the display doesn't blink over a new charge limit.
    fn apply_edit(&mut self, before: &[Change]) {
        self.changed();
        let e = plan(&self.cfg, self.cfg.active).into_iter().filter(|c| !before.contains(c)).filter_map(|c| self.hw.apply(c).err()).collect();
        self.report(e);
        self.restart_for = mux_needed(self.now.mux, &self.cfg, self.cfg.active);
    }
    fn fan_curve(&self) -> &Curve {
        self.cfg.fan_curve().unwrap_or(&self.cfg.curves[0])
    }

    /// Picks up what the Fn keys changed while the window was open. True if there was something.
    pub fn reload(&mut self) -> bool {
        let now = modified(&self.path);
        if self.dirty.is_some() || self.locked || now == self.seen {
            return false;
        }
        self.seen = now;
        match Config::load(&self.path) {
            Ok(c) => {
                self.cfg = c;
                self.restart_for = mux_needed(self.now.mux, &self.cfg, self.cfg.active);
                true
            }
            Err(_) => false,
        }
    }

    /// Follows the key being taught. True once it is.
    fn listen(&mut self) -> bool {
        let Some(t) = &mut self.teach else { return false };
        t.heard.extend(self.hw.heard());
        if !t.heard.is_empty() && t.first.is_none() {
            t.first = Some(Instant::now());
        }
        // One press can send several signals; wait for all of them.
        let done = t.first.is_some_and(|f| f.elapsed() > Duration::from_millis(500));
        if !done && t.since.elapsed() < Duration::from_secs(12) {
            return false;
        }
        let key = t.key;
        self.taught = Some(match keys::best(&t.heard, &self.cfg.keys, key) {
            Some(signal) => {
                let text = format!("{key} is set up. Its signal is {signal}.");
                self.cfg.keys.insert(key.into(), signal.clone());
                text
            }
            None if !t.heard.is_empty() => format!("That press belongs to another key, so {key} wasn't changed."),
            None => format!("Nothing arrived from {key}."),
        });
        self.stop_teaching();
        self.flush_now();
        true
    }
    fn stop_teaching(&mut self) {
        if self.teach.take().is_some() {
            self.hw.learn(false);
        }
    }

    /// Keeps up with the laptop. True if there is something new to draw.
    pub fn tick(&mut self, seen: Seen) -> bool {
        if self.due(seen).is_some_and(|d| d.is_zero()) {
            self.last_read = Some(Instant::now());
            self.hw.ask();
        }
        if self.dirty.is_some_and(|t| t.elapsed() > SAVE_AFTER) {
            self.flush();
        }
        // Every one of them has to run.
        self.news() | self.listen()
    }
    /// How long until `tick` has something to do by itself. None if only news can change that.
    pub fn rest(&self, seen: Seen) -> Option<Duration> {
        let teach = self.teach.as_ref().map(|_| Duration::from_millis(60));
        let save = self.dirty.map(|t| (SAVE_AFTER + Duration::from_millis(1)).saturating_sub(t.elapsed()));
        [teach, save, self.due(seen)].into_iter().flatten().min()
    }
    /// How long until the next reading. The laptop is only asked while its answers are on the screen.
    fn due(&self, seen: Seen) -> Option<Duration> {
        let every = Duration::from_millis(match seen {
            Seen::Not => return None,
            Seen::InFront => 1500,
            Seen::Behind => 3000,
        });
        let shown = matches!(self.screen, Screen::Dashboard | Screen::Fans) || !self.answered;
        shown.then(|| self.last_read.map_or(Duration::ZERO, |t| every.saturating_sub(t.elapsed())))
    }

    /// Takes in what the background threads found out. True if any of it is new.
    fn news(&mut self) -> bool {
        let mut new = false;
        match self.hw.read() {
            Ok(None) => {}
            Ok(Some(r)) => {
                if !std::mem::replace(&mut self.answered, true) {
                    // A mode picked with an Fn key may still be waiting for its GPU switch.
                    self.restart_for = mux_needed(r.mux, &self.cfg, self.cfg.active);
                    new = true;
                }
                new |= r != self.now;
                self.now = r;
            }
            Err(e) => {
                self.message = Some(e);
                new = true;
            }
        }
        if let Some(d) = self.hw.drives() {
            self.drives = d;
            self.drive = self.drive.min(self.drives.len().saturating_sub(1));
            new = true;
        }
        if let Some(on) = self.hw.autostart() {
            new |= self.autostart.replace(on) != Some(on);
        }
        let failed = self.hw.failures();
        if !failed.is_empty() {
            // A switch that didn't work goes back to what is true.
            self.hw.look_at_autostart();
            new = true;
        }
        self.report(failed);
        self.follow_check() || new
    }
    fn follow_check(&mut self) -> bool {
        if self.checking.is_none() {
            return false;
        }
        let was = self.checking.clone();
        match self.hw.check() {
            Some(Check::Running(now)) => self.checking = Some(now),
            Some(Check::Passed(floor)) => {
                self.checking = None;
                self.cfg.settings.fans_checked = true;
                self.cfg.settings.fan_floor = floor;
                self.message = Some(format!("Both fans followed, so your own curves work now.{}", if floor { " The laptop keeps the fans at 25% or more while they follow a curve." } else { "" }));
                // The check ended with what was usable before it.
                if let Some(id) = self.cfg.fan_curve().map(|c| c.id) {
                    self.use_fan(id);
                }
                self.changed();
            }
            Some(Check::Failed(why)) => {
                self.checking = None;
                self.message = Some(why);
            }
            None => {}
        }
        self.checking != was
    }
    pub fn flush(&mut self) {
        if self.dirty.take().is_some() {
            self.flush_now();
        }
    }
    fn flush_now(&mut self) {
        if self.locked {
            return;
        }
        match self.cfg.save(&self.path) {
            Ok(()) => self.hw.saved(),
            Err(e) => self.message = Some(format!("Couldn't save your settings: {e}")),
        }
        self.seen = modified(&self.path);
    }

    /// Shows a curve and lets the fans follow it until the next mode change.
    fn pick_fan(&mut self, id: u32) {
        self.curve = id;
        if self.cfg.fan(id).is_some() {
            self.cfg.fan_override = Some(id);
            self.changed();
            self.use_fan(id);
        }
    }
    fn use_fan(&mut self, id: u32) {
        if let Some(fan) = self.cfg.fan(id) && let Err(e) = self.hw.apply(Change::Fans(fan)) {
            self.message = Some(e);
        }
    }

    fn copy_curve(&mut self) {
        if let Some(id) = self.cfg.copy_curve(self.curve) {
            self.changed();
            self.pick_fan(id);
        }
    }

    /// Starts the check that has to come before own curves are used.
    fn start_check(&mut self) {
        // Presets need no check, so there is always something to go back to.
        let then = self.cfg.fan_curve().and_then(|c| self.cfg.fan(c.id)).unwrap_or(Fan::Normal);
        self.hw.check_fans(then);
        self.checking = Some("Speeding them up".into());
        self.message = None;
    }

    /// Listens for one press of a key, or stops listening.
    fn teach_key(&mut self, key: &'static str) {
        self.taught = None;
        if self.teach.as_ref().is_some_and(|t| t.key == key) {
            self.stop_teaching();
            return;
        }
        _ = self.hw.heard();
        self.hw.learn(true);
        self.teach = Some(Teach { key, since: Instant::now(), heard: vec![], first: None });
    }

    /// Follows the theme, accent and transparency from the settings.
    fn dress(&mut self, ctx: &Context) {
        let s = &self.cfg.settings;
        let want = (s.theme, s.accent, self.glass.then_some(s.transparency));
        if self.worn != Some(want) {
            self.worn = Some(want);
            Look::new(want.0, want.1, want.2).wear(ctx);
        }
    }

    fn go(&mut self, screen: Screen) {
        self.screen = screen;
        self.stop_teaching();
        self.taught = None;
        match screen {
            Screen::Fans => self.curve = self.cfg.fan_curve().map_or(self.curve, |c| c.id),
            Screen::Modes => self.edit = self.cfg.active,
            Screen::Storage => self.hw.look_at_drives(),
            _ => {}
        }
    }
}

impl App {
    /// What is behind everything the window draws.
    pub fn back(&self) -> [f32; 4] {
        // Without a blurred desktop the window paints its own background over all of this.
        if self.glass { [0.0; 4] } else { [0.5, 0.5, 0.5, 1.0] }
    }

    pub fn draw(&mut self, ui: &mut Ui) {
        #[cfg(debug_assertions)]
        if let Some(b) = &self.backdrop {
            self.glass = true;
            ui.painter().image(b.id(), ui.max_rect(), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        self.dress(ui.ctx());
        self.window(ui);
    }

    /// Leaves everything in order. `again` means that a new window opens right after.
    pub fn close(&mut self, again: bool) {
        // Leaving halfway would leave the fans at the loud test speed.
        let end = Instant::now() + Duration::from_secs(25);
        while self.checking.is_some() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(100));
            _ = self.hw.read();
            self.follow_check();
        }
        self.flush();
        self.hw.leaving();
        self.stop_teaching();
        self.hw.closing(!again && !self.cfg.settings.keep_in_tray);
    }
}
