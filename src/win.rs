//! The real laptop. Sensors come from the firmware through WMI, everything else from Windows itself.
//! Only the methods named in this file are ever called.
use crate::{
    app::Seen,
    autostart,
    config::{Display, Mux, Power},
    ec::{Check, Ec, Fan},
    firmware::{Firmware, Methods, connect, field, first, missing},
    flip::Flip,
    hands::{Answer, Hands},
    hw::{Change, Drive, Hardware, Readings, Result, rpm},
    listen::Learner,
    log, smart, tray,
};
use std::{
    ffi::c_void,
    fs::File,
    os::windows::io::AsRawHandle,
    sync::{
        Arc, Mutex,
        atomic::{AtomicIsize, Ordering::Relaxed},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState},
    Win32::{
        Devices::Display::*,
        Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Dwm::{DWMSBT_TRANSIENTWINDOW, DWMWA_CLOAKED, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmGetWindowAttribute, DwmSetWindowAttribute},
        Media::Audio::{Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender},
        Security::{AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES},
        System::{
            Com::{CLSCTX_ALL, CoCreateInstance},
            Diagnostics::ToolHelp::*,
            IO::DeviceIoControl,
            LibraryLoader::{GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
            Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
            Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS, SetSuspendState},
            Shutdown::{EWX_REBOOT, ExitWindowsEx, SHTDN_REASON_FLAG_PLANNED, SHTDN_REASON_MAJOR_HARDWARE},
            SystemInformation::{GetSystemTimePreciseAsFileTime, GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes, OpenProcessToken, SetProcessWorkingSetSize},
            Wmi::IWbemServices,
        },
        UI::{HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi}, WindowsAndMessaging::*},
    },
    core::{GUID, PCSTR, PCWSTR, s, w},
};

/// How busy the NVIDIA chip is. Uses the library its driver installs.
struct Nvml {
    device: *mut c_void,
    usage: unsafe extern "C" fn(*mut c_void, *mut [u32; 2]) -> i32,
    shutdown: unsafe extern "C" fn() -> i32,
}

impl Nvml {
    fn open() -> Option<Self> {
        unsafe {
            let lib = LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let f = |name: PCSTR| GetProcAddress(lib, name);
            // Signatures from NVIDIA's nvml.h.
            let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(f(s!("nvmlInit_v2"))?);
            let find: unsafe extern "C" fn(u32, *mut *mut c_void) -> i32 = std::mem::transmute(f(s!("nvmlDeviceGetHandleByIndex_v2"))?);
            let usage = std::mem::transmute::<_, unsafe extern "C" fn(*mut c_void, *mut [u32; 2]) -> i32>(f(s!("nvmlDeviceGetUtilizationRates"))?);
            let shutdown: unsafe extern "C" fn() -> i32 = std::mem::transmute(f(s!("nvmlShutdown"))?);
            if init() != 0 {
                return None;
            }
            // From here on, dropping it shuts it down again.
            let mut nvml = Self { device: std::ptr::null_mut(), usage, shutdown };
            (find(0, &mut nvml.device) == 0).then_some(nvml)
        }
    }
    fn load(&self) -> Option<u8> {
        let mut v = [0u32; 2];
        (unsafe { (self.usage)(self.device, &mut v) } == 0).then_some(v[0].min(100) as u8)
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        unsafe { (self.shutdown)() };
    }
}

/// Asks for the NVIDIA chip's load without being the reason it stays awake.
#[derive(Default)]
struct Gpu {
    nvml: Option<Nvml>,
    /// Without NVIDIA's library there is no point in trying again.
    none: bool,
    /// How many readings in a row it had nothing to do.
    idle: u32,
    /// Left alone until then, unless it gets warmer than this.
    rest: Option<(Instant, u16)>,
}

impl Gpu {
    /// None while it sleeps.
    fn load(&mut self, temp: u16, drives_screen: bool) -> Option<u8> {
        // A sleeping chip reports no temperature. Asking the driver then would wake it.
        if temp == 0 {
            *self = Self { none: self.none, ..Default::default() };
            return None;
        }
        if let Some((until, warm)) = self.rest {
            if Instant::now() < until && temp <= warm {
                return Some(0);
            }
            self.rest = None;
        }
        if self.nvml.is_none() && !self.none {
            self.nvml = Nvml::open();
            self.none = self.nvml.is_none();
        }
        let load = self.nvml.as_ref()?.load()?;
        self.idle = if load == 0 { self.idle + 1 } else { 0 };
        if self.idle >= 7 && !drives_screen {
            self.nvml = None;
            self.rest = Some((Instant::now() + Duration::from_secs(30), temp + 2));
        }
        Some(load)
    }
}

/// What the dashboard shows.
#[derive(Default)]
pub struct Sensors {
    gpu: Gpu,
    times: Option<(u64, u64)>,
    /// Whether Gigabyte's app runs, and when that was looked up.
    rival: Option<(bool, Instant)>,
}

impl Sensors {
    pub fn read(&mut self, f: &mut Firmware, mux: Option<Mux>) -> Result<Readings> {
        // Each of these takes the laptop about 20 ms, so only what is shown is asked for.
        let (cpu, gpu, fans) = (f.get("CpuTemp")?, f.get("GpuTemp1")?, [f.get("Rpm1")?, f.get("Rpm2")?]);
        let gpu_load = self.gpu.load(gpu, mux == Some(Mux::Nvidia));
        let mut mem = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        let mut power = SYSTEM_POWER_STATUS::default();
        unsafe {
            GlobalMemoryStatusEx(&mut mem).map_err(|e| e.message())?;
            GetSystemPowerStatus(&mut power).map_err(|e| e.message())?;
        }
        // Going through all programs takes a while, and it rarely starts.
        let rival = match self.rival {
            Some((is, at)) if at.elapsed() < Duration::from_secs(60) => is,
            _ => runs("GCC.exe"),
        };
        if self.rival.is_none_or(|(_, at)| at.elapsed() >= Duration::from_secs(60)) {
            self.rival = Some((rival, Instant::now()));
        }
        Ok(Readings {
            cpu_temp: cpu as f32,
            gpu_temp: gpu as f32,
            cpu_load: self.cpu_load(),
            gpu_load,
            mem_used: mem.dwMemoryLoad as u8,
            battery: power.BatteryLifePercent.min(100),
            plugged_in: power.ACLineStatus == 1,
            rpm: fans.map(rpm),
            mux,
            rival,
        })
    }

    fn cpu_load(&mut self) -> u8 {
        let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_err() {
            return 0;
        }
        // Kernel time includes idle time.
        let now = (ticks(idle), ticks(kernel) + ticks(user));
        let was = self.times.replace(now).unwrap_or(now);
        let total = now.1.saturating_sub(was.1);
        if total == 0 { 0 } else { (100 - (now.0.saturating_sub(was.0) * 100 / total).min(100)) as u8 }
    }
}

/// What the maker calls this laptop.
fn model() -> Option<String> {
    let (mut name, mut size) = ([0u16; 128], 256);
    let read = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, w!(r"HARDWARE\DESCRIPTION\System\BIOS"), w!("SystemProductName"), RRF_RT_REG_SZ, None, Some(name.as_mut_ptr().cast()), Some(&mut size)) };
    // The size counts the zero at the end.
    read.is_ok().then(|| String::from_utf16_lossy(&name[..(size as usize / 2).saturating_sub(1)]).trim().to_string())
}

/// Whether a program with this file name is running.
fn runs(name: &str) -> bool {
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
        let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut p).is_ok();
        let mut found = false;
        while more && !found {
            let n = p.szExeFile.iter().position(|c| *c == 0).unwrap_or(p.szExeFile.len());
            found = String::from_utf16_lossy(&p.szExeFile[..n]).eq_ignore_ascii_case(name);
            more = Process32NextW(list, &mut p).is_ok();
        }
        _ = CloseHandle(list);
        found
    }
}

enum News {
    Hands(Answer),
    Drives(Vec<Drive>),
    Autostart(bool),
}

type Waker = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

pub struct Laptop {
    hands: Hands,
    send: Sender<News>,
    news: Receiver<News>,
    /// Redraws the window when there is news.
    waker: Waker,
    /// A reading was asked for and hasn't come back.
    waiting: bool,
    failed: Vec<String>,
    check: Option<Check>,
    learner: Option<Learner>,
    rival: bool,
    /// Another laptop than the one all of this was tried on.
    stranger: bool,
    drives: Option<Vec<Drive>>,
    autostart: Option<bool>,
}

impl Default for Laptop {
    fn default() -> Self {
        let (send, news) = channel();
        let waker = Waker::default();
        let (out, wake) = (send.clone(), waker.clone());
        let hands = Hands::new(move |a| tell(&out, &wake, News::Hands(a)));
        Self { hands, send, news, waker, waiting: false, failed: vec![], check: None, learner: None, rival: false, stranger: model().is_some_and(|m| !m.starts_with("AERO 16")), drives: None, autostart: None }
    }
}

fn tell(out: &Sender<News>, waker: &Waker, news: News) {
    _ = out.send(news);
    if let Ok(w) = waker.lock()
        && let Some(w) = &*w
    {
        w();
    }
}

impl Laptop {
    /// Runs something slow without holding up the window.
    fn later(&self, go: impl FnOnce() -> News + Send + 'static) {
        let (out, wake) = (self.send.clone(), self.waker.clone());
        thread::spawn(move || tell(&out, &wake, go()));
    }
}

impl Hardware for Laptop {
    fn notice(&self) -> Option<&'static str> {
        if self.rival {
            return Some("Gigabyte Control Center is running and can undo your settings. Please quit it.");
        }
        self.stranger.then_some("Only tested on the AERO 16 OLED BSF. Fan settings may not suit this laptop.")
    }
    fn wake_with(&mut self, wake: Box<dyn Fn() + Send>) {
        if let Ok(mut w) = self.waker.lock() {
            *w = Some(wake);
        }
    }

    fn ask(&mut self) {
        if !self.waiting {
            self.waiting = true;
            self.hands.read();
        }
    }
    fn read(&mut self) -> Result<Option<Readings>> {
        let mut latest = Ok(None);
        for n in self.news.try_iter() {
            match n {
                News::Hands(Answer::Readings(r)) => {
                    self.waiting = false;
                    self.rival = r.as_ref().map_or(self.rival, |r| r.rival);
                    latest = r.map(Some);
                }
                // Show right away what the change did.
                News::Hands(Answer::Done) => self.hands.read(),
                News::Hands(Answer::Failed(e)) => self.failed.push(e),
                News::Hands(Answer::Check(c)) => self.check = Some(c),
                News::Hands(Answer::Temperature(_) | Answer::Mux(_)) => {}
                News::Drives(d) => self.drives = Some(d),
                News::Autostart(on) => self.autostart = Some(on),
            }
        }
        latest
    }

    fn look_at_drives(&mut self) {
        self.later(|| News::Drives((0..16).filter_map(drive).collect()));
    }
    fn drives(&mut self) -> Option<Vec<Drive>> {
        self.drives.take()
    }

    /// Failures come back later, through `failures`.
    fn apply(&mut self, change: Change) -> Result<()> {
        self.hands.apply(change);
        Ok(())
    }
    fn failures(&mut self) -> Vec<String> {
        std::mem::take(&mut self.failed)
    }
    fn check_fans(&mut self, then: Fan) {
        self.check = Some(Check::Running("Speeding the fans up".into()));
        self.hands.check_fans(then);
    }
    fn check(&mut self) -> Option<Check> {
        match self.check {
            Some(Check::Running(_)) | None => self.check.clone(),
            _ => self.check.take(),
        }
    }
    fn look_at_autostart(&mut self) {
        self.later(|| News::Autostart(autostart::on()));
    }
    fn autostart(&mut self) -> Option<bool> {
        self.autostart.take()
    }
    fn set_autostart(&mut self, on: bool) {
        self.later(move || match autostart::set(on) {
            Ok(()) => News::Autostart(on),
            Err(e) => News::Hands(Answer::Failed(e)),
        });
    }

    fn learn(&mut self, on: bool) {
        self.learner = if on { Learner::new() } else { None };
    }
    fn heard(&mut self) -> Vec<String> {
        self.learner.as_ref().map(|l| l.signals.try_iter().collect()).unwrap_or_default()
    }
    fn saved(&mut self) {
        tray::reload();
    }
    fn leaving(&mut self) {
        tray::hide_window();
    }
    fn closing(&mut self, quit: bool) {
        self.hands.finish();
        log::write(format!("window closing, tray {}", if quit { "quits too" } else { "stays" }));
        if quit { tray::quit() } else { tray::window_closed() }
    }
    fn keys_running(&self) -> bool {
        tray::running()
    }
}

/// The changes Windows takes care of. The controller's are in `hands`.
pub fn change(change: Change) -> Result<()> {
    match change {
        Change::Power(p) => set_power(p),
        Change::Display(d) => set_display(d),
        Change::Fans(_) | Change::Charge(_) | Change::Mux(_) => Ok(()),
    }
}

/// Restarts like the Start menu does, so programs can still ask about unsaved work.
pub fn restart() -> Result<()> {
    log::write("restarting for the GPU switch");
    allow_shutdown();
    unsafe { ExitWindowsEx(EWX_REBOOT, SHTDN_REASON_MAJOR_HARDWARE | SHTDN_REASON_FLAG_PLANNED) }.map_err(|e| format!("Restart the laptop yourself to finish: {}", e.message()))
}

/// Moves the built-in screen's brightness, through the interface Windows itself offers.
/// Keeps its connection, because opening one takes longer than the change.
#[derive(Default)]
pub struct Brightness {
    link: Option<(IWbemServices, Methods)>,
    /// What it was set to last, and when. Quick presses build on that instead of asking each time.
    last: Option<(i32, Instant)>,
}

impl Brightness {
    /// Returns what it is afterwards, in percent.
    pub fn step(&mut self, by: i32) -> Result<u8> {
        // A kept connection can go stale when screens come and go.
        if self.link.is_some() && let Ok(level) = self.go(by) {
            return Ok(level);
        }
        (self.link, self.last) = (None, None);
        self.go(by).map_err(|e| format!("The brightness didn't change: {}", e.message()))
    }
    fn go(&mut self, by: i32) -> windows::core::Result<u8> {
        if self.link.is_none() {
            let services = connect()?;
            let methods = Methods::open(&services, "WmiMonitorBrightnessMethods")?;
            self.link = Some((services, methods));
        }
        let (services, methods) = self.link.as_ref().ok_or_else(missing)?;
        let now = match self.last {
            Some((level, at)) if at.elapsed() < Duration::from_secs(2) => level,
            _ => u16::try_from(&field(&first(services, "WmiMonitorBrightness")?, w!("CurrentBrightness"))?)? as i32,
        };
        let to = (now + by).clamp(0, 100);
        methods.call("WmiSetBrightness", &[(w!("Timeout"), 0), (w!("Brightness"), to)])?;
        self.last = Some((to, Instant::now()));
        Ok(to as u8)
    }
}

/// How loud Windows is. Aileron only reads this.
#[derive(Default)]
pub struct Volume(Option<(IAudioEndpointVolume, Instant)>);

impl Volume {
    /// In percent, and whether it is muted.
    pub fn now(&mut self) -> windows::core::Result<(u8, bool)> {
        // Headphones may have come or gone since the last time.
        if self.0.as_ref().is_none_or(|(_, at)| at.elapsed() > Duration::from_secs(2)) {
            let link = unsafe {
                let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                all.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate(CLSCTX_ALL, None)?
            };
            self.0 = Some((link, Instant::now()));
        }
        let (link, at) = self.0.as_mut().ok_or_else(missing)?;
        *at = Instant::now();
        unsafe { Ok(((link.GetMasterVolumeLevelScalar()? * 100.0).round() as u8, link.GetMute()?.as_bool())) }
    }
    /// What a press made of it. Windows gets the key a moment after Aileron does.
    pub fn after_press(&mut self) -> windows::core::Result<(u8, bool)> {
        let was = self.now()?;
        for _ in 0..8 {
            thread::sleep(Duration::from_millis(5));
            let is = self.now()?;
            if is != was {
                return Ok(is);
            }
        }
        // It was quicker, or there is no louder than this.
        Ok(was)
    }
}

/// Same as the Wi-Fi button in Windows' quick settings.
/// Switching the radio can take seconds, so no other key may ever wait for it.
#[derive(Default)]
pub struct Wifi {
    radio: Option<Radio>,
    flip: Flip,
}

impl Wifi {
    /// Returns at once what it is going to be. `trouble` is called if that doesn't work out.
    pub fn toggle(&mut self, trouble: impl FnOnce(String) + Send + 'static) -> Result<bool> {
        let wrong = |e: windows::core::Error| format!("Wi-Fi didn't change: {}", e.message());
        // Finding the radio takes a moment, so it is kept. One that is gone, as after a driver update, doesn't answer.
        if self.radio.as_ref().is_none_or(|r| r.State().is_err()) {
            self.radio = Some(wifi_radio().map_err(wrong)?);
        }
        let radio = self.radio.clone().ok_or("There is no Wi-Fi.")?;
        let now = radio.clone();
        let set = move |on| {
            let start = Instant::now();
            let done = radio.SetStateAsync(if on { RadioState::On } else { RadioState::Off }).and_then(|a| a.join());
            log::write(format!("Wi-Fi {} took {} ms", if on { "on" } else { "off" }, start.elapsed().as_millis()));
            match done {
                Ok(RadioAccessStatus::Allowed) => Ok(()),
                Ok(_) => Err("Windows didn't allow changing Wi-Fi.".to_string()),
                Err(e) => Err(wrong(e)),
            }
        };
        self.flip.press(move || now.State().map(|s| s == RadioState::On).map_err(wrong), set, trouble)
    }
}

fn wifi_radio() -> windows::core::Result<Radio> {
    for radio in Radio::GetRadiosAsync()?.join()? {
        if radio.Kind()? == RadioKind::WiFi {
            return Ok(radio);
        }
    }
    Err(missing())
}

/// Sleeping and restarting need a right that is off by default.
fn allow_shutdown() {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token).is_ok() {
            let mut p = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
            p.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
            if LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut p.Privileges[0].Luid).is_ok() {
                _ = AdjustTokenPrivileges(token, false, Some(&p), 0, None, None);
            }
            _ = CloseHandle(token);
        }
    }
}

/// Classic sleep. False if this laptop doesn't have it.
pub fn sleep() -> bool {
    allow_shutdown();
    unsafe { SetSuspendState(0, 0, 0) != 0 }
}

/// How long ago this program was started.
pub fn age() -> Duration {
    let (mut made, mut a, mut b, mut c) = Default::default();
    let now = unsafe {
        _ = GetProcessTimes(GetCurrentProcess(), &mut made, &mut a, &mut b, &mut c);
        GetSystemTimePreciseAsFileTime()
    };
    Duration::from_nanos(ticks(now).saturating_sub(ticks(made)) * 100)
}
fn ticks(f: FILETIME) -> u64 {
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
}

/// Gives memory back that was only needed for starting, or isn't needed for now.
pub fn slim() {
    _ = unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
}

/// How much of a window the user can see.
pub fn seen(hwnd: HWND) -> Seen {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            return Seen::Not;
        }
        if GetForegroundWindow() == hwnd {
            return Seen::InFront;
        }
        // On another desktop.
        let mut cloaked = 0u32;
        _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size_of::<u32>() as u32);
        let mut r = RECT::default();
        if cloaked != 0 || GetWindowRect(hwnd, &mut r).is_err() {
            return Seen::Not;
        }
        // Covered, if something solid is on top of it at the corners, the edges and the middle.
        let part = |from: i32, to: i32, i: i32| from + (to - from) * (1 + 7 * i) / 16;
        let covered = (0..9).all(|i| {
            let top = GetAncestor(WindowFromPoint(POINT { x: part(r.left, r.right, i % 3), y: part(r.top, r.bottom, i / 3) }), GA_ROOT);
            top != hwnd && GetWindowLongW(top, GWL_EXSTYLE) as u32 & WS_EX_LAYERED.0 == 0
        });
        if covered { Seen::Not } else { Seen::Behind }
    }
}

/// The program's own icon in the given size.
pub fn icon(size: i32, id: u16) -> windows::core::Result<HICON> {
    unsafe { LoadImageW(Some(GetModuleHandleW(None)?.into()), PCWSTR(id as usize as *const u16), IMAGE_ICON, size, size, LR_DEFAULTCOLOR) }.map(|h| HICON(h.0))
}

/// Gives a window the program's icon, sharp in both sizes Windows uses.
pub fn dress_icons(hwnd: HWND) {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        for (kind, size) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
            if let Ok(i) = icon(GetSystemMetricsForDpi(size, dpi), ON_BLACK) {
                SendMessageW(hwnd, WM_SETICON, Some(WPARAM(kind as usize)), Some(LPARAM(i.0 as isize)));
            }
        }
    }
}
/// The logo on a black tile, for the taskbar and the file. The first icon is what Explorer shows.
pub const ON_BLACK: u16 = 1;
/// The logo alone, for the notification area.
pub const BARE: u16 = 2;

/// Keeps Windows from drawing its own minimize, maximize and close buttons. It does that behind every window with a
/// system menu, also behind one without a frame, and glass lets them show through. The rest of the frame has to stay,
/// because snapping and the animations need it.
pub fn hide_buttons(hwnd: HWND) {
    unsafe {
        BEFORE.store(GetWindowLongPtrW(hwnd, GWLP_WNDPROC), Relaxed);
        SetWindowLongPtrW(hwnd, GWLP_WNDPROC, without_buttons as *const () as isize);
        SetWindowLongW(hwnd, GWL_STYLE, GetWindowLongW(hwnd, GWL_STYLE));
        _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}
/// What handled the window's messages before.
static BEFORE: AtomicIsize = AtomicIsize::new(0);

/// The style is set again whenever the window is shown or changes, so the system menu is taken out each time.
unsafe extern "system" fn without_buttons(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_STYLECHANGING && w.0 as i32 == GWL_STYLE.0 {
            (*(l.0 as *mut STYLESTRUCT)).styleNew &= !WS_SYSMENU.0;
        }
        CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(BEFORE.load(Relaxed)), hwnd, msg, w, l)
    }
}

/// Windows 11's rounded corners, for windows without a frame.
pub fn round(hwnd: HWND) {
    let how = DWMWCP_ROUND;
    _ = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const how).cast(), size_of_val(&how) as u32) };
}

/// Blurs what is behind the window without darkening it, so the app's own color decides how clear it is.
pub fn glass(hwnd: HWND) -> bool {
    #[repr(C)]
    struct Accent {
        state: u32,
        flags: u32,
        color: u32,
        animation: u32,
    }
    #[repr(C)]
    struct Attribute {
        id: u32,
        data: *mut c_void,
        size: usize,
    }
    const ACCENT_POLICY: u32 = 19;
    const ACRYLIC: u32 = 4;
    unsafe {
        round(hwnd);
        // Not in Microsoft's documentation, but the only way to a blur without their dark tint.
        let found = LoadLibraryExW(w!("user32.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok().and_then(|lib| GetProcAddress(lib, s!("SetWindowCompositionAttribute")));
        let clear = found.is_some_and(|f| {
            let set: unsafe extern "system" fn(HWND, *mut Attribute) -> i32 = std::mem::transmute(f);
            // A tint of exactly zero turns the effect off.
            let mut accent = Accent { state: ACRYLIC, flags: 0, color: 0x0100_0000, animation: 0 };
            set(hwnd, &mut Attribute { id: ACCENT_POLICY, data: (&raw mut accent).cast(), size: size_of::<Accent>() }) != 0
        });
        if !clear {
            log::write("no clear glass, trying Windows' own");
        }
        // The documented one is darker, but better than none.
        let how = DWMSBT_TRANSIENTWINDOW;
        clear || DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, (&raw const how).cast(), size_of_val(&how) as u32).is_ok()
    }
}

/// The power mode from Windows' own Settings page. Windows has no documented call for it, so it is looked up when needed.
fn set_power(p: Power) -> Result<()> {
    let want = match p {
        Power::Efficiency => GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a),
        Power::Balanced => GUID::zeroed(),
        Power::Performance => GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238),
    };
    unsafe {
        let f = LoadLibraryExW(w!("powrprof.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
            .ok()
            .and_then(|lib| GetProcAddress(lib, s!("PowerSetActiveOverlayScheme")))
            .ok_or("This version of Windows doesn't offer power modes.")?;
        // DWORD PowerSetActiveOverlayScheme(GUID), passed by address in the x64 calling convention.
        let set: unsafe extern "system" fn(GUID) -> u32 = std::mem::transmute(f);
        match set(want) {
            0 => Ok(()),
            e => Err(format!("Windows didn't change the power mode (error {e}).")),
        }
    }
}

/// Same choices as Win+P.
fn set_display(d: Display) -> Result<()> {
    let to = match d {
        Display::Laptop => SDC_TOPOLOGY_INTERNAL,
        Display::Duplicate => SDC_TOPOLOGY_CLONE,
        Display::Extend => SDC_TOPOLOGY_EXTEND,
        Display::External => SDC_TOPOLOGY_EXTERNAL,
    };
    match unsafe { SetDisplayConfig(None, None, SDC_APPLY | to) } {
        0 => Ok(()),
        _ if d != Display::Laptop => Err("The display output didn't change. Is another screen connected?".into()),
        e => Err(format!("Windows didn't change the display output (error {e}).")),
    }
}

const QUERY_PROPERTY: u32 = 0x002d_1400;
const DEVICE_NUMBER: u32 = 0x002d_1080;
const LENGTH: u32 = 0x0007_405c;
const BUS_USB: u32 = 7;
const BUS_NVME: u32 = 17;

fn control(f: &File, code: u32, input: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut n = 0;
    let input_ptr = (!input.is_empty()).then_some(input.as_ptr().cast());
    unsafe { DeviceIoControl(HANDLE(f.as_raw_handle()), code, input_ptr, input.len() as u32, Some(out.as_mut_ptr().cast()), out.len() as u32, Some(&mut n), None) }.ok()?;
    Some(n as usize)
}

fn drive(number: u32) -> Option<Drive> {
    let f = File::open(format!(r"\\.\PhysicalDrive{number}")).ok()?;
    let mut buf = [0u8; 1024];
    // STORAGE_PROPERTY_QUERY for the device descriptor.
    let n = control(&f, QUERY_PROPERTY, &[0; 12], &mut buf)?;
    let (model, firmware, bus) = smart::descriptor(&buf[..n])?;
    if bus == BUS_USB {
        return None;
    }
    let mut len = [0u8; 8];
    let size = control(&f, LENGTH, &[], &mut len).map(|_| smart::size(u64::from_le_bytes(len))).unwrap_or_default();
    let label = match letters(number) {
        l if l.is_empty() => size,
        l => format!("{l} {size}"),
    };
    let mut d = Drive { label, model, firmware, healthy: true, ..Default::default() };
    if bus == BUS_NVME && let Some(page) = health_page(&f) {
        smart::health(&mut d, &page);
    }
    Some(d)
}

/// Asks for NVMe log page 2, the health page.
fn health_page(f: &File) -> Option<[u8; smart::HEALTH_LEN]> {
    const HEAD: usize = 8;
    const SPECIFIC: usize = 40;
    let mut b = [0u8; HEAD + SPECIFIC + smart::HEALTH_LEN];
    // Property 50 (protocol specific, device), then STORAGE_PROTOCOL_SPECIFIC_DATA:
    // protocol 3 (NVMe), data type 2 (log page), page 2, sub-value 0, data offset, data length.
    for (i, v) in [50, 0, 3, 2, 2, 0, SPECIFIC as u32, smart::HEALTH_LEN as u32].into_iter().enumerate() {
        b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    let query = b;
    let n = control(f, QUERY_PROPERTY, &query, &mut b)?;
    if n < b.len() { None } else { b[HEAD + SPECIFIC..].try_into().ok() }
}

/// Drive letters on a physical drive, such as "C:".
fn letters(number: u32) -> String {
    let found = ('A'..='Z').filter(|l| {
        let mut out = [0u8; 12];
        let ok = File::open(format!(r"\\.\{l}:")).ok().and_then(|f| control(&f, DEVICE_NUMBER, &[], &mut out));
        // Device type 7 is a disk; its number follows.
        ok.is_some() && out[0] == 7 && out[4..8] == number.to_le_bytes()
    });
    found.map(|l| format!("{l}:")).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_never_gets_to_draw_its_buttons() {
        unsafe {
            let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("buttons"), WS_OVERLAPPEDWINDOW, 0, 0, 300, 200, None, None, None, None).unwrap();
            let style = || GetWindowLongW(hwnd, GWL_STYLE) as u32;
            let rest = style() & !WS_SYSMENU.0;
            assert!(style() != rest);
            hide_buttons(hwnd);
            assert_eq!(style(), rest, "only the system menu is gone");
            SetWindowLongW(hwnd, GWL_STYLE, (rest | WS_SYSMENU.0) as i32);
            assert_eq!(style(), rest, "and it doesn't come back");
            _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn a_window_knows_when_nobody_can_see_it() {
        unsafe {
            // Without it, points go through to what is behind.
            const SS_NOTIFY: u32 = 0x100;
            let make = |ex, x, y, w, h| CreateWindowExW(ex | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("STATIC"), w!("seen"), WS_POPUP | WS_VISIBLE | WINDOW_STYLE(SS_NOTIFY), x, y, w, h, None, None, None, None).unwrap();
            let me = make(WINDOW_EX_STYLE(0), 50, 50, 300, 200);
            assert!(seen(me) != Seen::Not);
            let part = make(WS_EX_TOPMOST, 40, 40, 100, 300);
            assert!(seen(me) != Seen::Not, "only partly covered");
            let all = make(WS_EX_TOPMOST, 40, 40, 400, 300);
            assert!(seen(me) == Seen::Not, "covered");
            _ = ShowWindow(all, SW_HIDE);
            assert!(seen(me) != Seen::Not, "free again");
            let clear = make(WS_EX_TOPMOST | WS_EX_LAYERED, 40, 40, 400, 300);
            assert!(seen(me) != Seen::Not, "something on top can be see-through");
            for w in [part, all, clear, me] {
                _ = DestroyWindow(w);
            }
            assert!(seen(me) == Seen::Not, "gone");
        }
    }
}
