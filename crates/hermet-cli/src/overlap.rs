//! For tests of work that runs at the same time: whether calls overlap, seen without measuring how long they take.
//!
//! A test that sleeps in each call and then checks the time the whole took depends on how busy the machine is: on a slow
//! runner, parallel work can take longer than the limit. Here each call waits for the others instead, so the result
//! depends only on what runs at the same time.

use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// How long a call waits for the others before it goes on alone. Only a test that is going to fail waits this long: a
/// wait that runs out is recorded, and [`Overlap::kept`] is then false.
pub(crate) const PATIENCE: Duration = Duration::from_secs(10);

/// How long the first `want` calls stay in flight once they have met, unless one more call comes in sooner: work that
/// allows more than `want` at once gets the time to show it. It does not decide whether a test passes.
const LINGER: Duration = Duration::from_millis(50);

/// Calls made through [`Overlap::call`] (a stand-in server's handler, or the function a batch runs) each wait until `want`
/// calls are in flight at the same time; then they all go on, and the calls after them do not wait. Work that never has
/// `want` calls in flight at once never gets there: each of its calls waits [`PATIENCE`], and [`Overlap::peak`] stays below
/// `want`. Work that allows more than `want` at once is seen too: the first `want` calls stay in flight a little
/// ([`LINGER`]) once they have met, and `peak` goes above `want` when one more call comes in meanwhile.
pub(crate) struct Overlap {
    want: usize,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    in_flight: usize,
    peak: usize,
    met: bool,
    done: usize,
    /// A wait for the others ([`Overlap::call`]) or for calls to finish ([`Overlap::wait_done`]) ran out
    missed: bool,
}

impl Overlap {
    pub(crate) fn new(want: usize) -> Self {
        Overlap {
            want,
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
        }
    }

    /// Runs `f` as one call: it starts once `want` calls are in flight at the same time (or after [`PATIENCE`]).
    pub(crate) fn call<R>(&self, f: impl FnOnce() -> R) -> R {
        {
            let mut s = self.state.lock().unwrap();
            let first = !s.met;
            s.in_flight += 1;
            s.peak = s.peak.max(s.in_flight);
            if s.in_flight >= self.want {
                s.met = true;
            }
            self.changed.notify_all();
            let (mut s, _) = self
                .changed
                .wait_timeout_while(s, PATIENCE, |s| !s.met)
                .unwrap();
            if !s.met {
                s.missed = true;
            }
            if first && s.met {
                let _ = self
                    .changed
                    .wait_timeout_while(s, LINGER, |s| s.peak <= self.want)
                    .unwrap();
            }
        }
        let out = f();
        let mut s = self.state.lock().unwrap();
        s.in_flight -= 1;
        s.done += 1;
        self.changed.notify_all();
        out
    }

    /// Inside a call: waits until `n` calls have finished (or [`PATIENCE`]), to make this call end after them.
    pub(crate) fn wait_done(&self, n: usize) {
        let s = self.state.lock().unwrap();
        let (mut s, _) = self
            .changed
            .wait_timeout_while(s, PATIENCE, |s| s.done < n)
            .unwrap();
        if s.done < n {
            s.missed = true;
        }
    }

    /// The most calls that were in flight at the same time.
    pub(crate) fn peak(&self) -> usize {
        self.state.lock().unwrap().peak
    }

    /// Whether every wait got what it waited for: `want` calls met, and no wait (for them, or in [`Overlap::wait_done`])
    /// ran out. A test asserts this on its own thread, since a call may run on a thread whose panic the test does not see.
    pub(crate) fn kept(&self) -> bool {
        let s = self.state.lock().unwrap();
        s.met && !s.missed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn calls_at_the_same_time_meet_and_later_calls_do_not_wait() {
        let overlap = Overlap::new(3);
        std::thread::scope(|s| {
            for _ in 0..3 {
                s.spawn(|| overlap.call(|| ()));
            }
        });
        assert!(overlap.kept());
        assert_eq!(overlap.peak(), 3);
        // The gate is open now: a call on its own does not wait
        let began = Instant::now();
        overlap.call(|| ());
        assert!(began.elapsed() < PATIENCE);
    }

    #[test]
    fn more_calls_than_wanted_at_the_same_time_are_seen() {
        // Each call stays in flight until all three are in it, so the third comes in while the first two are there
        let overlap = Overlap::new(2);
        let all = std::sync::Barrier::new(3);
        std::thread::scope(|s| {
            for _ in 0..3 {
                s.spawn(|| overlap.call(|| all.wait()));
            }
        });
        assert_eq!(overlap.peak(), 3);
        assert!(overlap.kept());
    }

    #[test]
    fn a_call_waits_for_calls_to_finish() {
        let overlap = Overlap::new(2);
        let order = Mutex::new(Vec::new());
        std::thread::scope(|s| {
            s.spawn(|| {
                overlap.call(|| {
                    overlap.wait_done(1);
                    order.lock().unwrap().push("first, ends last");
                })
            });
            s.spawn(|| overlap.call(|| order.lock().unwrap().push("second, ends first")));
        });
        assert_eq!(
            *order.lock().unwrap(),
            ["second, ends first", "first, ends last"]
        );
        assert!(overlap.kept());
    }
}
