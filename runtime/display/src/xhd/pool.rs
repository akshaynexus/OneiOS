// SPDX-License-Identifier: MIT
//! Reusable, zero-polling horizontal-strip worker pool for [`super::Snapshot::scan`] and [`super::copy`].
//!
//! Spawns `STRIP_WORKERS - 1` background threads that block on a `Condvar` when idle; the calling thread executes
//! strip 0 directly so all `STRIP_WORKERS` horizontal strips run in parallel with zero busy polling and minimal wake
//! latency.

use std::any::Any;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};

/// Total parallel workers (calling thread + `STRIP_WORKERS - 1` background threads).
pub(crate) const STRIP_WORKERS: usize = 4;

/// Minimum row count to dispatch to the strip pool; smaller frames/rects run single-threaded.
pub(crate) const PARALLEL_MIN_ROWS: u32 = 64;

/// xnuhost's `OPTION_STRIPS` (display-strips=on): off until its options say so, so a host row without it (the S24
/// Ultra's) keeps the one-thread scan and copy of before 2026-12-12 and no strip thread is ever started.
static ENABLED: AtomicBool = AtomicBool::new(false);

/// Set from xnuhost's options message (`protocol.rs`), before any frame.
pub(crate) fn set_enabled(on: bool) {
    if ENABLED.swap(on, Ordering::Relaxed) != on {
        // The proof line of the switch (once a change, at the options): the stats' "N motion-bypass" follows.
        eprintln!(
            "oneios-display: display-strips {}: frames scanned and copied {}",
            if on { "on" } else { "off" },
            if on { "in 4 row strips, full-screen motion without the per-tile hashes" } else { "by one thread" }
        );
    }
}

/// Whether the strips (and the motion-bypass scan) are on.
#[cfg(not(test))]
pub(crate) fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

#[cfg(test)]
thread_local! {
    static TEST_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: per thread, so a test that turns the strips on never changes another test's scan.
#[cfg(test)]
pub(crate) fn enabled() -> bool {
    let _ = &ENABLED;
    TEST_ENABLED.with(|c| c.get())
}

#[cfg(test)]
pub(crate) fn set_enabled_for_test(on: bool) {
    TEST_ENABLED.with(|c| c.set(on));
}

struct Job {
    run: unsafe fn(*const (), usize),
    ctx: *const (),
    strips: usize,
}

// SAFETY: `Job` is only executed while the calling thread is blocked in `for_each_mut`, and the caller's `F: Sync` and
// disjoint `&mut T` (where `T: Send`) ensure every strip accesses disjoint mutable state and shared immutable state.
unsafe impl Send for Job {}

struct State {
    generation: u64,
    job: Option<Job>,
    shutdown: bool,
    panic: Option<Box<dyn Any + Send>>,
}

struct Shared {
    state: Mutex<State>,
    wake_workers: Condvar,
    wake_caller: Condvar,
    remaining: AtomicUsize,
}

pub(crate) struct StripPool {
    /// Serializes concurrent callers (e.g. parallel unit tests calling `xhd::copy`).
    dispatch: Mutex<()>,
    shared: Arc<Shared>,
    workers: usize,
    handles: Vec<JoinHandle<()>>,
}

impl StripPool {
    pub(crate) fn new(workers: usize) -> StripPool {
        let workers = workers.max(1);
        let shared = Arc::new(Shared {
            state: Mutex::new(State { generation: 0, job: None, shutdown: false, panic: None }),
            wake_workers: Condvar::new(),
            wake_caller: Condvar::new(),
            remaining: AtomicUsize::new(0),
        });
        let mut handles = Vec::with_capacity(workers - 1);
        for worker_id in 1..workers {
            let shared = Arc::clone(&shared);
            match thread::Builder::new()
                .name(format!("xhd-strip-{worker_id}"))
                .spawn(move || worker_loop(shared, worker_id))
            {
                Ok(handle) => handles.push(handle),
                Err(_) => break,
            }
        }
        let actual_workers = handles.len() + 1;
        StripPool { dispatch: Mutex::new(()), shared, workers: actual_workers, handles }
    }

    pub(crate) fn workers(&self) -> usize {
        self.workers
    }

    /// Runs `f(item)` for every item in `items` in parallel across up to `self.workers` threads, blocking on a
    /// `Condvar` until every item has completed.
    pub(crate) fn for_each_mut<T, F>(&self, items: &mut [T], f: F)
    where
        T: Send,
        F: Fn(&mut T) + Sync,
    {
        let n = items.len();
        if n == 0 {
            return;
        }
        if n == 1 || self.workers <= 1 {
            for item in items {
                f(item);
            }
            return;
        }
        let strips = n.min(self.workers);

        struct Ctx<'a, T, F> {
            ptr: *mut T,
            len: usize,
            strips: usize,
            f: &'a F,
        }

        unsafe fn trampoline<T, F: Fn(&mut T)>(ctx: *const (), strip: usize) {
            // SAFETY: `ctx` points to the live `Ctx` on the caller's stack until `remaining` reaches 0; each `strip`
            // in `0..c.strips` computes a disjoint `[start..end)` subrange of `0..c.len`.
            let c = unsafe { &*(ctx as *const Ctx<'_, T, F>) };
            let start = strip * c.len / c.strips;
            let end = (strip + 1) * c.len / c.strips;
            for i in start..end {
                // SAFETY: `i` is in `0..c.len` and disjoint across all `strip` indices.
                let item = unsafe { &mut *c.ptr.add(i) };
                (c.f)(item);
            }
        }

        let ctx = Ctx { ptr: items.as_mut_ptr(), len: n, strips, f: &f };
        let _guard = self.dispatch.lock().unwrap_or_else(|e| e.into_inner());
        let bg_active = strips - 1;
        {
            let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            self.shared.remaining.store(bg_active, Ordering::Release);
            st.job = Some(Job { run: trampoline::<T, F>, ctx: (&ctx as *const Ctx<'_, T, F>).cast::<()>(), strips });
            st.generation = st.generation.wrapping_add(1);
            self.shared.wake_workers.notify_all();
        }

        // Calling thread executes strip 0 directly while background workers execute 1..strips.
        let caller_res = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: `ctx` is live and strip 0 is disjoint from strips 1..strips.
            unsafe { trampoline::<T, F>((&ctx as *const Ctx<'_, T, F>).cast::<()>(), 0) };
        }));

        let worker_panic = {
            let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            while self.shared.remaining.load(Ordering::Acquire) != 0 {
                st = self.shared.wake_caller.wait(st).unwrap_or_else(|e| e.into_inner());
            }
            st.job = None;
            st.panic.take()
        };

        if let Err(payload) = caller_res {
            resume_unwind(payload);
        }
        if let Some(payload) = worker_panic {
            resume_unwind(payload);
        }
    }
}

impl Drop for StripPool {
    fn drop(&mut self) {
        {
            let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            st.shutdown = true;
            self.shared.wake_workers.notify_all();
        }
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

fn worker_loop(shared: Arc<Shared>, worker_id: usize) {
    let mut seen_gen = 0u64;
    loop {
        let job = {
            let mut st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            while st.generation == seen_gen && !st.shutdown {
                st = shared.wake_workers.wait(st).unwrap_or_else(|e| e.into_inner());
            }
            if st.shutdown {
                return;
            }
            seen_gen = st.generation;
            match &st.job {
                Some(j) if worker_id < j.strips => Some((j.run, j.ctx)),
                _ => None,
            }
        };

        if let Some((run, ctx)) = job {
            let res = catch_unwind(AssertUnwindSafe(|| {
                // SAFETY: `ctx` remains valid until `remaining` reaches 0 and `wake_caller` is notified.
                unsafe { run(ctx, worker_id) };
            }));
            if let Err(payload) = res {
                let mut st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                if st.panic.is_none() {
                    st.panic = Some(payload);
                }
            }
            if shared.remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
                let _st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                shared.wake_caller.notify_one();
            }
        }
    }
}

pub(crate) fn strip_pool() -> &'static StripPool {
    static POOL: OnceLock<StripPool> = OnceLock::new();
    POOL.get_or_init(|| StripPool::new(STRIP_WORKERS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_pool_reusable_and_exact() {
        let pool = StripPool::new(4);
        assert_eq!(pool.workers(), 4);
        for len in [0usize, 1, 2, 3, 4, 7] {
            let mut items: Vec<usize> = (0..len).collect();
            pool.for_each_mut(&mut items, |v| {
                *v = (*v + 1) * 17;
            });
            let expected: Vec<usize> = (0..len).map(|v| (v + 1) * 17).collect();
            assert_eq!(items, expected);
        }
    }
}
