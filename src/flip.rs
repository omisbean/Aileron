//! A switch that takes seconds to do what it is told, like the Wi-Fi radio. Pressing it is answered at once,
//! the switching goes on by itself, and of several quick presses only the last one counts.
use crate::hw::Result;
use std::{
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
pub struct Flip(Arc<Mutex<Wish>>);

#[derive(Default)]
struct Wish {
    /// What it should become, while it is being switched.
    on: Option<bool>,
    /// What it was switched to last, and when. Windows takes a moment to say so too.
    last: Option<(bool, Instant)>,
}

impl Flip {
    fn wish(&self) -> MutexGuard<'_, Wish> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Returns at once what it is going to be. `now` tells what it is, `set` switches it and may take its time,
    /// and `trouble` is called if that didn't work out.
    pub fn press(&self, now: impl FnOnce() -> Result<bool>, set: impl Fn(bool) -> Result<()> + Send + 'static, trouble: impl FnOnce(String) + Send + 'static) -> Result<bool> {
        let mut wish = self.wish();
        if let Some(on) = wish.on {
            // The thread that is busy with it sees the new wish when it is done.
            wish.on = Some(!on);
            return Ok(!on);
        }
        let on = match wish.last {
            Some((on, at)) if at.elapsed() < Duration::from_secs(3) => !on,
            _ => !now()?,
        };
        wish.on = Some(on);
        let me = self.clone();
        thread::spawn(move || {
            let mut to = on;
            loop {
                let done = set(to);
                let mut wish = me.wish();
                if let Err(e) = done {
                    *wish = Wish::default();
                    drop(wish);
                    return trouble(e);
                }
                wish.last = Some((to, Instant::now()));
                match wish.on {
                    Some(on) if on != to => to = on,
                    _ => {
                        wish.on = None;
                        return;
                    }
                }
            }
        });
        Ok(on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn presses_are_answered_at_once_and_the_last_one_wins() {
        let flip = Flip::default();
        let (send, done) = channel();
        let press = || {
            let start = Instant::now();
            let send = send.clone();
            let set = move |on| {
                thread::sleep(Duration::from_millis(150));
                send.send(on).map_err(|e| e.to_string())
            };
            let said = flip.press(|| Ok(true), set, |e| panic!("{e}")).unwrap();
            assert!(start.elapsed() < Duration::from_millis(50));
            said
        };
        assert_eq!([press(), press(), press(), press(), press(), press()], [false, true, false, true, false, true]);
        let next = || done.recv_timeout(Duration::from_millis(400));
        // It was on its way off already. The four presses in between were never carried out.
        assert_eq!((next(), next()), (Ok(false), Ok(true)));
        assert!(next().is_err());
        // What it was switched to counts, even if Windows still says something else.
        assert!(!press());
        assert_eq!(next(), Ok(false));
    }

    #[test]
    fn trouble_is_told_and_forgotten() {
        let flip = Flip::default();
        let (send, told) = channel();
        assert_eq!(flip.press(|| Ok(false), |_| Err("no".into()), move |e| _ = send.send(e)), Ok(true));
        assert_eq!(told.recv_timeout(Duration::from_secs(1)).as_deref(), Ok("no"));
        assert_eq!(flip.press(|| Err("gone".into()), |_| Ok(()), |_| {}), Err("gone".into()));
        assert_eq!(flip.press(|| Ok(false), |_| Ok(()), |_| {}), Ok(true));
    }
}
