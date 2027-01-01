//! Lets the core's few threads collect work while downloads run.
//!
//! Every packet of every connection wakes a thread. A download is as fast when a thread that has
//! just been woken waits a few milliseconds before it sleeps again and then takes everything that
//! came at once; the system keeps the packets meanwhile. It wakes the phone's processor a few
//! hundred times a second less.
//!
//! What comes after a while of silence is taken at once: only the second wake-up within the time
//! waits for its rest. And nobody rests for a moment after the user has asked for something: a tap
//! goes through several threads, and each of them would add its rest to the wait.

use parking_lot::{Condvar, Mutex};
use std::cell::Cell;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

const SHOWN: Duration = Duration::from_millis(8);
const HIDDEN: Duration = Duration::from_millis(20);
/// Over this speed (bytes per second) the longer rest was measured to cost some of it.
const FAST: u64 = 20_000_000;
/// See [`Rest::hurry`].
const HURRY: Duration = Duration::from_secs(1);

/// How long a thread rests while plain downloads run together at `speed`.
pub(crate) fn for_downloads(hidden: bool, speed: u64) -> Duration {
    if hidden && speed < FAST {
        HIDDEN
    } else {
        SHOWN
    }
}

thread_local! {
    /// When this thread got something to do.
    static WOKE: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub(crate) struct Rest {
    /// In microseconds; 0: none.
    rest: AtomicU32,
    begun: Instant,
    /// Nobody rests until this many milliseconds after `begun`.
    hurry: AtomicU64,
    /// The threads that rest now.
    resting: Mutex<()>,
    up: Condvar,
}

impl Default for Rest {
    fn default() -> Self {
        Self {
            rest: AtomicU32::new(0),
            begun: Instant::now(),
            hurry: AtomicU64::new(0),
            resting: Mutex::new(()),
            up: Condvar::new(),
        }
    }
}

impl Rest {
    pub fn set(&self, rest: Duration) {
        let rest = rest.as_micros() as u32;
        if self.rest.swap(rest, Ordering::Relaxed) != 0 && rest == 0 {
            self.wake();
        }
    }

    /// The user asked for something: who rests gets up, and nobody rests for a second.
    pub fn hurry(&self) {
        let until = (self.begun.elapsed() + HURRY).as_millis() as u64;
        self.hurry.store(until, Ordering::Relaxed);
        self.wake();
    }

    fn wake(&self) {
        drop(self.resting.lock());
        self.up.notify_all();
    }

    pub fn get(&self) -> Duration {
        if (self.begun.elapsed().as_millis() as u64) < self.hurry.load(Ordering::Relaxed) {
            return Duration::ZERO;
        }
        Duration::from_micros(self.rest.load(Ordering::Relaxed).into())
    }

    /// A thread has something to do again.
    pub fn woke(&self) {
        if !self.get().is_zero() {
            WOKE.set(Some(Instant::now()));
        }
    }

    /// A thread has nothing more to do.
    pub fn before_sleep(&self) {
        let Some(woke) = WOKE.take() else { return };
        let mut resting = self.resting.lock();
        let left = self.get().saturating_sub(woke.elapsed());
        if !left.is_zero() {
            self.up.wait_for(&mut resting, left);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_rests_only_for_the_rest_of_the_time() {
        let rest = Rest::default();
        let slept = |rest: &Rest| {
            let at = Instant::now();
            rest.before_sleep();
            at.elapsed()
        };
        rest.woke();
        assert!(slept(&rest) < Duration::from_millis(5), "it is off");
        rest.set(Duration::from_millis(100));
        assert!(slept(&rest) < Duration::from_millis(50), "nothing woke it");
        rest.woke();
        assert!(slept(&rest) >= Duration::from_millis(80));
        rest.woke();
        std::thread::sleep(Duration::from_millis(110));
        assert!(
            slept(&rest) < Duration::from_millis(50),
            "it worked that long"
        );
        // Turned off meanwhile.
        rest.woke();
        rest.set(Duration::ZERO);
        assert!(slept(&rest) < Duration::from_millis(50));
    }

    /// A tap doesn't wait for a rest, neither for one that has begun nor for another one.
    #[test]
    fn a_tap_ends_every_rest() {
        let rest = std::sync::Arc::new(Rest::default());
        rest.set(Duration::from_secs(20));
        let begun = Instant::now();
        let sleepers: Vec<_> = (0..3)
            .map(|_| {
                let rest = rest.clone();
                std::thread::spawn(move || {
                    rest.woke();
                    rest.before_sleep();
                    // The next thing to do comes at once.
                    rest.woke();
                    rest.before_sleep();
                })
            })
            .collect();
        std::thread::sleep(Duration::from_millis(100));
        rest.hurry();
        assert!(sleepers.into_iter().all(|s| s.join().is_ok()));
        assert!(begun.elapsed() < Duration::from_secs(5));
        assert_eq!(rest.get(), Duration::ZERO);
        std::thread::sleep(HURRY + Duration::from_millis(50));
        assert_eq!(rest.get(), Duration::from_secs(20), "and then as before");
    }

    #[test]
    fn a_fast_download_in_the_background_rests_shorter() {
        assert_eq!(for_downloads(false, 1000), SHOWN);
        assert_eq!(for_downloads(true, 1000), HIDDEN);
        assert_eq!(for_downloads(true, 100_000_000), SHOWN);
    }
}
