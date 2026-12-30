//! The part that is always running: the tray icon, the Fn keys and the notifications.
//! It draws nothing and reads nothing until a key is pressed or the icon is clicked, unless the icon shows the temperature.
use crate::{
    autostart,
    config::{self, Config, Mux},
    hands::{Answer, Hands},
    hw::{Change, mux_needed, plan, refresh},
    island::{self, Picture, Say},
    keys::{Action, HANDLED, action_for, signal_of},
    listen::{self, Events, Hook},
    log,
    win::{self, Brightness, Volume, Wifi},
    watch::{self, Switch},
    window::LOOK_AGAIN,
};
use std::{
    cell::RefCell,
    path::PathBuf,
    process::Command,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU8, Ordering::Relaxed},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
use windows::{
    Win32::{
        Foundation::{COLORREF, CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::{Dwm::DwmFlush, Gdi::*},
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx},
            LibraryLoader::GetModuleHandleW,
            Power::*,
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
            Threading::{CreateMutexW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        },
        UI::{HiDpi::{GetDpiForMonitor, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI}, Shell::*, WindowsAndMessaging::*},
    },
    core::{GUID, HSTRING, PCWSTR, PWSTR, w},
};

const CLASS: PCWSTR = w!("AileronTray");
const POPUP: PCWSTR = w!("AileronPopup");
const TITLE: PCWSTR = w!("Aileron");
/// The class winit gives its windows. A folder called Aileron has the same title but not this.
const WINDOW_CLASS: PCWSTR = w!("Window Class");

const ICON: u32 = WM_APP + 1;
const RELOAD: u32 = WM_APP + 2;
const OPEN: u32 = WM_APP + 3;
const SHOW_POPUP: u32 = WM_APP + 4;
const SCREEN_OFF: u32 = WM_APP + 5;
const CLOSED: u32 = WM_APP + 6;
const LISTEN_AGAIN: u32 = WM_APP + 7;
const TRY_AGAIN: u32 = WM_APP + 8;
const SLIDE: u32 = WM_APP + 9;
const REFIT: u32 = WM_APP + 10;

const HIDE_TIMER: usize = 1;
const OFF_TIMER: usize = 2;
const NAP_TIMER: usize = 3;
const TEMP_TIMER: usize = 4;
const REFRESH_TIMER: usize = 5;
const SLIM_TIMER: usize = 6;
const VOLUME_TIMER: usize = 7;

/// How often the icon looks at the temperature.
const TEMP_EVERY: u32 = 4000;
/// Right after signing in the firmware may not answer yet.
const TRIES: u8 = 6;

const CMD_OPEN: usize = 1;
const CMD_QUIT: usize = 2;
const CMD_MODE: usize = 1000;

enum Job {
    Key(Action),
    /// Opens the window or brings it to the front.
    Open,
    Mode(u32),
    /// Gives the controller the active mode's fans and charge limit again. Counts the tries.
    Refresh(u8),
    /// Asks for the temperature.
    Temperature,
    /// The temperature came back.
    Warm(u16),
    /// Brings the icon up to date. True if the taskbar lost it.
    Icon(bool),
    /// Says where the app went after the window was closed.
    Closed,
    /// Windows turned something on or off by itself.
    Flipped(Switch, bool),
    /// Looks whether the volume is still what the pop-out says.
    CheckVolume,
}

/// The next notification, already drawn.
static NEXT: Mutex<Option<Drawn>> = Mutex::new(None);
static JOBS: OnceLock<Sender<Job>> = OnceLock::new();
/// Which GPU drives the screen, once the laptop said so.
static GPU: Mutex<Option<Mux>> = Mutex::new(None);
/// How often the fans and charge limit were renewed since waking up. 0 once the user picked something.
static TRY: AtomicU8 = AtomicU8::new(0);
/// A volume key was pressed and the worker hasn't come to it yet. Held keys come quicker than anyone can read.
static VOLUME: AtomicBool = AtomicBool::new(false);
/// A volume key is down, as far as the keyboard said.
static HELD: AtomicBool = AtomicBool::new(false);

struct State {
    cfg: Config,
    popup: HWND,
    shown: Option<Shown>,
    hook: Option<Hook>,
    events: Option<Events>,
    taskbar_created: u32,
    screen_on: bool,
    tries: u8,
}
thread_local!(static STATE: RefCell<Option<State>> = const { RefCell::new(None) });

fn tray() -> Option<HWND> {
    unsafe { FindWindowW(CLASS, None) }.ok()
}
fn close(h: HWND) {
    _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}
fn program_of(h: HWND) -> Option<PathBuf> {
    unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(h, Some(&mut id));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let (mut name, mut n) = ([0u16; 1024], 1024);
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut n).is_ok();
        _ = CloseHandle(process);
        ok.then(|| PathBuf::from(String::from_utf16_lossy(&name[..n as usize])))
    }
}
/// Ends a copy that runs from another file, such as an older version, so the one the user just opened takes over.
fn replace() {
    let me = std::env::current_exe().ok();
    // The window first: one that closes without a tray would start the old tray again.
    for name in [(WINDOW_CLASS, TITLE), (CLASS, PCWSTR::null())] {
        let find = || unsafe { FindWindowW(name.0, name.1) }.ok().filter(|h| program_of(*h) != me);
        let Some(h) = find() else { continue };
        log::write(format!("taking over from {:?}", program_of(h)));
        close(h);
        let until = Instant::now() + Duration::from_secs(6);
        while find().is_some() && Instant::now() < until {
            thread::sleep(Duration::from_millis(100));
        }
        // It saves its settings on the way out.
        thread::sleep(Duration::from_millis(500));
    }
}
fn tell(message: u32) {
    if let Some(h) = tray() {
        _ = unsafe { PostMessageW(Some(h), message, WPARAM(0), LPARAM(0)) };
    }
}
/// Tells the tray that the settings file changed.
pub fn reload() {
    tell(RELOAD);
}
/// Says where the app went. Starts the tray again if it is gone, so closing the window never ends the app by accident.
pub fn window_closed() {
    if running() {
        tell(CLOSED);
        return;
    }
    log::write("the tray was gone, starting it again");
    if let Err(e) = std::env::current_exe().and_then(|exe| Command::new(exe).arg("--tray").spawn()) {
        log::write(format!("couldn't start it: {e}"));
    }
}
pub fn running() -> bool {
    tray().is_some()
}
pub fn quit() {
    tell(WM_CLOSE);
}

fn job(j: Job) {
    if let Some(q) = JOBS.get() {
        _ = q.send(j);
    }
}

fn heard(cfg: &Config, signal: &str) -> bool {
    let action = action_for(&cfg.keys, signal);
    if action == Some(Action::Volume) {
        if signal.starts_with("ff02/") {
            HELD.store(signal.starts_with("ff02/040001"), Relaxed);
        }
        if !VOLUME.swap(true, Relaxed) {
            job(Job::Key(Action::Volume));
        }
        return false;
    }
    // Ordinary shortcuts pass through here too; only bursts with a meaning are noted.
    if action.is_some() || !signal.starts_with("keys/") {
        log::write(format!("heard {signal}: {action:?}"));
    }
    match action {
        Some(a) if !listen::teaching() => {
            job(Job::Key(a));
            a.ours()
        }
        _ => false,
    }
}

/// Runs until the user quits. If another copy already runs, that one is asked to open the window instead.
pub fn run(open: bool) {
    if open {
        replace();
    }
    unsafe {
        let one = CreateMutexW(None, false, w!("Local\\AileronTray"));
        if one.is_err() || GetLastError() == ERROR_ALREADY_EXISTS {
            log::write("already running");
            if open {
                tell(OPEN);
            }
            return;
        }
        _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let module = GetModuleHandleW(None).unwrap_or_default().into();
        let arrow = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        for (name, proc) in [(CLASS, on_message as unsafe extern "system" fn(_, _, _, _) -> _), (POPUP, on_popup)] {
            RegisterClassExW(&WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(proc), hInstance: module, lpszClassName: name, hCursor: arrow, ..Default::default() });
        }
        let Ok(hwnd) = CreateWindowExW(WINDOW_EX_STYLE(0), CLASS, w!("Aileron tray"), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, Some(module), None) else { return };
        let style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let Ok(popup) = CreateWindowExW(style, POPUP, w!(""), WS_POPUP, 0, 0, 10, 10, None, None, Some(module), None) else { return };
        // Explorer runs without admin rights; let its "taskbar is back" message through.
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        _ = ChangeWindowMessageFilterEx(hwnd, taskbar_created, MSGFLT_ALLOW, None);
        _ = RegisterPowerSettingNotification(hwnd.into(), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);

        let (send, jobs) = channel();
        _ = JOBS.set(send);
        let me = hwnd.0 as isize;
        thread::spawn(move || work(jobs, me));

        STATE.set(Some(State { cfg: Config::load(&config::file()).unwrap_or_default(), popup, shown: None, hook: None, events: None, taskbar_created, screen_on: true, tries: 0 }));
        listen::register(hwnd);
        tune();
        job(Job::Icon(false));
        watch_temp(hwnd);
        job(Job::Refresh(0));
        // By then everything that is only needed for starting is done.
        _ = SetTimer(Some(hwnd), SLIM_TIMER, 15_000, None);
        thread::spawn(autostart::refresh);
        thread::spawn(|| watch::run(|s, on| job(Job::Flipped(s, on))));
        if open {
            job(Job::Open);
        }
        log::write(format!("ready on a {}", Screen::now()));
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            DispatchMessageW(&m);
        }
        log::write("tray ended");
    }
}

/// Watches only the channels the current keys need.
fn tune() {
    STATE.with_borrow_mut(|s| {
        let Some(s) = s else { return };
        let uses = |c: &str| HANDLED.iter().any(|h| signal_of(&s.cfg.keys, h.0).is_some_and(|x| x.starts_with(c)));
        let cfg = s.cfg.clone();
        s.hook = None;
        // Always, because the volume keys come this way.
        s.hook = Hook::new(Box::new(move |x| heard(&cfg, x)));
        let cfg = s.cfg.clone();
        s.events = None;
        s.events = if uses("wmi/") { Some(Events::new(move |x| _ = heard(&cfg, &x))) } else { None };
    });
}

fn note(s: &str) -> [u16; 128] {
    let mut out = [0; 128];
    for (o, c) in out[..127].iter_mut().zip(s.encode_utf16()) {
        *o = c;
    }
    out
}

/// What the icon looks like.
#[derive(Clone, Copy, PartialEq)]
enum Face {
    /// The logo. On a light taskbar it needs its black tile to be seen.
    Logo { tile: bool },
    Number(u16, [u8; 3]),
}

/// The icon as the taskbar has it. Talking to the taskbar can take a while, so this is the worker's, and only for real changes.
struct Icon {
    hwnd: HWND,
    /// The text, the picture and its size.
    shown: Option<(String, Face, i32)>,
    temp: Option<u16>,
}

impl Icon {
    fn update(&mut self, cfg: &Config) {
        let name = cfg.mode(cfg.active).map_or("", |m| &m.name);
        let temp = self.temp.filter(|_| cfg.settings.temp_in_tray).map(|c| if cfg.settings.fahrenheit { c * 9 / 5 + 32 } else { c });
        let size = icon_size();
        let new = match temp {
            Some(t) => (format!("Aileron: {name}, CPU {t}°"), Face::Number(t, cfg.settings.accent), size),
            None => (format!("Aileron: {name}"), Face::Logo { tile: light_taskbar() }, size),
        };
        if self.shown.as_ref() == Some(&new) {
            return;
        }
        let mut data = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP, uCallbackMessage: ICON, szTip: note(&new.0), ..Default::default() };
        let same = self.shown.as_ref().is_some_and(|s| (s.1, s.2) == (new.1, new.2));
        if same {
            data.uFlags = NIF_TIP;
        } else {
            let face = match new.1 {
                Face::Logo { tile } => win::icon(size, if tile { win::ON_BLACK } else { win::BARE }),
                Face::Number(t, accent) => number(t, accent, size),
            };
            data.hIcon = face.inspect_err(|e| log::write(format!("no icon: {e:?}"))).unwrap_or_default();
        }
        unsafe {
            if !Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() {
                let ok = Shell_NotifyIconW(NIM_ADD, &data).as_bool();
                log::write(format!("tray icon {}", if ok { "added" } else { "refused" }));
            }
            // Windows keeps its own copy.
            _ = DestroyIcon(data.hIcon);
        }
        self.shown = Some(new);
    }
}

/// Whether the user picked a light taskbar.
fn light_taskbar() -> bool {
    let (mut light, mut size) = (0u32, 4);
    let at = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, at, w!("SystemUsesLightTheme"), RRF_RT_REG_DWORD, None, Some((&raw mut light).cast()), Some(&mut size)) };
    ok.is_ok() && light != 0
}

fn icon_size() -> i32 {
    unsafe { GetSystemMetricsForDpi(SM_CXSMICON, Screen::now().dpi) }.clamp(16, 64)
}

/// The temperature as an icon in the accent color.
fn number(n: u16, accent: [u8; 3], size: i32) -> windows::core::Result<HICON> {
    let color: Vec<u8> = digits(n, size)?.into_iter().flat_map(|a| [accent[2], accent[1], accent[0], a]).collect();
    let mask = vec![0u8; (size as usize).div_ceil(16) * 2 * size as usize];
    unsafe { CreateIcon(None, size, size, 1, 32, mask.as_ptr(), color.as_ptr()) }
}

/// Draws white digits on black and returns the brightness of each pixel, which becomes its opacity.
fn digits(n: u16, size: i32) -> windows::core::Result<Vec<u8>> {
    unsafe {
        let dc = CreateCompatibleDC(None);
        let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: size, biHeight: -size, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let made = CreateDIBSection(Some(dc), &BITMAPINFO { bmiHeader: head, ..Default::default() }, DIB_RGB_COLORS, &mut bits, None, 0);
        let done = made.and_then(|bmp| {
            let old = SelectObject(dc, bmp.into());
            // Three digits only fit if they are smaller.
            let tall = if n > 99 { size * 5 / 8 } else { size * 7 / 8 };
            let f = CreateFontW(-tall, 0, 0, 0, 700, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, w!("Segoe UI"));
            let old_font = SelectObject(dc, f.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, rgb([255; 3]));
            let mut r = RECT { left: 0, top: 0, right: size, bottom: size };
            DrawTextW(dc, &mut n.to_string().encode_utf16().collect::<Vec<_>>(), &mut r, DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX | DT_NOCLIP);
            _ = GdiFlush();
            let pixels = std::slice::from_raw_parts(bits.cast::<[u8; 4]>(), (size * size) as usize);
            let alpha = pixels.iter().map(|p| p[1]).collect();
            SelectObject(dc, old_font);
            _ = DeleteObject(f.into());
            SelectObject(dc, old);
            _ = DeleteObject(bmp.into());
            Ok(alpha)
        });
        _ = DeleteDC(dc);
        done
    }
}

/// Reads the temperature only while it is shown and the screen is on.
fn watch_temp(hwnd: HWND) {
    let on = STATE.with_borrow(|s| s.as_ref().is_some_and(|s| s.cfg.settings.temp_in_tray && s.screen_on));
    unsafe {
        if on {
            _ = SetTimer(Some(hwnd), TEMP_TIMER, TEMP_EVERY, None);
            job(Job::Temperature);
        } else {
            _ = KillTimer(Some(hwnd), TEMP_TIMER);
        }
    }
}

fn menu(hwnd: HWND) {
    let cfg = Config::load(&config::file()).unwrap_or_default();
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        for (i, m) in cfg.modes.iter().enumerate() {
            let on = if m.id == cfg.active { MF_CHECKED } else { MF_UNCHECKED };
            // A single & would underline the next letter.
            _ = AppendMenuW(menu, MF_STRING | on, CMD_MODE + i, &HSTRING::from(m.name.replace('&', "&&")));
        }
        _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        _ = AppendMenuW(menu, MF_STRING, CMD_OPEN, w!("Open dashboard"));
        _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, w!("Quit"));
        let mut p = POINT::default();
        _ = GetCursorPos(&mut p);
        // Without this the menu stays open when clicking elsewhere.
        _ = SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, p.x, p.y, None, hwnd, None).0 as usize;
        _ = DestroyMenu(menu);
        match picked {
            CMD_OPEN => job(Job::Open),
            CMD_QUIT => {
                close_window();
                _ = DestroyWindow(hwnd);
            }
            n if n >= CMD_MODE => {
                if let Some(m) = cfg.modes.get(n - CMD_MODE) {
                    job(Job::Mode(m.id));
                }
            }
            _ => {}
        }
    }
}

const GUID_CONSOLE_DISPLAY_STATE: GUID = GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);

unsafe extern "system" fn on_message(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_INPUT => {
                if let Some(signal) = listen::raw_signal(l) {
                    STATE.with_borrow(|s| _ = s.as_ref().is_some_and(|s| heard(&s.cfg, &signal)));
                }
            }
            ICON => match l.0 as u32 {
                WM_LBUTTONUP => job(Job::Open),
                WM_RBUTTONUP => menu(hwnd),
                _ => {}
            },
            OPEN => job(Job::Open),
            RELOAD => {
                if let Ok(cfg) = Config::load(&config::file()) {
                    let other_keys = STATE.with_borrow_mut(|s| s.as_mut().is_some_and(|s| std::mem::replace(&mut s.cfg, cfg).keys != s.cfg.keys));
                    if other_keys {
                        tune();
                    }
                    job(Job::Icon(false));
                    watch_temp(hwnd);
                }
            }
            CLOSED => {
                log::write("window closed, saying so");
                job(Job::Closed);
            }
            LISTEN_AGAIN => _ = SetTimer(Some(hwnd), VOLUME_TIMER, 80, None),
            SHOW_POPUP => show_popup(hwnd),
            // The screen has another size or scale now. Handled later, because this can arrive in the middle of moving a pop-out.
            WM_DISPLAYCHANGE | WM_DPICHANGED => _ = PostMessageW(Some(hwnd), REFIT, WPARAM(0), LPARAM(0)),
            REFIT => {
                log::write(format!("now on a {}", Screen::now()));
                refit();
                job(Job::Icon(false));
            }
            SLIDE => slide(),
            // Wait until the key is up again, or letting go would wake the screen.
            SCREEN_OFF => _ = SetTimer(Some(hwnd), if w.0 == 1 { NAP_TIMER } else { OFF_TIMER }, 700, None),
            TRY_AGAIN => {
                STATE.with_borrow_mut(|s| if let Some(s) = s { s.tries = w.0 as u8 });
                _ = SetTimer(Some(hwnd), REFRESH_TIMER, 5000, None);
            }
            WM_TIMER if w.0 == TEMP_TIMER => job(Job::Temperature),
            WM_TIMER => {
                _ = KillTimer(Some(hwnd), w.0);
                match w.0 {
                    HIDE_TIMER => put_away(hwnd, true),
                    SLIM_TIMER => win::slim(),
                    VOLUME_TIMER => job(Job::CheckVolume),
                    REFRESH_TIMER => job(Job::Refresh(STATE.with_borrow(|s| s.as_ref().map_or(0, |s| s.tries)))),
                    OFF_TIMER | NAP_TIMER => {
                        // On laptops like this one a dark screen also means sleep, unless something asks to stay awake.
                        if w.0 == OFF_TIMER {
                            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
                        }
                        const OFF: isize = 2;
                        DefWindowProcW(hwnd, WM_SYSCOMMAND, WPARAM(SC_MONITORPOWER as usize), LPARAM(OFF));
                    }
                    _ => {}
                }
            }
            WM_POWERBROADCAST if w.0 as u32 == PBT_POWERSETTINGCHANGE && l.0 != 0 => {
                let s = &*(l.0 as *const POWERBROADCAST_SETTING);
                if s.PowerSetting == GUID_CONSOLE_DISPLAY_STATE {
                    let on = s.Data[0] != 0;
                    if s.Data[0] == 1 {
                        // The screen is back on, so normal sleep rules apply again.
                        SetThreadExecutionState(ES_CONTINUOUS);
                    }
                    let changed = STATE.with_borrow_mut(|s| s.as_mut().is_some_and(|s| std::mem::replace(&mut s.screen_on, on) != on));
                    if changed {
                        watch_temp(hwnd);
                        if on {
                            // On this laptop sleep starts with a dark screen, so this is also how it wakes.
                            PostMessageW(Some(hwnd), TRY_AGAIN, WPARAM(0), LPARAM(0)).ok();
                        }
                    }
                }
                return LRESULT(1);
            }
            WM_POWERBROADCAST if w.0 as u32 == PBT_APMRESUMEAUTOMATIC => {
                _ = PostMessageW(Some(hwnd), TRY_AGAIN, WPARAM(0), LPARAM(0));
                return LRESULT(1);
            }
            // The user may have picked a light or dark taskbar.
            WM_SETTINGCHANGE => job(Job::Icon(false)),
            WM_ENDSESSION if w.0 != 0 => log::write("Windows is signing out"),
            WM_CLOSE => {
                log::write("asked to quit");
                _ = DestroyWindow(hwnd);
            }
            WM_DESTROY => {
                _ = Shell_NotifyIconW(NIM_DELETE, &NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() });
                STATE.set(None);
                PostQuitMessage(0);
            }
            m if m != 0 && STATE.with_borrow(|s| s.as_ref().is_some_and(|s| s.taskbar_created == m)) => job(Job::Icon(true)),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        if msg == WM_INPUT { DefWindowProcW(hwnd, msg, w, l) } else { LRESULT(0) }
    }
}

// --- The notification: an island that slides out of the right edge of the screen. ---

/// The main screen, where the taskbar and the pop-outs are. Asked for each time, because it changes with a monitor or
/// another resolution, while the scale Windows gives the whole program stays what it was at the start.
#[derive(Clone, Copy, PartialEq)]
struct Screen {
    width: i32,
    height: i32,
    dpi: u32,
}

impl Screen {
    fn now() -> Self {
        let (mut dpi, mut same) = (0, 0);
        unsafe {
            let main = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
            _ = GetDpiForMonitor(main, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
            Self { width: GetSystemMetrics(SM_CXSCREEN), height: GetSystemMetrics(SM_CYSCREEN), dpi: dpi.max(96) }
        }
    }
}

impl std::fmt::Display for Screen {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} x {} screen at {}%", self.width, self.height, self.dpi * 100 / 96)
    }
}

/// A notification and its picture for one screen.
struct Drawn {
    what: Say,
    picture: Picture,
    screen: Screen,
}

impl Drawn {
    fn new(what: Say) -> Self {
        let screen = Screen::now();
        Self { picture: island::draw(&what, island::scale(screen.width, screen.height, screen.dpi)), what, screen }
    }
}

/// A picture that Windows can put on the screen, and where it is on its way.
struct Shown {
    what: Say,
    screen: Screen,
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    width: i32,
    height: i32,
    /// A click opens the window.
    opens: bool,
    since: Instant,
    leaving: bool,
    /// How many of its pixels are out.
    out: i32,
    mover: Option<Mover>,
}

/// Asks for one step after another until it is dropped.
struct Mover(Arc<AtomicBool>);

impl Mover {
    /// One step for every picture the screen shows. Windows' own timers are too coarse to look smooth.
    fn new(hwnd: HWND) -> Self {
        let on = Arc::new(AtomicBool::new(true));
        let (go, me) = (on.clone(), hwnd.0 as isize);
        thread::spawn(move || {
            while go.load(Relaxed) {
                let start = Instant::now();
                // Sleeps until the next picture. If it doesn't, something else has to.
                _ = unsafe { DwmFlush() };
                if start.elapsed() < Duration::from_millis(3) {
                    thread::sleep(Duration::from_millis(8));
                }
                _ = unsafe { PostMessageW(Some(HWND(me as _)), SLIDE, WPARAM(0), LPARAM(0)) };
            }
        });
        Self(on)
    }
}

impl Drop for Mover {
    fn drop(&mut self) {
        self.0.store(false, Relaxed);
    }
}

impl Shown {
    fn new(Drawn { what, picture: p, screen }: Drawn) -> Option<Self> {
        let (width, height) = (p.width as i32, p.height as i32);
        unsafe {
            let dc = CreateCompatibleDC(None);
            let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: width, biHeight: -height, biPlanes: 1, biBitCount: 32, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            let made = CreateDIBSection(Some(dc), &BITMAPINFO { bmiHeader: head, ..Default::default() }, DIB_RGB_COLORS, &mut bits, None, 0);
            let Some(bitmap) = made.ok().filter(|_| !bits.is_null()) else {
                _ = DeleteDC(dc);
                return None;
            };
            std::ptr::copy_nonoverlapping(p.pixels.as_ptr(), bits.cast(), p.pixels.len());
            let old = SelectObject(dc, bitmap.into());
            Some(Self { what, screen, dc, bitmap, old, width, height, opens: p.opens, since: Instant::now(), leaving: false, out: 0, mover: None })
        }
    }
    /// Shows the first pixels of each row against the edge, so nothing reaches a second screen.
    fn place(&mut self, popup: HWND, part: f32) {
        self.out = ((self.width as f32 * part) as i32).clamp(1, self.width);
        unsafe {
            let at = POINT { x: self.screen.width - self.out, y: (self.screen.height - self.height) / 2 };
            let how = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            _ = UpdateLayeredWindow(popup, None, Some(&at), Some(&SIZE { cx: self.out, cy: self.height }), Some(self.dc), Some(&POINT::default()), COLORREF(0), Some(&how), ULW_ALPHA);
        }
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            _ = DeleteObject(self.bitmap.into());
            _ = DeleteDC(self.dc);
        }
    }
}

/// How long the island takes to come out and to leave, in milliseconds.
const COMING: f32 = 150.0;
const LEAVING: f32 = 150.0;
/// How much of it is there from the first moment, so a key press is answered at once.
const HEAD_START: f32 = 0.4;

/// Windows has a switch for people who don't want things to move.
fn moving() -> bool {
    let mut on = windows::core::BOOL(1);
    _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    on.as_bool()
}

fn show_popup(hwnd: HWND) {
    let Some(mut next) = NEXT.lock().ok().and_then(|mut n| n.take()) else { return };
    if next.screen != Screen::now() {
        next = Drawn::new(next.what);
    }
    let time = next.what.time();
    STATE.with_borrow_mut(|s| {
        let Some(s) = s else { return };
        let Some(mut new) = Shown::new(next) else { return };
        // One that is already out just changes. A leaving one comes back from where it is.
        let part = s.shown.as_ref().map_or(0.0, |o| o.out as f32 / o.width as f32).max(HEAD_START);
        let still = part >= 1.0 || !moving();
        if !still {
            // Where on the way out it would be this far.
            let done = 1.0 - (1.0 - part).cbrt();
            new.since = Instant::now() - Duration::from_millis((done * COMING) as u64);
        }
        new.mover = s.shown.as_mut().and_then(|o| o.mover.take()).filter(|_| !still);
        new.place(s.popup, if still { 1.0 } else { part });
        unsafe {
            _ = SetWindowPos(s.popup, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            _ = SetTimer(Some(hwnd), HIDE_TIMER, time, None);
        }
        if !still {
            new.mover.get_or_insert_with(|| Mover::new(hwnd));
        }
        s.shown = Some(new);
    });
}

/// Draws a pop-out again if the screen changed under it, like when the new mode switches to a monitor.
fn refit() {
    STATE.with_borrow_mut(|s| {
        let Some(State { popup, shown: Some(old), .. }) = s else { return };
        if old.screen == Screen::now() {
            return;
        }
        let Some(mut new) = Shown::new(Drawn::new(old.what.clone())) else { return };
        (new.since, new.leaving, new.mover) = (old.since, old.leaving, old.mover.take());
        new.place(*popup, old.out as f32 / old.width as f32);
        *old = new;
    });
}

/// One step of coming or leaving.
fn slide() {
    STATE.with_borrow_mut(|s| {
        let Some(State { popup, shown, .. }) = s else { return };
        let Some(i) = shown.as_mut().filter(|i| i.mover.is_some()) else { return };
        let t = i.since.elapsed().as_secs_f32() * 1000.0 / if i.leaving { LEAVING } else { COMING };
        let part = if i.leaving { 1.0 - t.min(1.0).powi(3) } else { 1.0 - (1.0 - t.min(1.0)).powi(3) };
        i.place(*popup, part);
        if t >= 1.0 {
            i.mover = None;
            if i.leaving {
                _ = unsafe { ShowWindow(*popup, SW_HIDE) };
                // Its memory goes with it.
                *shown = None;
            }
        }
    });
}

/// Sends the island away. If it only ran out of time, it waits while the pointer is on it.
fn put_away(hwnd: HWND, wait: bool) {
    STATE.with_borrow_mut(|s| {
        let Some(State { popup, shown: Some(i), .. }) = s else { return };
        if i.leaving {
            return;
        }
        unsafe {
            let (mut p, mut r) = (POINT::default(), RECT::default());
            if wait && GetCursorPos(&mut p).is_ok() && GetWindowRect(*popup, &mut r).is_ok() && PtInRect(&r, p).as_bool() {
                _ = SetTimer(Some(hwnd), HIDE_TIMER, 600, None);
                return;
            }
            i.leaving = true;
            i.since = if moving() { Instant::now() } else { Instant::now() - Duration::from_secs(1) };
        }
        i.mover.get_or_insert_with(|| Mover::new(hwnd));
    });
}

unsafe extern "system" fn on_popup(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        // A click never takes the keyboard away from what the user is doing.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONUP => {
            if STATE.with_borrow(|s| s.as_ref().and_then(|s| s.shown.as_ref()).is_some_and(|i| i.opens)) {
                job(Job::Open);
            }
            if let Some(tray) = tray() {
                put_away(tray, false);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            _ = unsafe { PostMessageW(tray(), REFIT, WPARAM(0), LPARAM(0)) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

fn rgb(c: [u8; 3]) -> COLORREF {
    COLORREF(u32::from_le_bytes([c[0], c[1], c[2], 0]))
}

// --- The worker. Slow Windows calls happen here, so keys and typing never wait. ---

fn work(jobs: Receiver<Job>, hwnd: isize) {
    unsafe { _ = CoInitializeEx(None, COINIT_MULTITHREADED) };
    let post = move |m, w| _ = unsafe { PostMessageW(Some(HWND(hwnd as _)), m, WPARAM(w), LPARAM(0)) };
    let put = move |what: &Say| {
        say(what);
        post(SHOW_POPUP, 0);
    };
    let show = move |what: &Say| {
        log::write(format!("said {}", what.brief()));
        put(what);
    };
    // Fails quietly right after signing in, because the firmware may not be up yet.
    let hands = Hands::new(move |a| match a {
        Answer::Temperature(t) => job(Job::Warm(t)),
        Answer::Mux(m) => _ = GPU.lock().map(|mut g| *g = m),
        Answer::Failed(e) => match TRY.load(Relaxed) {
            n @ 1..TRIES => post(TRY_AGAIN, n as usize),
            _ => show(&Say::failed(e)),
        },
        Answer::Done | Answer::Readings(_) | Answer::Check(_) => {}
    });
    let mut icon = Icon { hwnd: HWND(hwnd as _), shown: None, temp: None };
    let (mut brightness, mut wifi, mut volume) = (Brightness::default(), Wifi::default(), Volume::default());
    // The volume as last shown, and when a key last had to do with it.
    let (mut loud, mut pressed) = (None, Instant::now());
    let mut book = Book::default();
    for j in jobs {
        // A file that can't be read is never saved over; keys that don't save anything still work.
        let broken = !book.look();
        let cfg = &mut book.cfg;
        let (accent, popouts) = (cfg.settings.accent, cfg.settings.popouts);
        let mut save = false;
        // Pop-outs that come before the work, because the work takes the screen or a while.
        let first = match j {
            Job::Key(Action::Dashboard) if !window_in_front() => Some(Say::dashboard(accent)),
            _ => None,
        };
        if let Some(s) = first.filter(|_| popouts) {
            show(&s);
        }
        let said = match j {
            Job::Mode(_) | Job::Key(Action::NextMode | Action::NextFan) if broken => Some(Err("The settings file can't be read.".into())),
            Job::Refresh(_) if broken => None,
            Job::Refresh(tries) => {
                TRY.store(tries + 1, Relaxed);
                refresh(cfg).into_iter().for_each(|c| hands.renew(c));
                None
            }
            Job::Temperature => {
                hands.temperature();
                None
            }
            Job::Warm(t) => {
                icon.temp = Some(t);
                icon.update(cfg);
                None
            }
            Job::Icon(lost) => {
                if lost {
                    icon.shown = None;
                }
                icon.update(cfg);
                None
            }
            Job::Mode(_) | Job::Key(Action::NextMode) => {
                save = true;
                let id = if let Job::Mode(id) = j { id } else { cfg.next_mode() };
                Some(Ok(use_mode(cfg, id, &hands)))
            }
            Job::Key(Action::NextFan) => {
                save = true;
                Some(Ok(next_fan(cfg, &hands)))
            }
            Job::Key(Action::Wifi) => Some(wifi.toggle(move |e| show(&Say::failed(e))).map(|on| Say::wifi(on, accent))),
            Job::Key(Action::BrightnessDown) => Some(brightness.step(-10).map(|b| Say::brightness(b, accent))),
            Job::Key(Action::BrightnessUp) => Some(brightness.step(10).map(|b| Say::brightness(b, accent))),
            Job::Key(Action::Volume) => {
                VOLUME.store(false, Relaxed);
                if popouts {
                    match volume.after_press() {
                        Ok(v) => {
                            (loud, pressed) = (Some(v), Instant::now());
                            put(&Say::volume(v.0, v.1, accent));
                            post(LISTEN_AGAIN, 0);
                        }
                        // Without speakers there is nothing to say.
                        Err(e) => log::write(format!("no volume: {}", e.message())),
                    }
                }
                None
            }
            Job::CheckVolume => {
                if let Ok(v) = volume.now() {
                    let moved = loud.replace(v) != Some(v);
                    if moved {
                        put(&Say::volume(v.0, v.1, accent));
                    }
                    // Until the key is up and Windows is done with it. If the keyboard never says so, not forever.
                    let held = HELD.load(Relaxed) && pressed.elapsed() < Duration::from_secs(6);
                    if moved || held || pressed.elapsed() < Duration::from_millis(300) {
                        post(LISTEN_AGAIN, 0);
                    } else {
                        // Only where it ended, or a held key would fill the log.
                        log::write(format!("volume {}{}", v.0, if v.1 { ", muted" } else { "" }));
                    }
                }
                None
            }
            Job::Key(Action::Backlight(level)) => Some(Ok(Say::backlight(level, accent))),
            Job::Flipped(Switch::Touchpad, on) => Some(Ok(Say::touchpad(on, accent))),
            Job::Flipped(Switch::Airplane, on) => Some(Ok(Say::airplane(on, accent))),
            Job::Closed => Some(Ok(Say::in_tray(accent))),
            Job::Key(Action::DisplayOff) => {
                post(SCREEN_OFF, 0);
                None
            }
            Job::Key(Action::Sleep) => {
                // Laptops with Modern Standby refuse this and sleep when their screen goes dark.
                if !win::sleep() {
                    post(SCREEN_OFF, 1);
                }
                None
            }
            // Pressed again, it puts the window away.
            Job::Key(Action::Dashboard) if cfg.settings.keep_in_tray && window_in_front() => {
                close_window();
                None
            }
            Job::Key(Action::Dashboard) | Job::Open => open_window().err().map(Err),
        };
        if let Some(said) = said {
            // A mode that turns pop-outs off still says so itself, or the key would seem dead. Failures are always shown.
            let quiet = !popouts && !cfg.settings.popouts;
            match said {
                Ok(s) if quiet => log::write(format!("kept quiet about {}", s.brief())),
                Ok(s) => show(&s),
                Err(e) => show(&Say::failed(e)),
            }
        }
        // The user has the answer by now, so this can take as long as it takes.
        if save {
            if let Err(e) = book.save() {
                show(&Say::failed(format!("Couldn't save: {e}")));
            }
            // An open window shows it right away.
            if let Some(w) = window() {
                _ = unsafe { PostMessageW(Some(w), LOOK_AGAIN, WPARAM(0), LPARAM(0)) };
            }
            icon.update(&book.cfg);
        }
    }
}

/// The settings, read again only when the file is a different one.
#[derive(Default)]
struct Book {
    cfg: Config,
    seen: Option<SystemTime>,
    readable: bool,
}

impl Book {
    fn date() -> Option<SystemTime> {
        config::file().metadata().and_then(|m| m.modified()).ok()
    }
    /// Makes sure `cfg` is current. False if the file can't be read.
    fn look(&mut self) -> bool {
        let now = Self::date();
        if now.is_none() || now != self.seen {
            self.seen = now;
            let read = Config::load(&config::file());
            self.readable = read.is_ok();
            self.cfg = read.unwrap_or_default();
        }
        self.readable
    }
    fn save(&mut self) -> std::io::Result<()> {
        self.cfg.save(&config::file())?;
        self.seen = Self::date();
        Ok(())
    }
}

/// The change goes on in the background, so the pop-up shows at once. If something fails, another one says so.
fn use_mode(cfg: &mut Config, id: u32, hands: &Hands) -> Say {
    cfg.switch(id);
    TRY.store(0, Relaxed);
    plan(cfg, id).into_iter().for_each(|c| hands.apply(c));
    let gpu = GPU.lock().ok().and_then(|g| *g);
    let restart = mux_needed(gpu, cfg, id).is_some();
    cfg.mode(id).map(|m| Say::mode(cfg, m, restart)).unwrap_or_default()
}

fn next_fan(cfg: &mut Config, hands: &Hands) -> Say {
    let id = cfg.next_curve().id;
    cfg.fan_override = Some(id);
    TRY.store(0, Relaxed);
    if let Some(fan) = cfg.fan(id) {
        hands.apply(Change::Fans(fan));
    }
    Say::fans(cfg, id)
}

/// Draws the next notification. The tray shows it once it is told to.
fn say(what: &Say) {
    let next = Drawn::new(what.clone());
    if let Ok(mut n) = NEXT.lock() {
        *n = Some(next);
    }
}

fn window() -> Option<HWND> {
    unsafe { FindWindowW(WINDOW_CLASS, TITLE) }.ok()
}
/// Takes the window off the screen at once and gives up its name, so opening the app again right away starts a new one.
pub fn hide_window() {
    if let Some(w) = window() {
        unsafe {
            _ = ShowWindow(w, SW_HIDE);
            _ = SetWindowTextW(w, w!(""));
        }
    }
}
fn window_in_front() -> bool {
    window().is_some_and(|w| w == unsafe { GetForegroundWindow() })
}
/// A window opened with a key starts behind the program in use, and then the next press would only bring it forward.
/// The tray heard the key, so Windows lets it do this.
pub fn come_forward(w: HWND) {
    if w != unsafe { GetForegroundWindow() } {
        tell(OPEN);
    }
}
fn close_window() {
    if let Some(w) = window() {
        log::write("putting the window away");
        close(w);
    }
}

fn open_window() -> Result<(), String> {
    unsafe {
        if let Some(w) = window() {
            if IsIconic(w).as_bool() {
                _ = ShowWindow(w, SW_RESTORE);
            }
            // Windows only lets a program come forward right after input.
            listen::tap_nothing();
            let ok = SetForegroundWindow(w).as_bool();
            log::write(format!("bringing the window forward{}", if ok { "" } else { " was refused" }));
            return Ok(());
        }
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Command::new(exe).arg("--window").spawn().map(drop).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_temperature_fits_in_the_icon() {
        for (n, size) in [(57, 16), (57, 32), (134, 16), (134, 32)] {
            let a = digits(n, size).unwrap();
            let row = |y: i32| &a[(y * size) as usize..((y + 1) * size) as usize];
            for y in 0..size {
                println!("{}", row(y).iter().map(|v| [' ', '.', '+', '#'][*v as usize / 64]).collect::<String>());
            }
            assert!(a.iter().filter(|v| **v > 200).count() > size as usize);
            // Nothing is cut off at the top or bottom.
            assert!(row(0).iter().chain(row(size - 1)).all(|v| *v < 128), "{n} at {size}");
        }
    }
}
