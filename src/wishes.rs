//! What still has to be done to the laptop. Only the newest wish of each kind counts, and wishes go before readings,
//! so quick clicks never pile up behind each other.
use crate::{config::Mux, ec::Fan, hw::Change};
use std::{
    sync::{Condvar, Mutex, MutexGuard},
    time::Duration,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    Fans(Fan),
    /// Makes sure they still have this setting.
    RenewFans(Fan),
    Charge(u8),
    Mux(Mux),
    CheckFans(Fan),
    Read,
    /// Only the CPU temperature, for the tray icon.
    Temperature,
}

#[derive(Default)]
struct List {
    fans: Option<Fan>,
    renew: Option<Fan>,
    charge: Option<u8>,
    mux: Option<Mux>,
    check: Option<Fan>,
    read: bool,
    temperature: bool,
    closed: bool,
}

impl List {
    fn next(&mut self) -> Option<Job> {
        self.fans.take().map(Job::Fans)
            .or_else(|| self.renew.take().map(Job::RenewFans))
            .or_else(|| self.charge.take().map(Job::Charge))
            .or_else(|| self.check.take().map(Job::CheckFans))
            // Last of the changes, because it ends with a restart.
            .or_else(|| self.mux.take().map(Job::Mux))
            .or_else(|| std::mem::take(&mut self.read).then_some(Job::Read))
            .or_else(|| std::mem::take(&mut self.temperature).then_some(Job::Temperature))
    }
}

#[derive(Default)]
pub struct Wishes {
    list: Mutex<List>,
    bell: Condvar,
}

impl Wishes {
    fn list(&self) -> MutexGuard<'_, List> {
        self.list.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn edit(&self, f: impl FnOnce(&mut List)) {
        f(&mut self.list());
        self.bell.notify_all();
    }

    /// Notes a change for the controller. False for the kinds Windows takes care of.
    pub fn add(&self, change: Change) -> bool {
        match change {
            Change::Fans(f) => self.edit(|l| (l.fans, l.renew) = (Some(f), None)),
            Change::Charge(c) => self.edit(|l| l.charge = Some(c)),
            Change::Mux(m) => self.edit(|l| l.mux = Some(m)),
            Change::Power(_) | Change::Display(_) => return false,
        }
        true
    }
    /// What to repeat after waking up. A setting the user just picked is newer, so it wins.
    pub fn renew(&self, change: Change) {
        match change {
            Change::Fans(f) => self.edit(|l| if l.fans.is_none() { l.renew = Some(f) }),
            Change::Charge(c) => self.edit(|l| _ = l.charge.get_or_insert(c)),
            _ => {}
        }
    }
    pub fn check_fans(&self, then: Fan) {
        self.edit(|l| l.check = Some(then));
    }
    pub fn read(&self) {
        self.edit(|l| l.read = true);
    }
    pub fn temperature(&self) {
        self.edit(|l| l.temperature = true);
    }
    /// Lets the worker finish what is on the list and stop.
    pub fn close(&self) {
        self.edit(|l| l.closed = true);
    }

    pub fn closed(&self) -> bool {
        self.list().closed
    }

    /// A newer fan setting is waiting, so finishing the current one is pointless.
    pub fn overtaken(&self) -> bool {
        self.list().fans.is_some()
    }
    /// What to do now, if anything.
    pub fn poll(&self) -> Option<Job> {
        self.list().next()
    }
    /// Sleeps until there is something to do. None once closed and done.
    pub fn next(&self) -> Option<Job> {
        let mut l = self.list();
        loop {
            if let Some(j) = l.next() {
                return Some(j);
            }
            if l.closed {
                return None;
            }
            l = self.bell.wait(l).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// Like a sleep, but ends early when a newer fan setting comes in.
    pub fn pause(&self, time: Duration) {
        let l = self.list();
        _ = self.bell.wait_timeout_while(l, time, |l| l.fans.is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Power;
    use std::{sync::Arc, thread, time::Instant};

    #[test]
    fn only_the_newest_wish_counts_and_readings_wait() {
        let w = Wishes::default();
        w.read();
        for f in [Fan::Eco, Fan::Normal, Fan::Turbo] {
            assert!(w.add(Change::Fans(f)));
        }
        w.add(Change::Mux(Mux::Optimus));
        w.add(Change::Charge(80));
        w.read();
        w.renew(Change::Fans(Fan::Eco));
        w.renew(Change::Charge(100));
        assert!(w.overtaken());
        w.close();
        let all: Vec<Job> = std::iter::from_fn(|| w.next()).collect();
        assert_eq!(all, [Job::Fans(Fan::Turbo), Job::Charge(80), Job::Mux(Mux::Optimus), Job::Read]);
        assert!(!w.add(Change::Power(Power::Balanced)));
        // Without a newer pick the old settings are repeated.
        w.renew(Change::Fans(Fan::Eco));
        w.renew(Change::Charge(100));
        assert!(!w.overtaken());
        assert_eq!((w.poll(), w.poll(), w.poll()), (Some(Job::RenewFans(Fan::Eco)), Some(Job::Charge(100)), None));
    }

    #[test]
    fn a_new_wish_ends_a_pause() {
        let w = Arc::new(Wishes::default());
        let other = w.clone();
        let start = Instant::now();
        let t = thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            other.read();
            other.add(Change::Fans(Fan::Eco));
        });
        w.pause(Duration::from_secs(5));
        assert!(start.elapsed() < Duration::from_secs(2));
        t.join().unwrap();
        assert_eq!(w.next(), Some(Job::Fans(Fan::Eco)));
    }
}
