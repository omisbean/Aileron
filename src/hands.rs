//! Carries out changes in the background, so neither the window nor the tray ever waits for the laptop.
//! The controller and Windows get a thread each: a slow display switch doesn't hold up the fans.
pub use crate::controller::Answer;
use crate::{
    controller::{self, Laptop},
    ec::Fan,
    firmware::Firmware,
    hw::Change,
    log,
    win::{self, Sensors},
    wishes::Wishes,
};
use std::{
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

pub struct Hands {
    wishes: Arc<Wishes>,
    windows: Option<Sender<Change>>,
    threads: Vec<JoinHandle<()>>,
}

impl Hands {
    /// `tell` is called from the background threads.
    pub fn new(tell: impl Fn(Answer) + Clone + Send + 'static) -> Self {
        let wishes = Arc::new(Wishes::default());
        let (send, changes) = channel();
        let (list, say) = (wishes.clone(), tell.clone());
        let threads = vec![thread::spawn(move || controller_side(&list, say)), thread::spawn(move || windows_side(changes, tell))];
        Self { wishes, windows: Some(send), threads }
    }
    pub fn apply(&self, change: Change) {
        log::write(format!("asked for {change:?}"));
        if !self.wishes.add(change) && let Some(w) = &self.windows {
            _ = w.send(change);
        }
    }
    pub fn renew(&self, change: Change) {
        self.wishes.renew(change);
    }
    pub fn check_fans(&self, then: Fan) {
        self.wishes.check_fans(then);
    }
    pub fn read(&self) {
        self.wishes.read();
    }
    pub fn temperature(&self) {
        self.wishes.temperature();
    }
    /// Finishes what was asked for, within reason, so closing the window right after a click doesn't lose it.
    pub fn finish(&mut self) {
        self.wishes.close();
        self.windows = None;
        let until = Instant::now() + Duration::from_secs(4);
        while self.threads.iter().any(|t| !t.is_finished()) && Instant::now() < until {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn timed<T>(what: &str, go: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let done = go();
    log::write(format!("{what} took {} ms", start.elapsed().as_millis()));
    done
}

fn windows_side(changes: Receiver<Change>, tell: impl Fn(Answer)) {
    unsafe { _ = CoInitializeEx(None, COINIT_MULTITHREADED) };
    while let Ok(mut c) = changes.recv() {
        // Of several clicks on the same setting only the last one counts.
        let mut rest: Vec<Change> = changes.try_iter().collect();
        loop {
            let same = |o: &Change| std::mem::discriminant(o) == std::mem::discriminant(&c);
            if !rest.iter().any(same) {
                tell(timed(&format!("{c:?}"), || win::change(c)).map_or_else(Answer::Failed, |()| Answer::Done));
            }
            if rest.is_empty() {
                break;
            }
            c = rest.remove(0);
        }
    }
}

fn controller_side(wishes: &Arc<Wishes>, tell: impl Fn(Answer)) {
    unsafe { _ = CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut sensors = Sensors::default();
    let laptop = Laptop { open: || Firmware::open(wishes), read: |f: &mut Firmware, mux| sensors.read(f, mux), restart: win::restart, note: |l| log::write(l) };
    controller::run(wishes, laptop, tell);
}
