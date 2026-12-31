//! `#155` `Ordering::SeqCst` 有界自适应 `MorselPool` + `OnceLock` env 缓存 + `wasm32` 单线程桩
//!
//! 五大并发防护（遵循 `docs/rules/并发规范.md`）：
//! 1. 全局统一 `Ordering::SeqCst`（`abort`、`remaining`、`idle_permits`、`next_idx`）；
//! 2. Lost-Wakeup 防护：最后一个离开任务的 Worker 写 `*done = true` 前持有 `done` 锁再 `notify_one()`；
//! 3. RAII `WaveJoinGuard`：任何提前返回 / `Err` / unwind 先 `abort.store(true, SeqCst)` 并阻塞至 `remaining == 0`，
//!    且被外部 `abort` 中止的 Worker 绝不覆盖既有 `first_err`；
//! 4. Worker 内 `QueryGuardSnapshot::reinstall()` 置于 `std::panic::catch_unwind` 外层确保退栈自动清零 TLS `GUARD`；
//! 5. TLS `IN_MORSEL_WORKER` 防重入死锁 + `Mutex<VecDeque<...>>` 多作业共享排队不卡死。

use crate::error::ExprError;
use crate::exec::guard;
#[cfg(not(target_arch = "wasm32"))]
use crate::exec::guard::QueryGuardSnapshot;
#[cfg(any(test, not(target_arch = "wasm32")))]
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
#[cfg(not(target_arch = "wasm32"))]
use std::{
    collections::VecDeque,
    sync::{atomic::AtomicUsize, Arc, Condvar, Mutex},
};

const ABORT_MARKER: &str = "__rena_morsel_wave_aborted__";

#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    static IN_MORSEL_WORKER: Cell<bool> = const { Cell::new(false) };
}
#[cfg(test)]
thread_local! {
    static TEST_VEC_OVERRIDE: Cell<Option<bool>> = const { Cell::new(None) };
    static TEST_WORKERS_OVERRIDE: Cell<Option<usize>> = const { Cell::new(None) };
}

static VECTORIZED_ENV: OnceLock<bool> = OnceLock::new();
#[cfg(not(target_arch = "wasm32"))]
static WORKERS_ENV: OnceLock<usize> = OnceLock::new();

#[inline]
fn parse_env_bool(val: &str) -> bool {
    !matches!(
        val.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "off" | "no"
    )
}

/// 运行期查 `RENA_QUERY_VECTORIZED`（`OnceLock` 缓存一次解析，默认 `true`）。
#[inline]
pub(crate) fn vectorized_enabled() -> bool {
    #[cfg(test)]
    if let Some(v) = TEST_VEC_OVERRIDE.with(|c| c.get()) {
        return v;
    }
    *VECTORIZED_ENV.get_or_init(|| match std::env::var("RENA_QUERY_VECTORIZED") {
        Ok(v) => parse_env_bool(&v),
        Err(_) => true,
    })
}

/// 运行期查 `RENA_QUERY_PARALLEL_WORKERS`（`OnceLock` 缓存，缺省逻辑核数裁剪到 `1..=8`）。
#[inline]
pub(crate) fn configured_parallel_workers() -> usize {
    #[cfg(test)]
    if let Some(w) = TEST_WORKERS_OVERRIDE.with(|c| c.get()) {
        return w.clamp(1, 16);
    }
    #[cfg(target_arch = "wasm32")]
    {
        1
    }
    #[cfg(not(target_arch = "wasm32"))]
    *WORKERS_ENV.get_or_init(|| {
        std::env::var("RENA_QUERY_PARALLEL_WORKERS")
            .ok()
            .and_then(|raw| raw.trim().parse::<usize>().ok())
            .map(|n| n.clamp(1, 32))
            .unwrap_or_else(|| {
                std::thread::available_parallelism()
                    .map(|n| n.get())
                    .unwrap_or(4)
                    .clamp(1, 8)
            })
    })
}

#[cfg(test)]
pub(crate) struct ScopedEnvOverride {
    prev_vec: Option<bool>,
    prev_workers: Option<usize>,
}
#[cfg(test)]
impl ScopedEnvOverride {
    pub(crate) fn set(vec: Option<bool>, workers: Option<usize>) -> Self {
        Self {
            prev_vec: TEST_VEC_OVERRIDE.with(|c| c.replace(vec)),
            prev_workers: TEST_WORKERS_OVERRIDE.with(|c| c.replace(workers)),
        }
    }
}
#[cfg(test)]
impl Drop for ScopedEnvOverride {
    fn drop(&mut self) {
        TEST_VEC_OVERRIDE.with(|c| c.set(self.prev_vec));
        TEST_WORKERS_OVERRIDE.with(|c| c.set(self.prev_workers));
    }
}

/// Worker 安全只读检查点（仅检 Wave `abort`、取消与墙钟 deadline，**严禁**递增 `max_records`）。
#[inline]
pub(crate) fn worker_checkpoint(abort: &AtomicBool) -> Result<(), ExprError> {
    if abort.load(Ordering::SeqCst) {
        return Err(ExprError::Value(ABORT_MARKER.into()));
    }
    if let Some(msg) = guard::check_cancelled_or_expired() {
        return Err(ExprError::ResourceLimit(msg));
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
#[inline]
fn is_abort_sentinel(e: &ExprError) -> bool {
    matches!(e, ExprError::Value(m) if m == ABORT_MARKER)
}
#[cfg(not(target_arch = "wasm32"))]
#[inline]
pub(crate) fn in_morsel_worker() -> bool {
    IN_MORSEL_WORKER.with(|c| c.get())
}

#[cfg(not(target_arch = "wasm32"))]
struct InWorkerTlsGuard(bool);
#[cfg(not(target_arch = "wasm32"))]
impl InWorkerTlsGuard {
    fn enter() -> Self {
        Self(IN_MORSEL_WORKER.with(|c| c.replace(true)))
    }
}
#[cfg(not(target_arch = "wasm32"))]
impl Drop for InWorkerTlsGuard {
    fn drop(&mut self) {
        IN_MORSEL_WORKER.with(|c| c.set(self.0));
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod native_pool {
    use super::*;
    type TaskFn = Box<dyn FnOnce() + Send + 'static>;

    fn format_panic_payload(payload: Box<dyn std::any::Any + Send>) -> ExprError {
        let msg = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic".to_string());
        ExprError::Value(format!("morsel worker panic: {msg}"))
    }

    struct WaveState {
        remaining: AtomicUsize,
        abort: AtomicBool,
        done: Mutex<bool>,
        cv: Condvar,
        first_err: Mutex<Option<ExprError>>,
    }

    impl WaveState {
        fn new(tasks: usize) -> Arc<Self> {
            Arc::new(Self {
                remaining: AtomicUsize::new(tasks),
                abort: AtomicBool::new(false),
                done: Mutex::new(false),
                cv: Condvar::new(),
                first_err: Mutex::new(None),
            })
        }
        fn record_real_error(&self, err: ExprError) {
            if is_abort_sentinel(&err) {
                return;
            }
            if let Ok(mut slot) = self.first_err.lock() {
                if slot.is_none() {
                    *slot = Some(err);
                }
            }
            self.abort.store(true, Ordering::SeqCst);
        }
        fn finish_one(&self) {
            if self.remaining.fetch_sub(1, Ordering::SeqCst) == 1 {
                if let Ok(mut d) = self.done.lock() {
                    *d = true;
                }
                self.cv.notify_one();
            }
        }
        fn wait_all(&self) {
            let Ok(mut d) = self.done.lock() else { return };
            while !*d {
                d = match self.cv.wait(d) {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
            }
        }
    }

    struct WaveJoinGuard {
        state: Arc<WaveState>,
        joined: bool,
    }
    impl WaveJoinGuard {
        fn new(state: Arc<WaveState>) -> Self {
            Self {
                state,
                joined: false,
            }
        }
        fn join_and_take_err(mut self) -> Result<(), ExprError> {
            self.state.wait_all();
            self.joined = true;
            match self.state.first_err.lock().ok().and_then(|mut s| s.take()) {
                Some(e) => Err(e),
                None => Ok(()),
            }
        }
    }
    impl Drop for WaveJoinGuard {
        fn drop(&mut self) {
            if !self.joined {
                self.state.abort.store(true, Ordering::SeqCst);
                self.state.wait_all();
            }
        }
    }

    struct PoolInner {
        idle_permits: AtomicUsize,
        queue: Mutex<VecDeque<TaskFn>>,
        work_cv: Condvar,
    }
    impl PoolInner {
        fn worker_loop(self: Arc<Self>) {
            loop {
                let task = {
                    let Ok(mut q) = self.queue.lock() else { return };
                    while q.is_empty() {
                        q = match self.work_cv.wait(q) {
                            Ok(g) => g,
                            Err(p) => p.into_inner(),
                        };
                    }
                    q.pop_front()
                };
                if let Some(run) = task {
                    run();
                }
            }
        }
    }

    /// CAS 空闲工作线程许可守卫（`Drop` 必定全额归还）。
    pub(crate) struct WorkerPermitGuard {
        inner: Arc<PoolInner>,
        acquired: usize,
    }
    impl WorkerPermitGuard {
        #[inline]
        pub(crate) fn acquired(&self) -> usize {
            self.acquired
        }
    }
    impl Drop for WorkerPermitGuard {
        fn drop(&mut self) {
            if self.acquired > 0 {
                self.inner
                    .idle_permits
                    .fetch_add(self.acquired, Ordering::SeqCst);
            }
        }
    }

    /// 全局有界自适应工作池。
    pub(crate) struct MorselPool {
        max_workers: usize,
        inner: Arc<PoolInner>,
    }
    static GLOBAL_POOL: OnceLock<MorselPool> = OnceLock::new();

    impl MorselPool {
        pub(crate) fn global() -> &'static Self {
            GLOBAL_POOL.get_or_init(|| Self::new_with_workers(configured_parallel_workers()))
        }

        pub(crate) fn new_with_workers(worker_count: usize) -> Self {
            let cap = worker_count.max(1);
            let inner = Arc::new(PoolInner {
                idle_permits: AtomicUsize::new(cap),
                queue: Mutex::new(VecDeque::new()),
                work_cv: Condvar::new(),
            });
            for idx in 0..cap {
                let cloned = Arc::clone(&inner);
                let _ = std::thread::Builder::new()
                    .name(format!("rena-morsel-{idx}"))
                    .spawn(move || cloned.worker_loop());
            }
            Self {
                max_workers: cap,
                inner,
            }
        }

        #[inline]
        pub(crate) fn has_idle_permits(&self) -> bool {
            !in_morsel_worker() && self.inner.idle_permits.load(Ordering::Relaxed) > 0
        }

        pub(crate) fn try_acquire_permits(&self, want: usize) -> WorkerPermitGuard {
            if want == 0 || in_morsel_worker() {
                return WorkerPermitGuard {
                    inner: Arc::clone(&self.inner),
                    acquired: 0,
                };
            }
            let target = want.min(self.max_workers);
            let mut cur = self.inner.idle_permits.load(Ordering::SeqCst);
            loop {
                if cur == 0 {
                    return WorkerPermitGuard {
                        inner: Arc::clone(&self.inner),
                        acquired: 0,
                    };
                }
                let take = cur.min(target);
                match self.inner.idle_permits.compare_exchange_weak(
                    cur,
                    cur - take,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                ) {
                    Ok(_) => {
                        return WorkerPermitGuard {
                            inner: Arc::clone(&self.inner),
                            acquired: take,
                        }
                    }
                    Err(actual) => cur = actual,
                }
            }
        }

        pub(crate) fn run_wave<F>(
            &self,
            num_tasks: usize,
            max_workers: usize,
            f: F,
        ) -> Result<(), ExprError>
        where
            F: Fn(usize, &AtomicBool) -> Result<(), ExprError> + Send + Sync + 'static,
        {
            if num_tasks == 0 {
                return Ok(());
            }
            let want_extra = num_tasks
                .min(max_workers.clamp(1, self.max_workers))
                .saturating_sub(1);
            let permit = self.try_acquire_permits(want_extra);
            let extra = permit.acquired();
            if extra == 0 {
                let _wt = InWorkerTlsGuard::enter();
                let abort = AtomicBool::new(false);
                return std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    (0..num_tasks).try_for_each(|idx| match f(idx, &abort) {
                        Err(e) if !is_abort_sentinel(&e) => Err(e),
                        _ => Ok(()),
                    })
                }))
                .unwrap_or_else(|p| Err(format_panic_payload(p)));
            }
            let (f_arc, state) = (Arc::new(f), WaveState::new(extra));
            let next_idx = Arc::new(AtomicUsize::new(0));
            let snap = QueryGuardSnapshot::capture_current();
            // 先持锁入队成功再建 WaveJoinGuard，防止 queue 锁中毒时 Guard drop 等待未入队任务挂死！
            {
                let Ok(mut q) = self.inner.queue.lock() else {
                    return Err(ExprError::Value("morsel queue poisoned".into()));
                };
                for _ in 0..extra {
                    let (f_w, st_w, nx_w, snap_w) = (
                        Arc::clone(&f_arc),
                        Arc::clone(&state),
                        Arc::clone(&next_idx),
                        snap.clone(),
                    );
                    q.push_back(Box::new(move || {
                        {
                            let _wt = InWorkerTlsGuard::enter();
                            let _qh = snap_w.map(|s| s.reinstall());
                            let pan =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| loop {
                                    if st_w.abort.load(Ordering::SeqCst) {
                                        break;
                                    }
                                    let idx = nx_w.fetch_add(1, Ordering::SeqCst);
                                    if idx >= num_tasks {
                                        break;
                                    }
                                    if let Err(e) = f_w(idx, &st_w.abort) {
                                        st_w.record_real_error(e);
                                        break;
                                    }
                                }));
                            if let Err(p) = pan {
                                st_w.record_real_error(format_panic_payload(p));
                            }
                        }
                        st_w.finish_one();
                    }));
                }
            }
            let join_guard = WaveJoinGuard::new(Arc::clone(&state));
            self.inner.work_cv.notify_all();
            {
                let _wt = InWorkerTlsGuard::enter();
                let pan = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| loop {
                    if state.abort.load(Ordering::SeqCst) {
                        break;
                    }
                    let idx = next_idx.fetch_add(1, Ordering::SeqCst);
                    if idx >= num_tasks {
                        break;
                    }
                    if let Err(e) = f_arc(idx, &state.abort) {
                        state.record_real_error(e);
                        break;
                    }
                }));
                if let Err(p) = pan {
                    state.record_real_error(format_panic_payload(p));
                }
            }
            join_guard.join_and_take_err()
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_pool {
    use super::*;
    pub(crate) struct MorselPool;
    static WASM_POOL: OnceLock<MorselPool> = OnceLock::new();
    impl MorselPool {
        pub(crate) fn global() -> &'static Self {
            WASM_POOL.get_or_init(|| Self)
        }
        #[inline]
        pub(crate) fn has_idle_permits(&self) -> bool {
            false
        }
        pub(crate) fn run_wave<F>(
            &self,
            num_tasks: usize,
            _max_workers: usize,
            f: F,
        ) -> Result<(), ExprError>
        where
            F: Fn(usize, &AtomicBool) -> Result<(), ExprError> + Send + Sync + 'static,
        {
            let abort = AtomicBool::new(false);
            for idx in 0..num_tasks {
                f(idx, &abort)?;
            }
            Ok(())
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native_pool::MorselPool;
#[cfg(target_arch = "wasm32")]
pub(crate) use wasm_pool::MorselPool;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::exec::guard::{set_query_guard, QueryGuard};
    use crate::exec::physical::WallInstant;
    use std::time::Duration;

    #[test]
    fn t007_cas_saturation_nested_reentry_and_multi_query_queue() {
        {
            let _env = ScopedEnvOverride::set(Some(false), Some(3));
            assert!(!vectorized_enabled());
            assert_eq!(configured_parallel_workers(), 3);
        }
        let pool = Arc::new(MorselPool::new_with_workers(2));
        let g1 = pool.try_acquire_permits(2);
        assert_eq!(g1.acquired(), 2);
        assert_eq!(pool.try_acquire_permits(2).acquired(), 0);
        drop(g1);

        let pool_nest = Arc::new(MorselPool::new_with_workers(2));
        let p_cl = Arc::clone(&pool_nest);
        pool_nest
            .run_wave(4, 2, move |_, _| {
                assert!(in_morsel_worker());
                assert_eq!(p_cl.try_acquire_permits(2).acquired(), 0);
                p_cl.run_wave(3, 2, |_, _| Ok(()))
            })
            .unwrap();

        let handles: Vec<_> = (0..8)
            .map(|_| {
                let p = Arc::clone(&pool_nest);
                std::thread::spawn(move || {
                    let sum = Arc::new(AtomicUsize::new(0));
                    let s2 = Arc::clone(&sum);
                    p.run_wave(16, 2, move |i, _| {
                        s2.fetch_add(i + 1, Ordering::SeqCst);
                        Ok(())
                    })
                    .unwrap();
                    assert_eq!(sum.load(Ordering::SeqCst), 136);
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    }

    #[test]
    fn t007_lost_wakeup_1000_waves_abort_preserve_and_panic_tls_cleanup() {
        let pool = Arc::new(MorselPool::new_with_workers(4));
        for round in 0..1000usize {
            let hits = Arc::new(AtomicUsize::new(0));
            let h2 = Arc::clone(&hits);
            pool.run_wave(5, 4, move |_, abort| {
                worker_checkpoint(abort)?;
                h2.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
            assert_eq!(
                hits.load(Ordering::SeqCst),
                5,
                "lost wakeup at round {round}"
            );
        }

        // 首个存储静态错不得被并行退出 Worker 的 abort 哨兵覆盖
        let err = pool
            .run_wave(8, 4, |idx, abort| {
                if idx == 0 {
                    return Err(ExprError::Storage("corrupt block".into()));
                }
                for _ in 0..50 {
                    worker_checkpoint(abort)?;
                    std::thread::sleep(Duration::from_millis(1));
                }
                Ok(())
            })
            .unwrap_err();
        assert!(matches!(err, ExprError::Storage(_)), "got {err:?}");
        let _outer_guard = set_query_guard(QueryGuard {
            deadline: WallInstant::now() + Duration::from_secs(30),
            timeout_ms: 30_000,
            cancel: None,
            max_records: 5000,
            memory_lease: None,
        });
        let p_err = pool
            .run_wave(6, 4, |idx, abort| {
                worker_checkpoint(abort)?;
                if idx == 3 {
                    panic!("deliberate test panic");
                }
                std::thread::sleep(Duration::from_millis(5));
                Ok(())
            })
            .unwrap_err();
        assert!(matches!(p_err, ExprError::Value(ref m) if m.contains("panic")));
        let c_err = pool
            .run_wave(1, 4, |_, _| panic!("deliberate caller panic"))
            .unwrap_err();
        assert!(matches!(c_err, ExprError::Value(ref m) if m.contains("panic")));
        drop(_outer_guard);
        pool.run_wave(8, 4, |_, _| {
            assert!(guard::check_cancelled_or_expired().is_none());
            Ok(())
        })
        .unwrap();
    }
}
