use super::{Engine, EPOCH_PERIOD};
use anyhow::{Context, Result};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Instant;

pub(super) static TICKERS: TickerPool = TickerPool(Mutex::new(None));

pub(super) struct TickerPool(Mutex<Option<SharedTicker>>);

struct SharedTicker {
    hosts: usize,
    state: Arc<TickerState>,
    worker: JoinHandle<()>,
}

struct TickerState {
    ticks: AtomicUsize,
    shutdown: AtomicBool,
    gate: Mutex<()>,
    wake: Condvar,
}

impl Default for TickerState {
    fn default() -> Self {
        Self {
            ticks: AtomicUsize::new(0),
            shutdown: AtomicBool::new(false),
            gate: Mutex::new(()),
            wake: Condvar::new(),
        }
    }
}

impl TickerPool {
    pub(super) fn acquire(&self, engine: &Engine) -> Result<TickerLease<'_>> {
        let mut shared = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if shared.is_none() {
            *shared = Some(SharedTicker::start(engine.clone())?);
        }
        let ticker = shared.as_mut().unwrap();
        ticker.hosts += 1;
        Ok(TickerLease {
            pool: self,
            state: Arc::clone(&ticker.state),
        })
    }
}

impl SharedTicker {
    fn start(engine: Engine) -> Result<Self> {
        // The Luau engine enables exceptions; its stores have a separate epoch counter.
        let script_engine = super::script_host_engine()?.clone();
        let state = Arc::new(TickerState::default());
        let worker_state = Arc::clone(&state);
        let (ready, started) = std::sync::mpsc::sync_channel(0);
        let worker = std::thread::Builder::new()
            .name("codemod-epoch".into())
            .spawn(move || {
                if ready.send(()).is_err() {
                    return;
                }
                loop {
                    {
                        let guard = worker_state
                            .gate
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        let _guard = worker_state
                            .wake
                            .wait_while(guard, |_| {
                                worker_state.ticks.load(Ordering::Acquire) == 0
                                    && !worker_state.shutdown.load(Ordering::Acquire)
                            })
                            .unwrap_or_else(PoisonError::into_inner);
                    }
                    if worker_state.shutdown.load(Ordering::Acquire) {
                        break;
                    }
                    let mut next = Instant::now() + EPOCH_PERIOD;
                    while worker_state.ticks.load(Ordering::Acquire) != 0
                        && !worker_state.shutdown.load(Ordering::Acquire)
                    {
                        let now = Instant::now();
                        if now >= next {
                            engine.increment_epoch();
                            script_engine.increment_epoch();
                            next = now + EPOCH_PERIOD;
                        } else {
                            std::hint::spin_loop();
                        }
                    }
                }
            })?;
        if let Err(error) = started.recv() {
            let _ = worker.join();
            return Err(error).context("start code-mod epoch ticker");
        }
        Ok(Self {
            hosts: 0,
            state,
            worker,
        })
    }
}

pub(super) struct TickerLease<'a> {
    pool: &'a TickerPool,
    state: Arc<TickerState>,
}

impl TickerLease<'_> {
    pub(super) fn enter(&self) -> EpochGuard<'_> {
        let prev = self.state.ticks.fetch_add(1, Ordering::AcqRel);
        if prev == 0 {
            let _guard = self.state.gate.lock().unwrap_or_else(PoisonError::into_inner);
            self.state.wake.notify_one();
        }
        EpochGuard(&self.state)
    }
}

impl Drop for TickerLease<'_> {
    fn drop(&mut self) {
        let mut shared = self.pool.0.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(ticker) = shared.as_mut() else {
            return;
        };
        ticker.hosts = ticker.hosts.saturating_sub(1);
        if ticker.hosts == 0 {
            let ticker = shared.take().unwrap();
            ticker.state.shutdown.store(true, Ordering::Release);
            {
                let _guard = ticker
                    .state
                    .gate
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                ticker.state.wake.notify_one();
            }
            // Keep the pool locked until the old worker exits. A concurrent host
            // can then start a new worker without overlapping epoch sources.
            if ticker.worker.join().is_err() {
                tracing::error!("code-mod epoch ticker panicked");
            }
        }
    }
}

pub(super) struct EpochGuard<'a>(&'a TickerState);

impl Drop for EpochGuard<'_> {
    fn drop(&mut self) {
        self.0.ticks.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_lease_joins_worker_and_next_lease_restarts_it() {
        let pool = TickerPool(Mutex::new(None));
        let engine = Engine::default();
        let first = pool.acquire(&engine).unwrap();
        let second = pool.acquire(&engine).unwrap();
        let worker = Arc::downgrade(&first.state);
        assert!(Arc::ptr_eq(&first.state, &second.state));
        drop(first);
        assert!(worker.upgrade().is_some());
        {
            let _tick = second.enter();
            assert_eq!(second.state.ticks.load(Ordering::Acquire), 1);
        }
        drop(second);
        assert!(
            worker.upgrade().is_none(),
            "the worker still holds the state"
        );
        assert!(pool.0.lock().unwrap().is_none());
        let again = pool.acquire(&engine).unwrap();
        assert_eq!(again.state.ticks.load(Ordering::Acquire), 0);
    }
}
