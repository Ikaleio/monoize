use super::SandboxLimits;
use rquickjs::{Context, Ctx, Runtime};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

/// Upper bounds on the dedicated bounded QuickJS worker pool. At most
/// `MAX_POOLED_WORKERS` persistent OS threads each retain a single reusable
/// `Runtime` (each invocation still runs in a brand-new `Context::full(&runtime)`
/// followed by `run_gc()`). Any concurrency above `MAX_POOLED_WORKERS` runs on
/// `spawn_blocking` with a one-shot runtime dropped immediately after use so
/// Tokio's blocking pool never accumulates thread-local QuickJS heaps.
const MAX_POOLED_WORKERS: usize = 4;
const POOLED_RUNTIME_MAX_USES: u32 = 256;
const POOLED_RUNTIME_MAX_RETAINED_BYTES: usize = 2 * 1024 * 1024;

pub(super) struct PooledRuntime {
    runtime: Runtime,
    uses: u32,
}

type SandboxJob = Box<dyn FnOnce(&mut Option<PooledRuntime>) + Send + 'static>;

struct SandboxWorkerPool {
    idle: Vec<std::sync::mpsc::SyncSender<SandboxJob>>,
    spawned: usize,
}

static SANDBOX_WORKERS: LazyLock<Mutex<SandboxWorkerPool>> = LazyLock::new(|| {
    Mutex::new(SandboxWorkerPool {
        idle: Vec::with_capacity(MAX_POOLED_WORKERS),
        spawned: 0,
    })
});

fn acquire_pooled_worker() -> Option<std::sync::mpsc::SyncSender<SandboxJob>> {
    let mut pool = SANDBOX_WORKERS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(tx) = pool.idle.pop() {
        return Some(tx);
    }
    if pool.spawned >= MAX_POOLED_WORKERS {
        return None;
    }
    let worker_idx = pool.spawned;
    pool.spawned += 1;
    struct WorkerSlotGuard;
    impl Drop for WorkerSlotGuard {
        fn drop(&mut self) {
            let mut pool = SANDBOX_WORKERS.lock().unwrap_or_else(|e| e.into_inner());
            pool.spawned = pool.spawned.saturating_sub(1);
        }
    }

    let (tx, rx) = std::sync::mpsc::sync_channel::<SandboxJob>(1);
    let tx_return = tx.clone();
    let spawned = std::thread::Builder::new()
        .name(format!("quickjs-sandbox-{worker_idx}"))
        .spawn(move || {
            let _guard = WorkerSlotGuard;
            let mut slot: Option<PooledRuntime> = None;
            while let Ok(job) = rx.recv() {
                job(&mut slot);
                let mut pool = SANDBOX_WORKERS.lock().unwrap_or_else(|e| e.into_inner());
                pool.idle.push(tx_return.clone());
            }
        });
    match spawned {
        Ok(_) => Some(tx),
        Err(error) => {
            pool.spawned -= 1;
            tracing::warn!(%error, "failed to spawn dedicated QuickJS sandbox worker");
            None
        }
    }
}

pub(super) async fn run_in_sandbox_pool<R, F>(work: F) -> Result<R, String>
where
    R: Send + 'static,
    F: FnOnce(&mut Option<PooledRuntime>, bool) -> R + Send + 'static,
{
    if let Some(worker_tx) = acquire_pooled_worker() {
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        let job: SandboxJob = Box::new(move |slot| {
            let result = work(slot, true);
            let _ = done_tx.send(result);
        });
        if worker_tx.send(job).is_ok() {
            return done_rx
                .await
                .map_err(|_| "sandbox worker exited unexpectedly".to_string());
        }
        return Err("sandbox worker channel closed".to_string());
    }
    tokio::task::spawn_blocking(move || {
        let mut ephemeral: Option<PooledRuntime> = None;
        work(&mut ephemeral, false)
    })
    .await
    .map_err(|error| format!("sandbox task failed: {error}"))
}

fn take_or_create_runtime(slot: &mut Option<PooledRuntime>) -> Result<PooledRuntime, String> {
    if let Some(pooled) = slot.take() {
        return Ok(pooled);
    }
    let runtime = Runtime::new_with_alloc(rquickjs::allocator::RustAllocator)
        .map_err(|error| format!("sandbox runtime init: {error}"))?;
    Ok(PooledRuntime { runtime, uses: 0 })
}

fn return_runtime(
    slot: &mut Option<PooledRuntime>,
    mut pooled: PooledRuntime,
    ok: bool,
    keep: bool,
) {
    pooled.runtime.set_interrupt_handler(None);
    pooled.runtime.run_gc();
    pooled.uses = pooled.uses.saturating_add(1);
    let retained = pooled.runtime.memory_usage().malloc_size.max(0) as usize;
    if keep
        && ok
        && !pooled.runtime.is_job_pending()
        && pooled.uses < POOLED_RUNTIME_MAX_USES
        && retained <= POOLED_RUNTIME_MAX_RETAINED_BYTES
    {
        *slot = Some(pooled);
    } else {
        drop(pooled);
    }
}

fn prepare_context(
    runtime: &Runtime,
    limits: &SandboxLimits,
    deadline: Instant,
) -> Result<Context, String> {
    runtime.set_memory_limit(limits.memory_limit_bytes);
    runtime.set_max_stack_size(limits.stack_limit_bytes);
    // CJS-EX-2: the interrupt handler enforces the wall-clock budget for pure
    // JS execution; host fetch time is bounded separately by capping each
    // fetch timeout to the remaining budget.
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));
    Context::full(runtime).map_err(|error| format!("sandbox context init: {error}"))
}

pub(super) fn with_pooled_context<R>(
    slot: &mut Option<PooledRuntime>,
    keep: bool,
    limits: &SandboxLimits,
    deadline: Instant,
    work: impl FnOnce(&Ctx<'_>) -> Result<R, String>,
) -> Result<R, String> {
    let pooled = take_or_create_runtime(slot)?;
    let context = match prepare_context(&pooled.runtime, limits, deadline) {
        Ok(context) => context,
        Err(err) => {
            drop(pooled);
            return Err(err);
        }
    };
    let result = context.with(|ctx| work(&ctx));
    drop(context);
    return_runtime(slot, pooled, result.is_ok(), keep);
    result
}

pub(super) fn sandbox_semaphore() -> Arc<tokio::sync::Semaphore> {
    static POOL: LazyLock<Mutex<(usize, Arc<tokio::sync::Semaphore>)>> =
        LazyLock::new(|| Mutex::new((0, Arc::new(tokio::sync::Semaphore::new(0)))));
    let mut pool = POOL.lock().unwrap();
    let size = crate::runtime_settings::current()
        .custom_js_max_concurrency
        .max(1);
    if pool.0 != size {
        *pool = (size, Arc::new(tokio::sync::Semaphore::new(size)));
    }
    pool.1.clone()
}
