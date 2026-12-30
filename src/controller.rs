//! The loop that serves the laptop's controller: one job at a time, newest wishes first, readings after them,
//! and looking over a written curve only while nobody waits. Free of system calls, so a slow pretend laptop can test it.
use crate::{
    config::Mux,
    ec::{self, Check, Ec, Fan, OVERTAKEN, Proof},
    hw::{Readings, Result},
    wishes::{Job, Wishes},
};
use std::time::Instant;

pub enum Answer {
    Readings(Result<Readings>),
    Temperature(u16),
    /// Which GPU drives the screen. Told once, because it only changes with a restart.
    Mux(Option<Mux>),
    Done,
    Failed(String),
    Check(Check),
}

/// What the loop needs from the outside.
pub struct Laptop<O, R, S, N> {
    /// Connects to the controller.
    pub open: O,
    pub read: R,
    pub restart: S,
    /// Writes a line in the diary.
    pub note: N,
}

/// Runs something on the controller, connecting first if needed. After a failure the next try starts afresh.
fn with<E: Ec, T>(slot: &mut Option<E>, open: &impl Fn() -> Result<E>, go: impl FnOnce(&mut E) -> Result<T>) -> Result<T> {
    let mut e = match slot.take() {
        Some(e) => e,
        None => open()?,
    };
    let done = go(&mut e);
    if !matches!(&done, Err(e) if e != OVERTAKEN) {
        *slot = Some(e);
    }
    done
}

/// Serves until the wishes are closed.
pub fn run<E: Ec>(
    wishes: &Wishes,
    laptop: Laptop<impl Fn() -> Result<E>, impl FnMut(&mut E, Option<Mux>) -> Result<Readings>, impl Fn() -> Result<()>, impl Fn(String)>,
    tell: impl Fn(Answer),
) {
    let Laptop { open, mut read, restart, note } = laptop;
    let open = &open;
    let mut slot: Option<E> = None;
    let mut proof: Option<Proof> = None;
    let (mut mux, mut told, mut reads) = (None, false, 0u32);
    loop {
        let job = match &mut proof {
            None => wishes.next(),
            Some(p) => match wishes.poll() {
                Some(j) => Some(j),
                None if wishes.closed() => return,
                None => {
                    match with(&mut slot, open, |e| p.step(e)) {
                        Ok(true) => {}
                        Ok(false) => proof = None,
                        Err(e) => {
                            proof = None;
                            tell(Answer::Failed(e));
                        }
                    }
                    continue;
                }
            },
        };
        let Some(job) = job else { return };
        let start = Instant::now();
        let name = match &job {
            Job::Read | Job::Temperature => None,
            Job::Fans(Fan::Curve(_)) => Some("a fan curve".to_string()),
            j => Some(format!("{j:?}")),
        };
        let done = match job {
            Job::Read => {
                if mux.is_none() {
                    mux = with(&mut slot, open, |e| Ok(ec::mux(e))).ok();
                }
                let r = with(&mut slot, open, |e| read(e, mux.flatten()));
                // Once in a while is enough to see how long they take.
                if reads % 100 == 0 {
                    note(format!("reading took {} ms", start.elapsed().as_millis()));
                }
                reads += 1;
                tell(Answer::Readings(r));
                None
            }
            Job::Temperature => {
                if let Ok(t) = with(&mut slot, open, |e| e.get("CpuTemp")) {
                    tell(Answer::Temperature(t));
                }
                None
            }
            Job::Fans(f) | Job::RenewFans(f) => {
                let renew = matches!(job, Job::RenewFans(_));
                let done = with(&mut slot, open, |e| if renew { ec::renew_fans(e, &f) } else { ec::set_fans(e, &f) });
                if let (Ok(true), Fan::Curve(t)) = (&done, f) {
                    proof = Some(Proof::new(t));
                }
                Some(done.map(drop))
            }
            Job::Charge(limit) => Some(with(&mut slot, open, |e| ec::set_charge(e, limit))),
            Job::Mux(m) => Some(with(&mut slot, open, |e| ec::set_mux(e, m)).and_then(|()| restart())),
            Job::CheckFans(then) => {
                let done = with(&mut slot, open, |e| ec::check_fans(e, &then, &mut |s| tell(Answer::Check(Check::Running(s)))));
                note(format!("fan check: {done:?}"));
                tell(Answer::Check(done.map_or_else(Check::Failed, Check::Passed)));
                None
            }
        };
        if let Some(n) = name {
            note(format!("{n} took {} ms", start.elapsed().as_millis()));
        }
        match done {
            Some(Ok(())) => tell(Answer::Done),
            Some(Err(e)) if e != OVERTAKEN => {
                note(format!("failed: {e}"));
                tell(Answer::Failed(e));
            }
            _ => {}
        }
        if mux.is_none() && slot.is_some() {
            mux = with(&mut slot, open, |e| Ok(ec::mux(e))).ok();
        }
        if let Some(m) = mux.filter(|_| !told) {
            told = true;
            tell(Answer::Mux(m));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, ec::Table, hw::Change};
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex, mpsc::channel},
        thread,
        time::Duration,
    };

    /// As slow as the real controller: 20 ms for a value, 215 ms for reading one curve point.
    #[derive(Clone)]
    struct Slow {
        v: Arc<Mutex<(HashMap<String, u16>, Table, Option<Table>)>>,
        wishes: Arc<Wishes>,
    }
    impl Ec for Slow {
        fn get(&mut self, name: &str) -> Result<u16> {
            thread::sleep(Duration::from_millis(20));
            Ok(self.v.lock().unwrap().0.get(name).copied().unwrap_or(0))
        }
        fn set(&mut self, name: &str, value: u8) -> Result<()> {
            thread::sleep(Duration::from_millis(20));
            self.v.lock().unwrap().0.insert(name.into(), value.into());
            Ok(())
        }
        fn point(&mut self, i: u8) -> Result<(u8, u8)> {
            thread::sleep(Duration::from_millis(215));
            Ok(self.v.lock().unwrap().1[i as usize])
        }
        fn set_point(&mut self, i: u8, to: (u8, u8)) -> Result<()> {
            thread::sleep(Duration::from_millis(20));
            self.v.lock().unwrap().1[i as usize] = to;
            Ok(())
        }
        fn known(&self) -> Option<Table> {
            self.v.lock().unwrap().2
        }
        fn remember(&mut self, table: Option<Table>) {
            self.v.lock().unwrap().2 = table;
        }
        fn wait(&mut self, time: Duration) {
            self.wishes.pause(time);
        }
        fn overtaken(&self) -> bool {
            self.wishes.overtaken()
        }
        fn note(&mut self, _: String) {}
    }

    #[test]
    fn clicks_take_effect_quickly_on_a_slow_laptop() {
        let wishes = Arc::new(Wishes::default());
        let ec = Slow { v: Arc::new(Mutex::new((HashMap::new(), [(0, 57); 15], None))), wishes: wishes.clone() };
        let (send, answers) = channel();
        let (list, e) = (wishes.clone(), ec.clone());
        let t = thread::spawn(move || {
            let read = |e: &mut Slow, mux| {
                for n in ["CpuTemp", "GpuTemp1", "Rpm1", "Rpm2"] {
                    e.get(n)?;
                }
                Ok(Readings { mux, ..Default::default() })
            };
            run(&list, Laptop { open: || Ok(e.clone()), read, restart: || Ok(()), note: |_| {} }, move |a| _ = send.send(a));
        });
        let curve = Fan::Curve(Config::default().curve(5).unwrap().to_table());
        // Milliseconds from a click until the laptop has it. A reading is always just starting.
        let click = |f: Fan| {
            wishes.read();
            thread::sleep(Duration::from_millis(5));
            let start = Instant::now();
            wishes.add(Change::Fans(f));
            loop {
                match answers.recv_timeout(Duration::from_secs(5)).unwrap() {
                    Answer::Done => return start.elapsed().as_millis(),
                    Answer::Failed(e) => panic!("{e}"),
                    _ => {}
                }
            }
        };
        let times = [Fan::Eco, Fan::Turbo, Fan::Power, curve, Fan::Normal, curve, Fan::Eco].map(|f| (f, click(f)));
        for (i, (f, ms)) in times.iter().enumerate() {
            println!("{}: {ms} ms", if matches!(f, Fan::Curve(_)) { "curve".into() } else { format!("{f:?}") });
            // The first time a curve has to be written. All of these took over 3 seconds before.
            assert!(*ms < if i == 3 { 2500 } else { 1000 }, "{f:?} took {ms} ms");
        }
        // Five quick clicks count as one, and the last one wins.
        while answers.recv_timeout(Duration::from_millis(400)).is_ok() {}
        let start = Instant::now();
        for f in [curve, Fan::Eco, Fan::Turbo, Fan::Normal, Fan::Power] {
            wishes.add(Change::Fans(f));
        }
        wishes.close();
        t.join().unwrap();
        println!("five clicks: {} ms", start.elapsed().as_millis());
        assert!(start.elapsed() < Duration::from_millis(1200));
        assert_eq!(ec.v.lock().unwrap().0["AutoFanStatus"], 1);
    }
}
