use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub struct PeriodicBackups {
    stop: Arc<Stop>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Stop {
    cancelled: Mutex<bool>,
    wake: Condvar,
}

impl Stop {
    fn sleep(&self, duration: Duration) -> bool {
        let deadline = Instant::now() + duration;
        let mut cancelled = self.cancelled.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if *cancelled {
                return false;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return true;
            }
            cancelled = self
                .wake
                .wait_timeout(cancelled, remaining)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    fn cancel(&self) {
        *self.cancelled.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.wake.notify_all();
    }
}

impl PeriodicBackups {
    pub fn start(
        name: &str,
        first: Duration,
        mut job: impl FnMut() -> Option<Duration> + Send + 'static,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(Stop::default());
        let stop_ref = stop.clone();
        let thread = std::thread::Builder::new()
            .name(format!("ludusavi-periodic-{name}"))
            .spawn(move || {
                let mut wait = first;
                while stop_ref.sleep(wait) {
                    match job() {
                        Some(next) => wait = next,
                        None => break,
                    }
                }
            })?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }

    pub fn cancel(&self) {
        self.stop.cancel();
    }

    pub fn finish(mut self) {
        self.stop.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for PeriodicBackups {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    const MS: Duration = Duration::from_millis(1);

    fn eventually(pred: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if pred() {
                return true;
            }
            std::thread::sleep(5 * MS);
        }
        false
    }

    #[test]
    fn runs_periodically_until_finished_without_overlap() {
        let active = Arc::new(AtomicUsize::new(0));
        let max_active = Arc::new(AtomicUsize::new(0));
        let runs = Arc::new(AtomicUsize::new(0));
        let (a, m, r) = (active.clone(), max_active.clone(), runs.clone());
        let handle = PeriodicBackups::start("test", 10 * MS, move || {
            let current = a.fetch_add(1, Ordering::SeqCst) + 1;
            m.fetch_max(current, Ordering::SeqCst);
            std::thread::sleep(15 * MS);
            a.fetch_sub(1, Ordering::SeqCst);
            r.fetch_add(1, Ordering::SeqCst);
            Some(10 * MS)
        })
        .unwrap();
        assert!(eventually(|| runs.load(Ordering::SeqCst) >= 3));
        handle.finish();
        let after = runs.load(Ordering::SeqCst);
        std::thread::sleep(60 * MS);
        assert_eq!(runs.load(Ordering::SeqCst), after);
        assert_eq!(max_active.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn finish_cancels_long_sleep_immediately_and_waits_for_running_job() {
        let started = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let (s, f) = (started.clone(), finished.clone());
        let handle = PeriodicBackups::start("wait", MS, move || {
            s.store(true, Ordering::SeqCst);
            std::thread::sleep(120 * MS);
            f.store(true, Ordering::SeqCst);
            Some(Duration::from_secs(3600))
        })
        .unwrap();
        assert!(eventually(|| started.load(Ordering::SeqCst)));
        let t0 = Instant::now();
        handle.finish();
        assert!(finished.load(Ordering::SeqCst));
        assert!(t0.elapsed() < Duration::from_secs(2));
    }
}
