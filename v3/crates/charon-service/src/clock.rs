//! The service's [`Clock`]: the wall clock, and the four named timers of the
//! state machine on ONE thread. Ported from `v2/platform/windows/service/clock.go`
//! (which used a goroutine timer per name).
//!
//! A timer that fires is handed to `fire`, which must only put it on the driver's
//! queue. Setting a pending timer replaces it, cancelling one that has already
//! fired does nothing.

use charon_core::driver::Clock;
use charon_core::machine::Timer;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Default)]
struct State {
    pending: Vec<(Timer, Instant)>,
    closed: bool,
}

type Shared = Arc<(Mutex<State>, Condvar)>;

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct TimerClock(Shared);

impl TimerClock {
    pub fn new(fire: impl Fn(Timer) + Send + 'static) -> Self {
        let shared: Shared = Arc::default();
        let me = shared.clone();
        thread::Builder::new()
            .name("charon-timers".into())
            .spawn(move || run(&me, fire))
            .expect("spawn timer thread");
        Self(shared)
    }
}

fn run(shared: &Shared, fire: impl Fn(Timer)) {
    let (state, wake) = &**shared;
    let mut g = lock(state);
    loop {
        if g.closed {
            return;
        }
        let now = Instant::now();
        let due: Vec<Timer> = g
            .pending
            .iter()
            .filter(|(_, at)| *at <= now)
            .map(|(t, _)| *t)
            .collect();
        if !due.is_empty() {
            g.pending.retain(|(_, at)| *at > now);
            // Not under the lock: `fire` may set a timer again.
            drop(g);
            for t in due {
                fire(t);
            }
            g = lock(state);
            continue;
        }
        g = match g.pending.iter().map(|(_, at)| *at).min() {
            None => wake.wait(g).unwrap_or_else(|e| e.into_inner()),
            Some(at) => {
                wake.wait_timeout(g, at.saturating_duration_since(now))
                    .unwrap_or_else(|e| e.into_inner())
                    .0
            }
        };
    }
}

impl Clock for TimerClock {
    fn now_ms(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64)
    }

    fn set_timer(&mut self, timer: Timer, after_ms: i64) {
        let at = Instant::now() + Duration::from_millis(after_ms.max(0) as u64);
        let (state, wake) = &*self.0;
        let mut g = lock(state);
        g.pending.retain(|(t, _)| *t != timer);
        g.pending.push((timer, at));
        wake.notify_all();
    }

    fn cancel_timer(&mut self, timer: Timer) {
        let (state, wake) = &*self.0;
        lock(state).pending.retain(|(t, _)| *t != timer);
        wake.notify_all();
    }
}

impl Drop for TimerClock {
    fn drop(&mut self) {
        let (state, wake) = &*self.0;
        lock(state).closed = true;
        wake.notify_all();
    }
}

#[cfg(test)]
mod tests;
