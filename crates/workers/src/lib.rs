//! A tiny persistent worker pool for bsnes' parallel rendering: the fast PPU's lines (bsnes uses an
//! OpenMP pool) and the software filters' row bands. Workers are created on first use and then
//! park on a condition variable: there is no thread creation per batch and no spinning between
//! batches.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

type Job = Box<dyn FnOnce() + Send + 'static>;

#[derive(Default)]
struct State {
    job: Option<Job>,
    quit: bool,
}

struct Slot {
    state: Mutex<State>,
    wake: Condvar,
}

/// Completion of one `run` call: jobs left (spun on first), and whether one panicked.
struct Batch {
    pending: AtomicUsize,
    left: Mutex<(usize, bool)>,
    done: Condvar,
}

/// Render workers belong on the performance cores, like the emulation thread they serve.
fn set_interactive_qos() {
    extern "C" {
        fn pthread_set_qos_class_self_np(qos: u32, relative_priority: i32) -> i32;
    }
    const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
    unsafe {
        pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
    }
}

pub struct Pool {
    name: &'static str,
    spin: std::time::Duration,
    workers: Vec<(Arc<Slot>, JoinHandle<()>)>,
}

impl Pool {
    /// A pool whose threads (started lazily) are named `name`.
    /// After finishing its own job, the caller spins up to 200µs for the others before sleeping.
    pub const fn new(name: &'static str) -> Pool {
        Pool { name, spin: std::time::Duration::from_micros(200), workers: Vec::new() }
    }

    /// How long the caller spins for the other jobs before sleeping: spinning cuts wake-up
    /// latency for many short batches (PPU line flushes) at some CPU cost; zero for batches
    /// where latency matters less than CPU time.
    pub const fn with_spin(mut self, spin: std::time::Duration) -> Pool {
        self.spin = spin;
        self
    }

    /// Workers started so far.
    pub fn workers(&self) -> usize {
        self.workers.len()
    }
}

impl Default for Pool {
    fn default() -> Pool {
        Pool::new("render")
    }
}

fn worker(slot: Arc<Slot>) {
    set_interactive_qos();
    loop {
        let job = {
            let mut s = slot.state.lock().unwrap();
            loop {
                if let Some(j) = s.job.take() {
                    break j;
                }
                if s.quit {
                    return;
                }
                s = slot.wake.wait(s).unwrap();
            }
        };
        job();
    }
}

impl Pool {
    fn ensure(&mut self, n: usize) {
        while self.workers.len() < n {
            let slot = Arc::new(Slot { state: Mutex::new(State::default()), wake: Condvar::new() });
            let s2 = slot.clone();
            let handle = std::thread::Builder::new()
                .name(self.name.into())
                .spawn(move || worker(s2))
                .expect("failed to start a render thread");
            self.workers.push((slot, handle));
        }
    }

    /// Run every job to completion: the first on the calling thread, the rest on workers.
    /// Returns only after all jobs have finished, so jobs may borrow from the caller.
    pub fn run<'a, F: FnOnce() + Send + 'a>(&mut self, mut jobs: Vec<F>) {
        if jobs.is_empty() {
            return;
        }
        let first = jobs.remove(0);
        self.ensure(jobs.len());
        let batch = Arc::new(Batch { pending: AtomicUsize::new(jobs.len()), left: Mutex::new((jobs.len(), false)), done: Condvar::new() });
        for (job, (slot, _)) in jobs.into_iter().zip(self.workers.iter()) {
            let b = batch.clone();
            let wrapped = move || {
                let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_ok();
                let mut l = b.left.lock().unwrap();
                b.pending.fetch_sub(1, Ordering::Release);
                l.0 -= 1;
                l.1 |= !ok;
                if l.0 == 0 {
                    b.done.notify_one();
                }
            };
            let boxed: Box<dyn FnOnce() + Send + 'a> = Box::new(wrapped);
            // SAFETY: `run` does not return (or unwind) before every job has completed (the wait
            // below runs even if `first` panics), so borrows with lifetime 'a outlive the jobs.
            let boxed: Job = unsafe { std::mem::transmute::<Box<dyn FnOnce() + Send + 'a>, Job>(boxed) };
            let mut s = slot.state.lock().unwrap();
            s.job = Some(boxed);
            slot.wake.notify_one();
        }
        let first_ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(first)).is_ok();
        // the other chunks usually finish within microseconds of this one: spin briefly before
        // sleeping (OpenMP's default wait policy does the same)
        let spin = std::time::Instant::now();
        while batch.pending.load(Ordering::Acquire) > 0 && spin.elapsed() < self.spin {
            std::hint::spin_loop();
        }
        let mut l = batch.left.lock().unwrap();
        while l.0 > 0 {
            l = batch.done.wait(l).unwrap();
        }
        assert!(first_ok && !l.1, "render thread panicked");
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        for (slot, _) in &self.workers {
            slot.state.lock().unwrap().quit = true;
            slot.wake.notify_one();
        }
        for (_, h) in self.workers.drain(..) {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn runs_borrowing_jobs_and_reuses_workers() {
        let mut pool = super::Pool::default();
        let mut data = vec![0u32; 64];
        for round in 1..=50u32 {
            let jobs: Vec<_> = data.chunks_mut(8).map(|c| move || c.iter_mut().for_each(|v| *v += round)).collect();
            pool.run(jobs);
        }
        assert!(data.iter().all(|&v| v == (1..=50).sum::<u32>()));
        assert_eq!(pool.workers(), 7);
    }

    #[test]
    #[should_panic(expected = "render thread panicked")]
    fn propagates_worker_panics() {
        let mut pool = super::Pool::default();
        let jobs: Vec<Box<dyn FnOnce() + Send>> = vec![Box::new(|| {}), Box::new(|| panic!("boom"))];
        pool.run(jobs);
    }
}
