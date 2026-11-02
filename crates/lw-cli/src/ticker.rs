//! A "still working" line at a steady pace while something long runs.
//!
//! Why it exists: a component store cleanup can take ten minutes or more, and Windows' tool gives
//! no progress we could show (its output is only read at the end, and its text is not
//! parseable). Instead of a silent window, the administrator window prints how long it has been
//! working. That is the honest signal: time that has passed, never a guess at what is left.

use std::sync::{Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// "2 min 15 s", "45 s".
#[must_use]
pub fn elapsed_text(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds >= 60 {
        format!("{} min {} s", seconds / 60, seconds % 60)
    } else {
        format!("{seconds} s")
    }
}

/// Runs `work`, and calls `say` with the time spent so far every `every` while it runs. Nothing is
/// said if `work` finishes first, and `work`'s own answer is returned unchanged.
pub fn while_working<T>(
    every: Duration,
    say: &(dyn Fn(String) + Sync),
    work: impl FnOnce() -> T,
) -> T {
    let started = Instant::now();
    let finished = (Mutex::new(false), Condvar::new());
    thread::scope(|scope| {
        scope.spawn(|| {
            let (flag, wake) = &finished;
            let Ok(mut done) = flag.lock() else {
                return;
            };
            loop {
                if *done {
                    return;
                }
                let Ok((next, timeout)) = wake.wait_timeout(done, every) else {
                    return;
                };
                done = next;
                if timeout.timed_out() && !*done {
                    say(elapsed_text(started.elapsed()));
                }
            }
        });
        let result = work();
        if let Ok(mut done) = finished.0.lock() {
            *done = true;
        }
        finished.1.notify_all();
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn the_time_reads_in_minutes_and_seconds() {
        assert_eq!(elapsed_text(Duration::from_secs(0)), "0 s");
        assert_eq!(elapsed_text(Duration::from_secs(45)), "45 s");
        assert_eq!(elapsed_text(Duration::from_secs(60)), "1 min 0 s");
        assert_eq!(elapsed_text(Duration::from_secs(135)), "2 min 15 s");
    }

    #[test]
    fn a_long_job_is_reported_on_repeatedly_and_its_answer_comes_back() {
        let said = Mutex::new(Vec::new());
        let answer = while_working(
            Duration::from_millis(20),
            &|line| said.lock().unwrap().push(line),
            || {
                thread::sleep(Duration::from_millis(150));
                42
            },
        );
        assert_eq!(answer, 42);
        assert!(
            said.lock().unwrap().len() >= 2,
            "{:?}",
            said.lock().unwrap()
        );
    }

    #[test]
    fn a_quick_job_says_nothing_and_does_not_wait_for_the_interval() {
        let said = Mutex::new(Vec::new());
        let started = Instant::now();
        let answer = while_working(
            Duration::from_secs(3600),
            &|line| said.lock().unwrap().push(line),
            || "done",
        );
        assert_eq!(answer, "done");
        assert!(said.lock().unwrap().is_empty());
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
