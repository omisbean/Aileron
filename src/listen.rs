//! Hears the Fn keys: vendor reports from the keyboard, bursts it types by itself, and firmware events.
use crate::{
    firmware::{connect, trust},
    keys::{Bursts, report_signal},
    log,
};
use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WPARAM},
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx, SAFEARRAY},
            Ole::{SafeArrayAccessData, SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData},
            Threading::{CreateMutexW, GetCurrentThreadId, OpenMutexW, SYNCHRONIZATION_ACCESS_RIGHTS},
            Variant::{VARIANT, VT_ARRAY},
            Wmi::*,
        },
        UI::{
            Input::{KeyboardAndMouse::*, *},
            WindowsAndMessaging::*,
        },
    },
    core::{BSTR, PCWSTR, w},
};

/// Exists while the window is teaching a key, so the tray stays quiet. Windows removes it if the app crashes.
const TEACHING: PCWSTR = w!("Local\\AileronTeaching");
/// Makers of the keyboards in these laptops.
const MAKERS: [u32; 3] = [0x0414, 0x1044, 0x04d9];

pub fn teaching() -> bool {
    const SYNCHRONIZE: u32 = 0x0010_0000;
    match unsafe { OpenMutexW(SYNCHRONIZATION_ACCESS_RIGHTS(SYNCHRONIZE), false, TEACHING) } {
        Ok(h) => {
            _ = unsafe { CloseHandle(h) };
            true
        }
        Err(_) => false,
    }
}

/// Asks Windows to send this window the keyboard's special channels, even in the background.
pub fn register(hwnd: HWND) {
    let page = |p| RAWINPUTDEVICE { usUsagePage: p, usUsage: 0, dwFlags: RIDEV_INPUTSINK | RIDEV_PAGEONLY, hwndTarget: hwnd };
    let one = |p, u| RAWINPUTDEVICE { usUsagePage: p, usUsage: u, dwFlags: RIDEV_INPUTSINK, hwndTarget: hwnd };
    // The vendor channels this keyboard has, then sleep and wireless buttons.
    for d in [page(0xff00), page(0xff01), page(0xff02), page(0xff89), one(0x01, 0x80), one(0x01, 0x0c)] {
        // One missing channel must not silence the others.
        if let Err(e) = unsafe { RegisterRawInputDevices(&[d], size_of::<RAWINPUTDEVICE>() as u32) } {
            log::write(format!("channel {:04x}/{:02x} refused: {e:?}", d.usUsagePage, d.usUsage));
        }
    }
}

/// The signal in a WM_INPUT message.
pub fn raw_signal(l: LPARAM) -> Option<String> {
    unsafe {
        let (from, head) = (HRAWINPUT(l.0 as _), size_of::<RAWINPUTHEADER>() as u32);
        let mut len = 0;
        GetRawInputData(from, RID_INPUT, None, &mut len, head);
        if !(head + 8..=4096).contains(&len) {
            return None;
        }
        // u64s keep the header aligned.
        let mut buf = vec![0u64; len as usize / 8 + 1];
        if GetRawInputData(from, RID_INPUT, Some(buf.as_mut_ptr().cast()), &mut len, head) == u32::MAX {
            return None;
        }
        let header = &*buf.as_ptr().cast::<RAWINPUTHEADER>();
        if header.dwType != RIM_TYPEHID.0 {
            return None;
        }
        let mut info = RID_DEVICE_INFO { cbSize: size_of::<RID_DEVICE_INFO>() as u32, ..Default::default() };
        let mut size = info.cbSize;
        if GetRawInputDeviceInfoW(Some(header.hDevice), RIDI_DEVICEINFO, Some((&raw mut info).cast()), &mut size) == u32::MAX {
            return None;
        }
        let hid = info.Anonymous.hid;
        if !MAKERS.contains(&hid.dwVendorId) {
            return None;
        }
        let bytes = std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), len as usize);
        let body = &bytes[head as usize..];
        let report = u32::from_le_bytes(body[..4].try_into().ok()?) as usize;
        report_signal(&format!("{:02x}", hid.usUsagePage), body.get(8..8 + report)?)
    }
}

const P: u32 = 0x50;
const WIN: u32 = 0x5b;
/// How this keyboard reports the Fn key: as F23.
const FN: u32 = 0x86;
/// Mute, down and up.
const VOLUME: std::ops::RangeInclusive<u32> = 0xad..=0xaf;

/// Called with a burst. True keeps it from reaching other programs.
type OnBurst = Box<dyn Fn(&str) -> bool>;

struct Typing {
    bursts: Bursts,
    eaten: Option<u32>,
    on: OnBurst,
}

thread_local!(static TYPING: RefCell<Option<Typing>> = const { RefCell::new(None) });

/// Watches ordinary key presses for bursts. Needs a message loop on this thread, and must stay quick.
/// Nothing typed is kept: only the keys held down right now are known.
pub struct Hook(HHOOK);

impl Hook {
    pub fn new(on: OnBurst) -> Option<Self> {
        TYPING.set(Some(Typing { bursts: Bursts::default(), eaten: None, on }));
        match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0) } {
            Ok(h) => Some(Self(h)),
            Err(e) => {
                log::write(format!("can't watch for bursts: {e:?}"));
                None
            }
        }
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        _ = unsafe { UnhookWindowsHookEx(self.0) };
        TYPING.set(None);
    }
}

extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    let eat = code == HC_ACTION as i32 && {
        let k = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        // Programs that press keys don't count. But Windows also presses the volume keys that way when a keyboard asks for them.
        (!k.flags.contains(LLKHF_INJECTED) || VOLUME.contains(&k.vkCode)) && TYPING.with_borrow_mut(|t| t.as_mut().is_some_and(|t| key(t, k, matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN))))
    };
    if eat {
        // Without another key in between, letting go of the Windows key would open Start.
        tap_nothing();
        return LRESULT(1);
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

fn key(t: &mut Typing, k: &KBDLLHOOKSTRUCT, down: bool) -> bool {
    let code = if k.vkCode == 0xff { 0x100 | k.scanCode } else { k.vkCode };
    // Windows acts on these by itself, again and again while they are held.
    if VOLUME.contains(&code) {
        if down {
            (t.on)(&format!("keys/{code:02x}"));
        }
        return false;
    }
    // Held along with every Fn key, so it says nothing by itself and would only spoil the bursts.
    if code == FN {
        return false;
    }
    if !down {
        t.bursts.release(code);
        return t.eaten.take_if(|e| *e == code).is_some();
    }
    if t.eaten == Some(code) {
        return true;
    }
    let now = k.time as u64;
    let since = t.bursts.since(WIN, now);
    let mut signal = t.bursts.press(code, now);
    if code == P {
        let down = |key: u32| unsafe { GetAsyncKeyState(key as i32) } < 0;
        if since.is_some() || down(WIN) {
            // F5 types Win+P, but not always quickly, and right after F10 the Windows key is still down from that.
            // The keyboard also holds F23 for as long as Fn is held, which no one does for a Win+P of their own.
            let held = down(FN);
            log::write(format!("Win+P, {since:?} ms apart, Fn {}", if held { "held" } else { "not held" }));
            if held {
                signal = Some(format!("keys/{WIN:02x}+{P:02x}"));
            }
        }
    }
    let eat = signal.is_some_and(|s| (t.on)(&s));
    if eat {
        t.eaten = Some(code);
    }
    eat
}

/// Presses a key that means nothing.
pub fn tap_nothing() {
    let key = |flags| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xe8), dwFlags: flags, ..Default::default() } } };
    unsafe { SendInput(&[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32) };
}

/// Firmware events, until dropped.
pub struct Events(Arc<AtomicBool>);

impl Events {
    pub fn new(on: impl Fn(String) + Send + 'static) -> Self {
        let go = Arc::new(AtomicBool::new(true));
        let running = go.clone();
        thread::spawn(move || {
            unsafe { _ = CoInitializeEx(None, COINIT_MULTITHREADED) };
            if let Err(e) = watch(&running, on) {
                log::write(format!("firmware events stopped: {e:?}"));
            }
        });
        Self(go)
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

fn watch(go: &AtomicBool, on: impl Fn(String)) -> windows::core::Result<()> {
    unsafe {
        let services = connect()?;
        let list = services.ExecNotificationQuery(&BSTR::from("WQL"), &BSTR::from("SELECT * FROM GB_WMIACPI_Event"), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)?;
        trust(&list)?;
        while go.load(Ordering::Relaxed) {
            let (mut found, mut n) = ([None], 0);
            // Sleeps inside Windows until something happens.
            list.Next(10_000, &mut found, &mut n).ok()?;
            if let Some(event) = found[0].take() {
                let mut v = VARIANT::default();
                event.Get(w!("Data"), 0, &mut v, None, None)?;
                // Replaced while it slept? Then the new listener has this one.
                if let Some(s) = report_signal("wmi", &bytes(&v))
                    && go.load(Ordering::Relaxed)
                {
                    on(s);
                }
            }
        }
        Ok(())
    }
}

fn bytes(v: &VARIANT) -> Vec<u8> {
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        if inner.vt.0 & VT_ARRAY.0 == 0 {
            return u32::try_from(v).map(|n| n.to_le_bytes().to_vec()).unwrap_or_default();
        }
        let array: *const SAFEARRAY = inner.Anonymous.parray;
        // Only arrays of bytes are expected.
        if array.is_null() || (*array).cbElements != 1 {
            return vec![];
        }
        let (Ok(lo), Ok(hi)) = (SafeArrayGetLBound(array, 1), SafeArrayGetUBound(array, 1)) else { return vec![] };
        let mut data = std::ptr::null_mut();
        if hi < lo || SafeArrayAccessData(array, &mut data).is_err() {
            return vec![];
        }
        let out = std::slice::from_raw_parts(data.cast::<u8>(), (hi - lo + 1).min(64) as usize).to_vec();
        _ = SafeArrayUnaccessData(array);
        out
    }
}

/// Collects every signal while a key is being taught.
pub struct Learner {
    thread: u32,
    pub signals: Receiver<String>,
}

impl Learner {
    pub fn new() -> Option<Self> {
        let (send, signals) = channel();
        let (id, thread) = channel();
        thread::spawn(move || learn(send, id));
        Some(Self { thread: thread.recv().ok()?, signals })
    }
}

impl Drop for Learner {
    fn drop(&mut self) {
        _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

fn learn(send: Sender<String>, id: Sender<u32>) {
    unsafe {
        let flag: Option<HANDLE> = CreateMutexW(None, false, TEACHING).ok();
        let Ok(hwnd) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), PCWSTR::null(), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) else { return };
        register(hwnd);
        let typed = send.clone();
        let hook = Hook::new(Box::new(move |s| typed.send(s.into()).is_ok()));
        let fired = send.clone();
        let events = Events::new(move |s| _ = fired.send(s));
        // The queue exists by now, so the quit message can't get lost.
        _ = id.send(GetCurrentThreadId());
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            if m.message == WM_INPUT && let Some(s) = raw_signal(m.lParam) {
                _ = send.send(s);
            }
            DispatchMessageW(&m);
        }
        drop((hook, events));
        _ = DestroyWindow(hwnd);
        if let Some(f) = flag {
            _ = CloseHandle(f);
        }
    }
}
