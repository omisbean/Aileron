//! A short diary next to the program, for finding out what a key or the tray did. It stays on this laptop.
//! Typed text is never written: only signals from the keyboard's special channels and what the app did.
use std::{
    fs::{File, OpenOptions},
    io::Write,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::System::{
    Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter},
    LibraryLoader::GetModuleHandleW,
};

/// Starts over when the file grows past this.
const LIMIT: u64 = 256 * 1024;
/// How many lines may pass before looking at the size again.
const CHECK: u32 = 500;

/// Stays open, because opening a file takes far longer than writing a line, and the Fn keys wait for that.
struct Diary {
    file: Option<File>,
    lines: u32,
}
static DIARY: Mutex<Diary> = Mutex::new(Diary { file: None, lines: 0 });

pub fn write(line: impl AsRef<str>) {
    let mut d = DIARY.lock().unwrap_or_else(|e| e.into_inner());
    if d.file.is_none() || d.lines >= CHECK {
        let Some(path) = std::env::current_exe().ok().map(|p| p.with_file_name("aileron.log")) else { return };
        d.file = None;
        if path.metadata().is_ok_and(|m| m.len() > LIMIT) {
            // Emptied rather than replaced, because the tray and the window share it.
            _ = OpenOptions::new().write(true).truncate(true).open(&path);
        }
        d.file = OpenOptions::new().create(true).append(true).open(path).ok();
        d.lines = 0;
    }
    d.lines += 1;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    if let Some(f) = &mut d.file {
        // One write per line, so lines of the two programs never mix.
        _ = f.write_all(format!("{}.{:03} [{}] {}\n", now / 1000, now % 1000, std::process::id(), line.as_ref()).as_bytes());
    }
}

/// Hard crashes skip Rust's own handler. Notes what and where, then lets Windows handle it as usual.
unsafe extern "system" fn crashed(info: *const EXCEPTION_POINTERS) -> i32 {
    const CONTINUE_SEARCH: i32 = 0;
    unsafe {
        let r = &*(*info).ExceptionRecord;
        let base = GetModuleHandleW(None).map_or(0, |m| m.0 as usize);
        if DIARY.try_lock().is_err() {
            return CONTINUE_SEARCH;
        }
        write(format!("hard crash {:#010x} at {:#x}, program starts at {base:#x}", r.ExceptionCode.0, r.ExceptionAddress as usize));
    }
    CONTINUE_SEARCH
}

/// Notes crashes too.
pub fn start(role: &str) {
    unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
    write(format!("{role} started, version {}", crate::version()));
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        write(format!("crashed: {p}"));
        before(p);
    }));
}

/// Writes a line only if the last one written this way was different.
pub fn once(line: String) {
    static LAST: Mutex<String> = Mutex::new(String::new());
    if let Ok(mut last) = LAST.lock()
        && *last != line
    {
        write(&line);
        *last = line;
    }
}
