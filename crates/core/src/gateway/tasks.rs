//! Track background work that must finish before shutdown.
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

// Open connections must finish even when no further events arrive.
pub async fn wait_for_shutdown(shutdown: Arc<AtomicBool>) {
    while !shutdown.load(Ordering::Acquire) {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

#[derive(Clone, Default)]
pub struct TaskTracker {
    inner: Arc<TaskTrackerInner>,
}

#[derive(Default)]
struct TaskTrackerInner {
    active: AtomicUsize,
    idle: tokio::sync::Notify,
}

impl TaskTracker {
    pub fn register(&self) {
        self.inner.active.fetch_add(1, Ordering::AcqRel);
    }

    pub fn complete(&self) {
        match self
            .inner
            .active
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
        {
            Ok(1) => self.inner.idle.notify_waiters(),
            Err(_) => tracing::error!("gateway task tracker underflow"),
            _ => {}
        }
    }

    pub fn active_count(&self) -> usize {
        self.inner.active.load(Ordering::Acquire)
    }

    pub async fn wait_for_idle(&self) {
        loop {
            // Subscribe before reading the count so the last completion cannot race us.
            let idle = self.inner.idle.notified();
            if self.active_count() == 0 {
                return;
            }
            idle.await;
        }
    }
}

pub struct TaskRegistration {
    tracker: TaskTracker,
}

impl TaskRegistration {
    pub fn new(tracker: TaskTracker) -> Self {
        tracker.register();
        Self { tracker }
    }
}

impl Drop for TaskRegistration {
    fn drop(&mut self) {
        self.tracker.complete();
    }
}
