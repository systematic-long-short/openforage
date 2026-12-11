//! Persistent warm pool of Python `forager_runtime.kernel` subprocesses.
//!
//! Eliminates per-action cold Python spawns across CLI, TUI, and Electron Desktop,
//! automatically respawning a slot if a kernel crashes or hits EOF.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, PoisonError};

use forager_core::{Kernel, KernelError};
use forager_types::Failure;
use serde_json::Value;

const DEFAULT_POOL_SIZE: usize = 2;
const MAX_POOL_SIZE: usize = 8;

/// Thread-safe bounded pool of persistent warm [`Kernel`] instances.
pub struct WarmKernelPool {
    max_slots: usize,
    state: Mutex<PoolState>,
    available: Condvar,
}

struct PoolState {
    idle: VecDeque<Kernel>,
    active: usize,
    shutting_down: bool,
}

impl WarmKernelPool {
    /// Creates a new pool with up to `max_slots` warm Python kernel workers.
    #[must_use]
    pub fn new(max_slots: usize) -> Self {
        let bounded = max_slots.clamp(1, MAX_POOL_SIZE);
        Self {
            max_slots: bounded,
            state: Mutex::new(PoolState {
                idle: VecDeque::with_capacity(bounded),
                active: 0,
                shutting_down: false,
            }),
            available: Condvar::new(),
        }
    }

    /// Creates a pool with the default concurrency (`3` persistent warm slots).
    #[must_use]
    pub fn default_pool() -> Self {
        let size = std::env::var("FORAGER_KERNEL_POOL")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(DEFAULT_POOL_SIZE);
        Self::new(size)
    }

    /// Returns the configured maximum slot capacity of this warm pool.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.max_slots
    }

    /// Pre-warms one kernel slot in the background so the very first UI action is fast.
    pub fn prewarm_one(&self) {
        if let Ok(kernel) = Kernel::start() {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if !guard.shutting_down && guard.idle.len() + guard.active < self.max_slots {
                guard.idle.push_back(kernel);
                self.available.notify_one();
            }
        }
    }

    /// Executes one tool call against a warm kernel, retrying once if a stale worker died.
    ///
    /// # Errors
    ///
    /// Returns [`KernelError`] if a kernel cannot start or fails twice in a row.
    pub fn call(&self, name: &str, args: Value) -> Result<Result<Value, Failure>, KernelError> {
        let mut kernel = self.checkout()?;
        let outcome = kernel.call(name, args.clone());
        match outcome {
            Ok(result) => {
                self.checkin(kernel);
                Ok(result)
            }
            Err(KernelError::Closed | KernelError::Io(_)) => {
                drop(kernel);
                match Kernel::start() {
                    Ok(mut fresh) => {
                        let retry = fresh.call(name, args);
                        if retry.is_ok() {
                            self.checkin(fresh);
                        } else {
                            self.release_slot();
                        }
                        retry
                    }
                    Err(err) => {
                        self.release_slot();
                        Err(err)
                    }
                }
            }
            Err(err) => {
                self.release_slot();
                Err(err)
            }
        }
    }

    /// Marks the pool shutting down and drops all idle kernel children cleanly.
    pub fn shutdown(&self) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.shutting_down = true;
        guard.idle.clear();
        self.available.notify_all();
    }

    fn checkout(&self) -> Result<Kernel, KernelError> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if guard.shutting_down {
                return Err(KernelError::Closed);
            }
            if let Some(kernel) = guard.idle.pop_front() {
                guard.active += 1;
                return Ok(kernel);
            }
            if guard.active < self.max_slots {
                guard.active += 1;
                drop(guard);
                return match Kernel::start() {
                    Ok(kernel) => Ok(kernel),
                    Err(err) => {
                        self.release_slot();
                        Err(err)
                    }
                };
            }
            guard = self
                .available
                .wait(guard)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn checkin(&self, kernel: Kernel) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.active = guard.active.saturating_sub(1);
        if !guard.shutting_down && guard.idle.len() < self.max_slots {
            guard.idle.push_back(kernel);
        }
        self.available.notify_one();
    }

    fn release_slot(&self) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.active = guard.active.saturating_sub(1);
        self.available.notify_one();
    }
}
