use super::*;
use std::sync::mpsc::{self, Receiver};

fn clock() -> (TimerClock, Receiver<(Timer, Instant)>) {
    let (tx, rx) = mpsc::channel();
    (
        TimerClock::new(move |t| {
            let _ = tx.send((t, Instant::now()));
        }),
        rx,
    )
}

const SOON: Duration = Duration::from_millis(40);
const LONG: Duration = Duration::from_secs(5);

#[test]
fn a_timer_fires_once_after_its_time() {
    let (mut c, rx) = clock();
    let t0 = Instant::now();
    c.set_timer(Timer::Retry, 60);
    let (t, at) = rx.recv_timeout(LONG).unwrap();
    assert_eq!(t, Timer::Retry);
    assert!(at.duration_since(t0) >= Duration::from_millis(55));
    assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
}

#[test]
fn setting_a_pending_timer_replaces_it() {
    let (mut c, rx) = clock();
    c.set_timer(Timer::Verify, 5000);
    c.set_timer(Timer::Verify, 30);
    assert_eq!(rx.recv_timeout(LONG).unwrap().0, Timer::Verify);
    // Only one: the first setting is gone.
    assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
}

#[test]
fn a_cancelled_timer_never_fires() {
    let (mut c, rx) = clock();
    c.set_timer(Timer::Debounce, 50);
    c.cancel_timer(Timer::Debounce);
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
}

#[test]
fn timers_are_independent_and_fire_in_time_order() {
    let (mut c, rx) = clock();
    c.set_timer(Timer::NetworkWait, 120);
    c.set_timer(Timer::Retry, 40);
    c.set_timer(Timer::Verify, 5000);
    c.cancel_timer(Timer::Verify);
    assert_eq!(rx.recv_timeout(LONG).unwrap().0, Timer::Retry);
    assert_eq!(rx.recv_timeout(LONG).unwrap().0, Timer::NetworkWait);
    assert!(rx.recv_timeout(SOON).is_err());
}

#[test]
fn a_timer_may_be_set_from_inside_a_callback() {
    // Handling one timer sets the next. The clock must not hold its lock while
    // it calls out, or this hangs.
    let (tx, rx) = mpsc::channel();
    let shared: Arc<Mutex<Option<TimerClock>>> = Arc::default();
    let inner = shared.clone();
    let c = TimerClock::new(move |t| {
        if let Some(c) = inner.lock().unwrap().as_mut()
            && t == Timer::Retry
        {
            c.set_timer(Timer::NetworkWait, 10);
        }
        let _ = tx.send(t);
    });
    *shared.lock().unwrap() = Some(c);
    shared
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .set_timer(Timer::Retry, 10);
    assert_eq!(rx.recv_timeout(LONG).unwrap(), Timer::Retry);
    assert_eq!(rx.recv_timeout(LONG).unwrap(), Timer::NetworkWait);
    // Break the cycle so the thread ends.
    shared.lock().unwrap().take();
}

#[test]
fn dropping_the_clock_ends_its_thread_and_drops_pending_timers() {
    let (c, rx) = clock();
    let mut c = c;
    c.set_timer(Timer::Retry, 80);
    drop(c);
    // The sender lives in the thread: when the thread ends the channel closes.
    assert!(matches!(
        rx.recv_timeout(LONG),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
}

#[test]
fn now_is_the_wall_clock_in_milliseconds() {
    let (c, _rx) = clock();
    let a = c.now_ms();
    assert!(a > 1_700_000_000_000, "{a}");
    assert!(c.now_ms() >= a);
}
