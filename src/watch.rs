//! Hears about the switches Windows flips by itself: the touchpad (F10) and airplane mode (F11).
//! Its thread sleeps inside Windows until one of them changes.
use crate::log;
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0},
        System::{
            Registry::*,
            Threading::{CreateEventW, INFINITE, WaitForMultipleObjects},
        },
    },
    core::{PCWSTR, Result, w},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Switch {
    Touchpad,
    Airplane,
}

struct Watched {
    what: Switch,
    key: HKEY,
    name: PCWSTR,
    changed: HANDLE,
    on: Option<bool>,
}

impl Watched {
    fn new(what: Switch) -> Result<Self> {
        let (root, path, name) = match what {
            Switch::Touchpad => (HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad\Status"), w!("Enabled")),
            Switch::Airplane => (HKEY_LOCAL_MACHINE, w!(r"SYSTEM\CurrentControlSet\Control\RadioManagement\SystemRadioState"), PCWSTR::null()),
        };
        unsafe {
            let mut key = HKEY::default();
            RegOpenKeyExW(root, path, None, KEY_NOTIFY | KEY_QUERY_VALUE, &mut key).ok()?;
            let mut me = Self { what, key, name, changed: CreateEventW(None, false, false, None)?, on: None };
            // First listen, then look, so nothing slips in between.
            me.listen()?;
            me.on = me.now();
            Ok(me)
        }
    }
    fn listen(&self) -> Result<()> {
        unsafe { RegNotifyChangeKeyValue(self.key, false, REG_NOTIFY_CHANGE_LAST_SET, Some(self.changed), true) }.ok()
    }
    fn now(&self) -> Option<bool> {
        let (mut on, mut size) = (0u32, 4);
        let read = unsafe { RegGetValueW(self.key, None, self.name, RRF_RT_REG_DWORD, None, Some((&raw mut on).cast()), Some(&mut size)) };
        read.is_ok().then_some(on != 0)
    }
}

/// Calls `on` for every change. Only returns if there is nothing to watch.
pub fn run(on: impl Fn(Switch, bool)) {
    let mut all: Vec<Watched> = [Switch::Touchpad, Switch::Airplane]
        .into_iter()
        .filter_map(|s| Watched::new(s).inspect_err(|e| log::write(format!("can't watch {s:?}: {e:?}"))).ok())
        .collect();
    while !all.is_empty() {
        let events: Vec<HANDLE> = all.iter().map(|w| w.changed).collect();
        let which = unsafe { WaitForMultipleObjects(&events, false, INFINITE) }.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        let Some(w) = all.get_mut(which) else { return };
        // Asked for again each time, before looking.
        if w.listen().is_err() {
            all.remove(which);
            continue;
        }
        let now = w.now();
        if now != w.on {
            w.on = now;
            if let Some(now) = now {
                on(w.what, now);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc::channel, thread, time::Duration};

    #[test]
    fn hears_a_switch() {
        let path = w!(r"Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad\Status");
        // Only a test machine lacks it. A real one is left alone.
        if unsafe { RegGetValueW(HKEY_CURRENT_USER, path, w!("Enabled"), RRF_RT_REG_DWORD, None, None, None) }.is_ok() {
            return;
        }
        let set = |on: u32| unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, path, w!("Enabled"), REG_DWORD.0, Some((&raw const on).cast()), 4) }.ok().unwrap();
        set(1);
        let (send, heard) = channel();
        thread::spawn(move || run(move |s, on| _ = send.send((s, on))));
        thread::sleep(Duration::from_millis(300));
        let next = || heard.recv_timeout(Duration::from_millis(500)).ok();
        for on in [false, true, false] {
            set(on as u32);
            assert_eq!(next(), Some((Switch::Touchpad, on)));
        }
        // Written again, but nothing changed.
        set(0);
        assert_eq!(next(), None);
        _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, path) };
    }
}
