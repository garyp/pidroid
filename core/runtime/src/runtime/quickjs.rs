//! The QuickJS side of the actor: one `AsyncRuntime` + `AsyncContext`, the loaded module
//! namespaces, host-function installation and boundary (de)serialisation of call values.
//!
//! Everything here lives on the actor thread; nothing is shared across threads.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rquickjs::allocator::{Allocator, RustAllocator};
use rquickjs::function::{Opt, Rest, This};
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::Declared;
use rquickjs::promise::MaybePromise;
use rquickjs::{
    qjs, Array, AsyncContext, AsyncRuntime, Coerced, Ctx, Exception, FromJs, Function, JobError,
    Module, Object, Persistent, Promise, TypedArray, Value,
};

use super::cpu::ThreadCpuClock;
use super::{
    HostFn, LimitStats, Message, ModuleCode, ModuleSource, RuntimeError, RuntimeLimits, Trust,
    MAX_CALL_BUFS, MAX_CALL_BYTES, MIN_BYTECODE_BYTES,
};
use crate::boundary::{BIGINT_TAG, BUF_TAG};
use crate::shims::{install_shims, HeapRoom, ResumeHook};

/// The actor's poisoned state, shared by the engine and the actor.
#[derive(Default)]
pub(super) struct Tripwire {
    poisoned: AtomicBool,
    /// Set with `poisoned` by every CPU watchdog trip: the actor reports the trip as
    /// `CpuBudgetExceeded` to the first command that observes it.
    cpu_cause: AtomicBool,
    /// Set with `poisoned` when the heap reached its cap ([`Tripwire::trip_heap`]).
    heap_cause: AtomicBool,
    /// Set when a job ended out of memory: like a CPU trip, it may belong to no command's
    /// result, so the actor reports it as `HeapExhausted` to the first command that observes it.
    oom_in_job: AtomicBool,
    /// Allocations the heap cap refused so far ([`Tripwire::heap_refused`]).
    heap_refusals: AtomicU64,
    /// Bytes in use at the latest refused allocation.
    heap_used: AtomicU64,
    /// Woken whenever `poisoned` is set, so commands whose JS was killed without settling the
    /// promise they await (an uncatchable error in a promise job) still end.
    notify: tokio::sync::Notify,
    /// The engine's context while it lives (null before and after), for [`ext_on_stack`].
    /// Read only on the actor thread, inside QuickJS calls.
    ctx: AtomicPtr<qjs::JSContext>,
    /// The installed extension (`<name>@<version>`) on the JS stack when the CPU watchdog
    /// tripped, if any.
    cpu_culprit: Mutex<Option<String>>,
    /// The installed extension on the JS stack at the latest refused allocation, if any.
    heap_culprit: Mutex<Option<String>>,
}

impl Tripwire {
    pub(super) fn is_set(&self) -> bool {
        self.poisoned.load(Ordering::Relaxed)
    }

    pub(super) fn cpu_cause(&self) -> bool {
        self.cpu_cause.load(Ordering::Relaxed)
    }

    /// Poisons the actor.
    pub(super) fn set(&self) {
        self.poisoned.store(true, Ordering::Relaxed);
        self.notify.notify_waiters();
    }

    /// Poisons the actor with a CPU cause, noting the installed extension on the JS stack.
    fn trip_cpu(&self) {
        if !self.cpu_cause.swap(true, Ordering::Relaxed) {
            if let Some(ext) = self.ext_on_stack() {
                *self.cpu_culprit.lock().unwrap_or_else(|e| e.into_inner()) = Some(ext);
            }
        }
        self.set();
    }

    /// Poisons the actor with a heap cause (the heap reached its cap).
    pub(super) fn trip_heap(&self) {
        self.heap_cause.store(true, Ordering::Relaxed);
        self.set();
    }

    pub(super) fn oom_in_job(&self) -> bool {
        self.oom_in_job.load(Ordering::Relaxed)
    }

    /// Poisons the actor because a job ran out of memory.
    fn trip_heap_in_job(&self) {
        self.oom_in_job.store(true, Ordering::Relaxed);
        self.trip_heap();
    }

    /// Called by [`CappedAllocator`] at each allocation it refuses: notes the installed
    /// extension on the JS stack, if any (the latest one wins; a refusal with no extension
    /// code running, such as [`Engine::heap_at_cap`]'s probe, changes nothing).
    fn heap_refused(&self, used: usize) {
        self.heap_used.store(used as u64, Ordering::Relaxed);
        self.heap_refusals.fetch_add(1, Ordering::Relaxed);
        if let Some(ext) = self.ext_on_stack() {
            *self.heap_culprit.lock().unwrap_or_else(|e| e.into_inner()) = Some(ext);
        }
    }

    /// Uncounts a refusal that hit no limit: a probe the collector then made room for.
    fn forgive_refusal(&self) {
        self.heap_refusals.fetch_sub(1, Ordering::Relaxed);
    }

    /// Allocations the heap cap refused so far.
    pub(super) fn heap_refusals(&self) -> u64 {
        self.heap_refusals.load(Ordering::Relaxed)
    }

    /// `Some` once the runtime hit a limit (CPU or heap), with the installed extension
    /// (`<name>@<version>`) whose code was running then, if one was.
    pub(super) fn limit_culprit(&self) -> Option<Option<String>> {
        let take = |m: &Mutex<Option<String>>| m.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if self.cpu_cause() {
            Some(take(&self.cpu_culprit))
        } else if self.heap_cause.load(Ordering::Relaxed) {
            Some(take(&self.heap_culprit))
        } else {
            None
        }
    }

    /// Which limit was hit, once one was.
    pub(super) fn limit_stats(&self) -> Option<LimitStats> {
        let cpu = self.cpu_cause();
        (cpu || self.heap_cause.load(Ordering::Relaxed)).then(|| LimitStats {
            cpu,
            heap_used: (!cpu).then(|| self.heap_used.load(Ordering::Relaxed)),
        })
    }

    /// The first frame of the JS stack, from the top, whose function was compiled from an
    /// installed extension's module (`ext:<name>@<version>/<path>`), as `<name>@<version>`.
    ///
    /// Upstream: quickjs-ng's `JS_GetScriptOrModuleName(ctx, n)` (rquickjs-sys 0.15.0
    /// `quickjs.c` L32083) is the file name of the function `n` frames down, `JS_ATOM_NULL`
    /// for a native frame or past the stack's end. Module names are the file names of their
    /// functions, and only the loader (`pidroid_core::ext::loader`) names modules `ext:…`; code
    /// compiled by `eval` or `new Function` is `<input>` and is passed over. Allocation-free
    /// for ASCII names (`JS_ToCStringLen2` returns the string's own bytes), so it is safe in
    /// the allocator's refusal path. Must run on the actor thread inside a QuickJS call.
    ///
    /// Not re-entrant: a non-ASCII name is copied with QuickJS's allocator, and a refusal
    /// there would call this again from [`Tripwire::heap_refused`]; the inner call finds
    /// nothing ([`Walking`]) instead of recursing.
    fn ext_on_stack(&self) -> Option<String> {
        let _walking = Walking::enter()?;
        let ctx = self.ctx.load(Ordering::Relaxed);
        if ctx.is_null() {
            return None;
        }
        for level in 0..MAX_STACK_WALK {
            // SAFETY: `ctx` is the live context (cleared before it is freed), and we are on its
            // thread inside a QuickJS call; each atom and C string is freed after use.
            let found = unsafe {
                let atom = qjs::JS_GetScriptOrModuleName(ctx, level);
                if atom == qjs::JS_ATOM_NULL {
                    continue;
                }
                let mut len: qjs::size_t = 0;
                let p = qjs::JS_AtomToCStringLen(ctx, &mut len, atom);
                let found = if p.is_null() {
                    None
                } else {
                    let bytes = std::slice::from_raw_parts(p.cast::<u8>(), len as usize);
                    let found = std::str::from_utf8(bytes).ok().and_then(ext_of_module);
                    qjs::JS_FreeCString(ctx, p);
                    found
                };
                qjs::JS_FreeAtom(ctx, atom);
                found
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// Completes once the actor is poisoned after this call. Check [`Tripwire::is_set`]
    /// after creating it, not before.
    pub(super) fn notified(&self) -> tokio::sync::futures::Notified<'_> {
        self.notify.notified()
    }
}

thread_local! {
    /// Set while [`Tripwire::ext_on_stack`] walks the stack on this thread.
    static WALKING: Cell<bool> = const { Cell::new(false) };
}

/// [`WALKING`] set while it lives; `None` when it already was (a re-entered walk).
struct Walking;

impl Walking {
    fn enter() -> Option<Self> {
        // Not `then_some(Self)`: a guard built and dropped on a re-entry would clear the flag.
        (!WALKING.with(|w| w.replace(true))).then(|| Self)
    }
}

impl Drop for Walking {
    fn drop(&mut self) {
        WALKING.with(|w| w.set(false));
    }
}

/// How many frames [`Tripwire::ext_on_stack`] looks down the stack.
const MAX_STACK_WALK: i32 = 256;

/// `<name>@<version>` of module `ext:<name>@<version>/<path>`.
fn ext_of_module(module: &str) -> Option<String> {
    let rest = module.strip_prefix("ext:")?;
    let (key, _) = rest.split_once('/')?;
    key.contains('@').then(|| key.to_string())
}

/// The runtime's allocator: Rust's ([`RustAllocator`]) with the heap cap enforced here instead
/// of by `JS_SetMemoryLimit`, so the point where an allocation is refused is seen and the
/// extension running then noted ([`Tripwire::heap_refused`]). QuickJS checks its own limit
/// before calling the allocator, so its limit is left unset. The codemode VM's allocator
/// (`core/codemode/src/alloc.rs`) is its twin; change both together.
struct CappedAllocator {
    cap: usize,
    used: Arc<AtomicUsize>,
    trip: Arc<Tripwire>,
    /// The heap size at which [`CappedAllocator::collect_before_cap`] next asks for a collection.
    next_collection: usize,
}

impl CappedAllocator {
    /// Has the engine collect garbage before the cap is reached. QuickJS collects cycles when an
    /// object is created with the heap past its threshold, and after each collection sets the
    /// threshold to 1.5 times what is left (quickjs-ng `js_trigger_gc`), which can be above the
    /// cap; a refused allocation does not collect. So once the heap is past three quarters of
    /// the cap, the next object created collects, and again each time the heap has since grown
    /// by half the room that was left (at least a 64th of the cap). The next such point comes
    /// down as the heap shrinks, never below the three quarters, so a heap that is large but
    /// live is not marked at every temporary buffer smaller than half the room left.
    ///
    /// The threshold is only ever set to zero ("collect now"), as the engine counts its heap
    /// differently from this allocator. A single allocation larger than the room left is still
    /// refused, garbage or not: the allocator cannot collect, as the engine may be halfway
    /// through building an object.
    fn collect_before_cap(&mut self, used: usize) {
        let high_water = self.cap / 4 * 3;
        let step = (self.cap.saturating_sub(used) / 2).max(self.cap / 64);
        self.next_collection = self.next_collection.min(high_water.max(used + step));
        let ctx = self.trip.ctx.load(Ordering::Relaxed);
        if used < self.next_collection || ctx.is_null() {
            return;
        }
        self.next_collection = used + step;
        // SAFETY: `ctx` is the live context (cleared before it is freed) and we are on its thread
        // inside a QuickJS call; the call only writes one field of the runtime.
        unsafe { qjs::JS_SetGCThreshold(qjs::JS_GetRuntime(ctx), 0) };
    }

    /// Whether `more` bytes fit under the cap (after `freed` are released); notes a refusal.
    fn admit(&mut self, more: usize, freed: usize) -> bool {
        let used = self.used.load(Ordering::Relaxed).saturating_sub(freed);
        if used.saturating_add(more) > self.cap {
            self.trip.heap_refused(self.used.load(Ordering::Relaxed));
            return false;
        }
        self.collect_before_cap(used + more);
        true
    }
}

// SAFETY: every call is passed on to `RustAllocator`, which upholds the trait's contract; this
// only refuses (null) and counts.
unsafe impl Allocator for CappedAllocator {
    fn alloc(&mut self, size: usize) -> *mut u8 {
        if !self.admit(size, 0) {
            return std::ptr::null_mut();
        }
        let p = RustAllocator.alloc(size);
        if !p.is_null() {
            // SAFETY: `p` was just allocated by `RustAllocator`.
            self.used
                .fetch_add(unsafe { RustAllocator::usable_size(p) }, Ordering::Relaxed);
        }
        p
    }

    fn calloc(&mut self, count: usize, size: usize) -> *mut u8 {
        if !self.admit(count.saturating_mul(size), 0) {
            return std::ptr::null_mut();
        }
        let p = RustAllocator.calloc(count, size);
        if !p.is_null() {
            // SAFETY: `p` was just allocated by `RustAllocator`.
            self.used
                .fetch_add(unsafe { RustAllocator::usable_size(p) }, Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&mut self, ptr: *mut u8) {
        self.used
            .fetch_sub(RustAllocator::usable_size(ptr), Ordering::Relaxed);
        RustAllocator.dealloc(ptr);
    }

    unsafe fn realloc(&mut self, ptr: *mut u8, new_size: usize) -> *mut u8 {
        let old = RustAllocator::usable_size(ptr);
        if !self.admit(new_size, old) {
            return std::ptr::null_mut();
        }
        let p = RustAllocator.realloc(ptr, new_size);
        if !p.is_null() {
            self.used.fetch_sub(old, Ordering::Relaxed);
            self.used
                .fetch_add(RustAllocator::usable_size(p), Ordering::Relaxed);
        }
        p
    }

    unsafe fn usable_size(ptr: *mut u8) -> usize {
        RustAllocator::usable_size(ptr)
    }
}

/// The actor's CPU watchdog: the current slice, measured on the actor thread's CPU clock
/// ([`ThreadCpuClock`]), so time the thread spends blocked or descheduled never counts.
///
/// A slice starts every time Rust hands control to JS, before any JS runs, so time spent
/// awaiting the host never counts. Its limit is [`RuntimeLimits::cpu_slice`], or
/// [`RuntimeLimits::trusted_load_slice`] for the slice that loads a [`Trust::Bundled`]
/// module (until the next slice start). Reset points:
/// - [`Engine::new`], before shim installation runs `globals.js`;
/// - [`Engine::load_module`] (declaration and module evaluation) and [`Engine::call`];
/// - host-promise resolution, in [`host_function`] just before the promise settles;
/// - timer firing, through the [`ResumeHook`] the timer native calls just before its promise
///   settles;
/// - `fetch_read` resolution: `fetch_read` is an ordinary host function
///   (`pidroid_core::egress::Egress::host_fns`), so the host-promise reset in [`host_function`]
///   starts the slice before each body chunk is handed to JS.
///
/// A trip sets the actor's poison flag and records a CPU cause, so the first command to
/// observe it reports [`RuntimeError::CpuBudgetExceeded`]. No JS runs past a trip:
/// - at an interrupt check, the handler raises QuickJS's uncatchable interrupt;
/// - at [`Engine::load_module`] / [`Engine::call`], the command fails before any JS runs;
/// - at a host-promise resolution, the promise rejects with an uncatchable interrupt;
/// - at a timer firing, the timer resolves as cancelled and its callback is skipped;
/// - at a host call, the call throws the uncatchable interrupt without running the host
///   function.
///
/// Every method must run on the actor thread: they all read its CPU clock. The interrupt
/// handler installed by [`Engine::new`] calls [`SliceClock::check`].
#[derive(Clone)]
pub(super) struct SliceClock(Arc<SliceState>);

struct SliceState {
    /// Thread CPU (ns) at the start of the current slice.
    start_ns: AtomicU64,
    /// The current slice's limit (ns).
    limit_ns: AtomicU64,
    slice_ns: u64,
    trusted_ns: u64,
    trip: Arc<Tripwire>,
}

fn nanos(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

impl SliceClock {
    /// Call on the actor thread: the first slice starts now.
    fn new(limits: &RuntimeLimits, trip: Arc<Tripwire>) -> Self {
        let clock = Self(Arc::new(SliceState {
            start_ns: AtomicU64::new(0),
            limit_ns: AtomicU64::new(nanos(limits.cpu_slice)),
            slice_ns: nanos(limits.cpu_slice),
            trusted_ns: nanos(limits.trusted_load_slice),
            trip,
        }));
        clock.start();
        clock
    }

    /// The thread's CPU time in ns; a clock that cannot be read trips (fails closed).
    fn now_ns(&self) -> Option<u64> {
        let now = ThreadCpuClock::now().map(nanos);
        if now.is_none() {
            self.trip();
        }
        now
    }

    fn trip(&self) {
        self.0.trip.trip_cpu();
    }

    fn is_poisoned(&self) -> bool {
        self.0.trip.is_set()
    }

    fn start_with_limit(&self, limit_ns: u64) -> bool {
        if let Some(now) = self.now_ns() {
            self.0.start_ns.store(now, Ordering::Relaxed);
        }
        self.0.limit_ns.store(limit_ns, Ordering::Relaxed);
        self.is_poisoned()
    }

    /// Starts a new slice now, limited to [`RuntimeLimits::cpu_slice`]. Returns `true` when
    /// JS must not run: the actor is poisoned.
    pub(super) fn start(&self) -> bool {
        self.start_with_limit(self.0.slice_ns)
    }

    /// Starts a new slice now, limited to [`RuntimeLimits::trusted_load_slice`] until
    /// [`SliceClock::end_trusted`] or the next slice start. Returns as [`SliceClock::start`].
    fn start_trusted(&self) -> bool {
        self.start_with_limit(self.0.trusted_ns)
    }

    /// Puts the current slice's limit back to [`RuntimeLimits::cpu_slice`].
    fn end_trusted(&self) {
        self.0.limit_ns.store(self.0.slice_ns, Ordering::Relaxed);
    }

    /// Trips (and returns `true`) when the slice's thread CPU exceeds its limit.
    fn check(&self) -> bool {
        let Some(now) = self.now_ns() else {
            return true;
        };
        let used = now.saturating_sub(self.0.start_ns.load(Ordering::Relaxed));
        let tripped = used > self.0.limit_ns.load(Ordering::Relaxed);
        if tripped {
            self.trip();
        }
        tripped
    }

    /// For a host call about to start: returns `true` when the call must be refused (the
    /// actor is poisoned).
    fn refuses_host_call(&self) -> bool {
        self.is_poisoned()
    }
}

/// How many jobs [`Engine::flush`] runs between yields to the actor's other tasks.
const FLUSH_YIELD_EVERY: u32 = 128;

/// A JS value kept alive across `with` and `async_with` scopes.
#[derive(Clone)]
struct Held<T>(Persistent<T>);

// SAFETY: a `Persistent` holds a raw runtime pointer and is therefore `!Send`. The `parallel`
// feature makes `with` and `async_with` demand `Send` closures and results, but every `Held` is
// created, moved and dropped on the single actor thread that owns the runtime; it never crosses
// threads.
unsafe impl<T> Send for Held<T> {}

/// A module namespace.
type Namespace = Held<Object<'static>>;

/// A value that may be a promise.
type Pending = Held<Value<'static>>;

pub(super) struct Engine {
    // Field order is drop order: namespaces must go before the context and runtime.
    modules: RefCell<HashMap<String, Namespace>>,
    ctx: AsyncContext,
    rt: AsyncRuntime,
    slice: SliceClock,
    heap_bytes: usize,
    trip: Arc<Tripwire>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        // The context goes with the fields below: nothing may walk its stack after this.
        self.trip.ctx.store(std::ptr::null_mut(), Ordering::Relaxed);
    }
}

impl Engine {
    /// Creates the runtime with `limits.heap_bytes` as its heap cap and an interrupt handler
    /// that stops JS once the current slice exceeds its limit (see
    /// [`SliceClock`]), poisoning `trip` itself (with a CPU cause), so a trip inside a job run
    /// by [`Engine::drive`] poisons too, and stops it as soon as JS runs again after `trip`
    /// is set. Must run on the actor thread.
    pub(super) async fn new(
        limits: RuntimeLimits,
        host: HashMap<String, HostFn>,
        modules: Arc<dyn ModuleSource>,
        trip: Arc<Tripwire>,
    ) -> Result<Self, RuntimeError> {
        let cap = limits.heap_bytes;
        let used = Arc::new(AtomicUsize::new(0));
        let in_use = used.clone();
        let room = HeapRoom(Arc::new(move || {
            (cap.saturating_sub(in_use.load(Ordering::Relaxed)), cap)
        }));
        let rt = AsyncRuntime::new_with_alloc(CappedAllocator {
            cap,
            used,
            trip: trip.clone(),
            next_collection: limits.heap_bytes / 4 * 3,
        })
        .map_err(|e| RuntimeError::Js(e.to_string()))?;
        rt.set_loader(SourceResolver(modules.clone()), SourceLoader(modules))
            .await;
        let slice = SliceClock::new(&limits, trip.clone());
        let watchdog = slice.clone();
        let tripwire = trip.clone();
        rt.set_interrupt_handler(Some(Box::new(move || {
            if tripwire.is_set() {
                return true;
            }
            // Only the watchdog raises the (uncatchable) interrupt, so tripping it always
            // leaves JS state killed midway. `check` poisons the actor itself.
            watchdog.check()
        })))
        .await;
        let ctx = AsyncContext::full(&rt)
            .await
            .map_err(|e| RuntimeError::Js(e.to_string()))?;
        let ctx_slot = trip.clone();
        ctx.with(move |ctx| ctx_slot.ctx.store(ctx.as_raw().as_ptr(), Ordering::Relaxed))
            .await;
        let host_slice = slice.clone();
        let resume_slice = slice.clone();
        let resume = ResumeHook(Arc::new(move || !resume_slice.start()));
        if slice.start() {
            return Err(RuntimeError::CpuBudgetExceeded);
        }
        let init_trip = trip.clone();
        ctx.async_with(async move |ctx| -> Result<(), RuntimeError> {
            let res: rquickjs::Result<()> = async {
                if ctx.store_userdata(resume).is_err() || ctx.store_userdata(room).is_err() {
                    return Err(Exception::throw_internal(
                        &ctx,
                        "runtime hooks already in use",
                    ));
                }
                install_host(&ctx, host, host_slice)?;
                install_shims(&ctx).await
            }
            .await;
            res.map_err(|e| js_error(&ctx, e, &init_trip))
        })
        .await
        .map_err(|e| RuntimeError::Js(format!("runtime setup: {e}")))??;
        let engine = Self {
            modules: RefCell::new(HashMap::new()),
            ctx,
            rt,
            slice,
            heap_bytes: limits.heap_bytes,
            trip,
        };
        engine.flush().await?;
        Ok(engine)
    }

    /// Runs the JS jobs left queued after a command, within the command's own slice (native
    /// futures are left to the drive future), then wakes the [`Engine::drive`] future.
    ///
    /// `WithFuture` stops running jobs once a command's own future is ready, so a call that
    /// returns synchronously would otherwise leave its microtasks queued until the next wake.
    /// The wake matters too: rquickjs's scheduler keeps only the waker of whoever polled it
    /// last, which after a command is that command's finished task. Spawning an empty future
    /// wakes the drive future, which polls the scheduler and registers itself again, so timers
    /// and host futures keep progressing between commands (their own jobs are run by whichever
    /// future polls the scheduler, right after they settle).
    ///
    /// A job that throws is handled as [`job_failed`] says; the error it returns ends the
    /// flush. Does nothing once the runtime is poisoned. Yields to the other actor tasks every
    /// [`FLUSH_YIELD_EVERY`] jobs, so an endless chain of jobs that each settle at once (a JS
    /// loop over an instant host call) cannot starve them.
    pub(super) async fn flush(&self) -> Result<(), RuntimeError> {
        // Poisoned: running jobs is pointless, and nothing needs the drive future re-woken.
        if self.trip.is_set() {
            return Ok(());
        }
        // No slice reset: the flush continues the command's own turn of JS (no host wait in
        // between), so its jobs share the slice the command started.
        let mut ran = 0u32;
        loop {
            let trip = self.trip.clone();
            // One job at a time, so the flush can yield between them.
            let step = self.ctx.with(move |ctx| run_job(&ctx, &trip)).await?;
            if !step {
                break;
            }
            ran = ran.wrapping_add(1);
            if ran.is_multiple_of(FLUSH_YIELD_EVERY) {
                tokio::task::yield_now().await;
            }
        }
        self.ctx.with(|ctx| ctx.spawn(async {})).await;
        Ok(())
    }

    /// [`job_failed`] for the error [`AsyncContext::async_with`] and [`AsyncRuntime::drive`]
    /// report for a job that threw.
    async fn job_error(&self, error: JobError) -> Result<(), RuntimeError> {
        let trip = self.trip.clone();
        self.ctx
            .with(move |ctx| {
                match error.into_value(&ctx) {
                    Ok(exception) => {
                        let _ = ctx.throw(exception);
                        job_failed(&ctx, &trip)
                    }
                    // Evicted from rquickjs's bounded queue before it was read: what killed the
                    // job is unknown, so the engine cannot be trusted to settle its promises.
                    Err(e) => {
                        log::error!(target: "pidroid::js", "lost the error of a failed job: {e}");
                        trip.set();
                        Err(RuntimeError::Poisoned)
                    }
                }
            })
            .await
    }

    /// Awaits `pending` (a promise, or any other value) and converts what it settles to with
    /// `then`, running jobs and spawned futures meanwhile.
    ///
    /// rquickjs cancels an [`AsyncContext::async_with`] closure when any job throws, whichever
    /// command's chain the job belongs to. The JS carries on: the promise is held outside the
    /// closure and awaited again, so only an error [`job_failed`] reports ends the command.
    async fn settled<T: Send + 'static>(
        &self,
        pending: Pending,
        then: impl for<'js> FnOnce(&Ctx<'js>, Value<'js>) -> rquickjs::Result<T> + Copy + Send,
    ) -> Result<T, RuntimeError> {
        loop {
            let pending = pending.clone();
            let trip = self.trip.clone();
            let res = self
                .ctx
                .async_with(async move |ctx| -> Result<T, RuntimeError> {
                    // Capture the whole `Send` wrapper, not just its `!Send` field.
                    let pending = pending;
                    let res: rquickjs::Result<T> = async {
                        let value = pending.0.restore(&ctx)?;
                        let value: Value = MaybePromise::from_value(value).into_future().await?;
                        then(&ctx, value)
                    }
                    .await;
                    res.map_err(|e| js_error(&ctx, e, &trip))
                })
                .await;
            match res {
                Ok(res) => return res,
                Err(error) => self.job_error(error).await?,
            }
        }
    }

    /// Flushes jobs after a command (see [`Engine::flush`]). A limit hit by the flush replaces
    /// the command's result unless that result is itself a limit error.
    pub(super) async fn settle<T>(&self, res: Result<T, RuntimeError>) -> Result<T, RuntimeError> {
        let flushed = self.flush().await;
        match flushed {
            Err(e)
                if !matches!(
                    res,
                    Err(RuntimeError::CpuBudgetExceeded | RuntimeError::HeapExhausted)
                ) =>
            {
                Err(e)
            }
            _ => res,
        }
    }

    /// Whether the heap is at or near the cap: QuickJS cannot allocate another 1/16 of it,
    /// even after collecting garbage. An allocation can be refused where no error reaches a
    /// command result (a rejection nobody awaits, a refusal the engine handles itself), so the
    /// actor checks this around every command. The check is a single probe allocation through
    /// QuickJS's accounting (O(1); `memory_usage()` walks the whole heap), and only a refused
    /// probe runs the collector.
    pub(super) async fn heap_at_cap(&self) -> bool {
        let probe = (self.heap_bytes / 16).max(1);
        let trip = self.trip.clone();
        self.ctx
            .with(move |ctx| {
                // SAFETY: we hold the runtime lock inside `with`; each probe is freed at once
                // and never touched.
                unsafe {
                    let rt = qjs::JS_GetRuntime(ctx.as_raw().as_ptr());
                    let fits = || {
                        let ptr = qjs::js_malloc_rt(rt, probe as _);
                        if ptr.is_null() {
                            return false;
                        }
                        qjs::js_free_rt(rt, ptr);
                        true
                    };
                    if fits() {
                        return false;
                    }
                    qjs::JS_RunGC(rt);
                    let at_cap = !fits();
                    if !at_cap {
                        trip.forgive_refusal();
                    }
                    at_cap
                }
            })
            .await
    }

    /// Future that drives spawned JS futures (host promises, timers) between calls, until the
    /// runtime is dropped. A job that throws here is handled as [`job_failed`] says: a limit
    /// it reports poisons the actor, which ends the commands waiting on the engine.
    pub(super) fn drive(self: &Rc<Self>) -> impl Future<Output = ()> + 'static {
        // Weak: the engine's owner decides when it goes away.
        let engine = Rc::downgrade(self);
        let mut drive = Box::pin(self.rt.drive());
        async move {
            // `drive` resolves at each failed job, and continues with the rest when polled again.
            while let Err(error) = drive.as_mut().await {
                let Some(engine) = engine.upgrade() else {
                    return;
                };
                // The error poisons the actor where it has to; there is no command to tell.
                let _ = engine.job_error(error).await;
                drop(engine);
                tokio::task::yield_now().await;
            }
        }
    }

    pub(super) async fn load_module(
        &self,
        name: String,
        code: ModuleCode,
        trust: Trust,
    ) -> Result<(), RuntimeError> {
        if let ModuleCode::Bytecode(bytes) = &code {
            check_bytecode_header(bytes).map_err(RuntimeError::Js)?;
        }
        let refused = match trust {
            Trust::Bundled => self.slice.start_trusted(),
            Trust::Untrusted => self.slice.start(),
        };
        if refused {
            return Err(RuntimeError::CpuBudgetExceeded);
        }
        let key = name.clone();
        let trip = self.trip.clone();
        let evaluated = self
            .ctx
            .with(move |ctx| -> Result<(Namespace, Pending), RuntimeError> {
                let res: rquickjs::Result<(Namespace, Pending)> = (|| {
                    let declared = match code {
                        ModuleCode::Source(source) => Module::declare(ctx.clone(), name, source)?,
                        ModuleCode::Bytecode(bytes) => load_bytecode_as(&ctx, &name, bytes)?,
                    };
                    let (module, done) = declared.eval()?;
                    Ok((
                        Held(Persistent::save(&ctx, module.namespace()?)),
                        Held(Persistent::save(&ctx, done.into_value())),
                    ))
                })();
                res.map_err(|e| js_error(&ctx, e, &trip))
            })
            .await;
        let ns = match evaluated {
            Ok((ns, done)) => self.settled(done, |_, _| Ok(())).await.map(|()| ns),
            Err(e) => Err(e),
        };
        if trust == Trust::Bundled {
            self.slice.end_trusted();
        }
        self.modules.borrow_mut().insert(key, ns?);
        Ok(())
    }

    pub(super) async fn call(
        &self,
        module: &str,
        export: &str,
        args: Message,
    ) -> Result<Message, RuntimeError> {
        let ns = self
            .modules
            .borrow()
            .get(module)
            .cloned()
            .ok_or_else(|| RuntimeError::Js(format!("module not loaded: {module}")))?;
        let export = export.to_string();
        if self.slice.start() {
            return Err(RuntimeError::CpuBudgetExceeded);
        }
        let trip = self.trip.clone();
        let returned = self
            .ctx
            .with(move |ctx| -> Result<Pending, RuntimeError> {
                // Capture the whole `Send` wrapper, not just its `!Send` field.
                let ns = ns;
                let res: rquickjs::Result<Pending> = (|| {
                    let ns = ns.0.restore(&ctx)?;
                    let f: Function = ns.get(export.as_str())?;
                    let args = decode_json(&ctx, &args.json, args.bufs)?;
                    let args = args.into_array().ok_or_else(|| {
                        Exception::throw_type(&ctx, "call arguments must be a JSON array")
                    })?;
                    let args: Vec<Value> = args.iter().collect::<rquickjs::Result<_>>()?;
                    let ret: Value = f.call((Rest(args),))?;
                    Ok(Held(Persistent::save(&ctx, ret)))
                })();
                res.map_err(|e| js_error(&ctx, e, &trip))
            })
            .await?;
        self.settled(returned, |ctx, value| encode_json(ctx, value))
            .await
    }

    /// Drops module namespaces while holding the runtime lock, before the runtime goes away.
    pub(super) async fn shutdown(&self) {
        self.trip.ctx.store(std::ptr::null_mut(), Ordering::Relaxed);
        let modules = std::mem::take(&mut *self.modules.borrow_mut());
        let modules: Vec<Namespace> = modules.into_values().collect();
        self.ctx.with(move |_ctx| drop(modules)).await;
    }
}

/// The version byte of the bytecode this build writes and reads (QuickJS's `BC_VERSION`), which
/// is the first byte of every module's bytecode. Taken from the compiler itself rather than
/// copied, so it cannot drift from the pinned QuickJS. A probe compile that fails is a hard
/// failure (a panic: an engine that cannot compile an empty module is broken, and a version of 0
/// would only turn that into a confusing refusal of every bytecode later).
fn bytecode_version() -> u8 {
    static VERSION: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *VERSION.get_or_init(|| {
        compile_one("v", "export {};", &[])
            .unwrap_or_else(|e| panic!("QuickJS cannot compile its probe module: {e}"))
            .first()
            .copied()
            .expect("the probe module's bytecode is empty")
    })
}

/// The bytecode check. QuickJS does not verify bytecode, so bytes crafted to be read as bytecode
/// could corrupt memory; nothing here can make that safe. The runtime child that reads them is an
/// isolated process of its own (the core is not in it), and the bytes come from the core, which
/// had them from this crate's own compiler ([`compile_modules`]). This only refuses the bytes
/// that cannot be this build's: shorter than [`MIN_BYTECODE_BYTES`], or with another version
/// byte (an older cache, or bytes from another QuickJS). A refusal's text becomes the load's
/// error.
pub fn check_bytecode_header(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < MIN_BYTECODE_BYTES {
        return Err(format!(
            "not QuickJS bytecode: {} bytes, fewer than the {MIN_BYTECODE_BYTES} of the smallest module",
            bytes.len()
        ));
    }
    let want = bytecode_version();
    if bytes[0] != want {
        return Err(format!(
            "not this build's QuickJS bytecode: version byte {}, not {want}",
            bytes[0]
        ));
    }
    Ok(())
}

/// Reads module bytecode that passed [`check_bytecode_header`] and checks it was compiled as
/// `name`: QuickJS registers a module under the name compiled into its bytecode, so loading it
/// under another name would not rename it, and an import of that other name would not find it.
/// `bytes` are `'static` because QuickJS keeps pointing into them (strings are not copied).
///
/// After a refusal the runtime is clean: `JS_ReadObject` does not register the module it reads
/// (only linking and evaluating does), so the module is dropped with the error and nothing of it,
/// under either name, stays in the context (`failed_name_check_leaves_no_stray_module`). The
/// imports QuickJS read on the way (served by the [`ModuleSource`]) may have been loaded; that
/// is the same as after any failed import. The runtime stays usable.
fn load_bytecode_as<'js>(
    ctx: &Ctx<'js>,
    name: &str,
    bytes: &'static [u8],
) -> rquickjs::Result<Module<'js, Declared>> {
    // SAFETY: the bytes passed `check_bytecode_header`; QuickJS does not verify them further (see
    // there for who may supply them), and they outlive the runtime, being `'static`.
    let module = unsafe { Module::load(ctx.clone(), bytes)? };
    let compiled: String = module.name()?;
    if compiled != name {
        return Err(Exception::throw_message(
            ctx,
            &format!("bytecode compiled as module {compiled:?} cannot load as {name:?}: it loads only under the name it was compiled with"),
        ));
    }
    Ok(module)
}

/// Compiles module `name` from `source` to QuickJS bytecode, in a runtime of its own whose loader
/// declares `chunks` (name, source) for the imports QuickJS resolves while compiling (quickjs-ng
/// `__JS_EvalInternal` calls `js_resolve_module` also for `JS_EVAL_FLAG_COMPILE_ONLY`): upstream's
/// `BuiltinResolver` (relative names against the importer's directory) and `BuiltinLoader`
/// (rquickjs 0.15.0 `src/loader/builtin_{resolver,loader}.rs`). Only the module's own function is
/// written; its imports stay names, resolved again at load.
///
/// Written little-endian, as every target ABI is. `strip_source` keeps the functions' source text
/// out of the bytecode (`Function.prototype.toString` cannot return it); debug info (file
/// names, line numbers) is kept for readable stack traces and for `import()`, which resolves
/// against the name of the function that runs it. `strip_source` only differs from `strip_debug`
/// because the latter is false: stripping debug info would drop the source text as well.
fn compile_one(name: &str, source: &str, chunks: &[(&str, &str)]) -> Result<Vec<u8>, String> {
    use rquickjs::loader::{BuiltinLoader, BuiltinResolver};
    use rquickjs::{Context, Runtime, WriteOptions, WriteOptionsEndianness};

    let rt = Runtime::new().map_err(|e| format!("QuickJS runtime: {e}"))?;
    let mut resolver = BuiltinResolver::default();
    let mut loader = BuiltinLoader::default();
    for (n, s) in chunks {
        resolver.add_module(*n);
        loader.add_module(*n, *s);
    }
    rt.set_loader(resolver, loader);
    let ctx = Context::full(&rt).map_err(|e| format!("QuickJS context: {e}"))?;
    ctx.with(|ctx| {
        let module = Module::declare(ctx.clone(), name, source).map_err(|e| {
            let detail = ctx.catch();
            format!("compiling {name}: {e}: {detail:?}")
        })?;
        module
            .write(WriteOptions {
                endianness: WriteOptionsEndianness::Little,
                strip_source: true,
                strip_debug: false,
                ..Default::default()
            })
            .map_err(|e| format!("write {name} bytecode: {e}"))
    })
}

/// Compiles the agent bundle: the entry as `agent` (first in the result) and each of `modules`
/// (name, source) under its own name, as [`compile_one`] does, every module in a runtime of its
/// own. Blocking and CPU-heavy (about seconds for the base); run it off an async thread.
pub fn compile_modules(
    entry: &str,
    modules: &[(String, String)],
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let chunks: Vec<(&str, &str)> = modules
        .iter()
        .map(|(n, s)| (n.as_str(), s.as_str()))
        .collect();
    let mut out = Vec::with_capacity(modules.len() + 1);
    out.push((
        super::AGENT_MODULE.to_string(),
        compile_one(super::AGENT_MODULE, entry, &chunks)?,
    ));
    for (name, source) in modules {
        out.push((name.clone(), compile_one(name, source, &chunks)?));
    }
    Ok(out)
}

/// Runs a [`ModuleSource`] call for QuickJS's module hooks: import attributes are refused, a
/// refusal throws its text as an `Error`, and a panic throws "module source failed" (the hooks
/// are called from C, so a panic must not unwind out of them).
fn source_call<'js, S, T>(
    ctx: &Ctx<'js>,
    attributes: Option<ImportAttributes<'js>>,
    f: impl FnOnce() -> Result<S, String>,
    then: impl FnOnce(S) -> rquickjs::Result<T>,
) -> rquickjs::Result<T> {
    if attributes.is_some() {
        return Err(Exception::throw_message(
            ctx,
            "import attributes are not supported",
        ));
    }
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(Ok(out)) => then(out),
        Ok(Err(msg)) => Err(Exception::throw_message(ctx, &msg)),
        Err(_) => Err(Exception::throw_message(ctx, "module source failed")),
    }
}

/// QuickJS's module-name hook over a [`ModuleSource`]. QuickJS calls it for every import, before
/// it looks the resolved name up among the loaded modules (quickjs-ng
/// `js_host_resolve_imported_module`).
struct SourceResolver(Arc<dyn ModuleSource>);

impl Resolver for SourceResolver {
    fn resolve<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        base: &str,
        name: &str,
        attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        source_call(ctx, attributes, || self.0.resolve(base, name), Ok)
    }
}

/// QuickJS's module loader over a [`ModuleSource`], called only for resolved names not loaded
/// yet: it declares the source under that name, or reads bytecode that passes
/// [`check_bytecode_header`] and was compiled under that name (as upstream's `loader::Bundle` reads embedded bytecode, rquickjs 0.15.0
/// `src/loader/bundle.rs`); QuickJS links and evaluates it.
struct SourceLoader(Arc<dyn ModuleSource>);

impl Loader for SourceLoader {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<Module<'js, Declared>> {
        source_call(
            ctx,
            attributes,
            || self.0.load(name),
            |code| match code {
                ModuleCode::Source(source) => Module::declare(ctx.clone(), name, source),
                ModuleCode::Bytecode(bytes) => {
                    check_bytecode_header(bytes).map_err(|m| Exception::throw_message(ctx, &m))?;
                    load_bytecode_as(ctx, name, bytes)
                }
            },
        )
    }
}

/// Installs `globalThis.__host` with one
/// `(json: string, bufs?: Uint8Array[]) => Promise<[string, Uint8Array[]]>` per host function.
/// The table has no prototype: a lookup of a missing name is `undefined`, never something
/// (such as a getter) planted on `Object.prototype` that would run with the table as `this`.
fn install_host<'js>(
    ctx: &Ctx<'js>,
    host: HashMap<String, HostFn>,
    slice: SliceClock,
) -> rquickjs::Result<()> {
    let obj = Object::new(ctx.clone())?;
    obj.set_prototype(None)?;
    for (name, f) in host {
        obj.set(name, host_function(ctx, f, slice.clone())?)?;
    }
    ctx.globals().set("__host", obj)
}

fn host_function<'js>(
    ctx: &Ctx<'js>,
    f: HostFn,
    slice: SliceClock,
) -> rquickjs::Result<Function<'js>> {
    Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>,
              json: String,
              bufs: Opt<Array<'js>>|
              -> rquickjs::Result<Promise<'js>> {
            // Nothing runs on the host's side once the runtime is poisoned.
            if slice.refuses_host_call() {
                return Err(interrupted(&ctx));
            }
            let bufs = match bufs.0.map(|list| copy_bufs(&ctx, &list)) {
                Some(Ok(bufs)) => bufs,
                None => Vec::new(),
                // Reading the list can run JS (getters), which the watchdog may have stopped.
                Some(Err(_)) if slice.refuses_host_call() => return Err(interrupted(&ctx)),
                // Refused before the host function runs; like its own errors, a rejection.
                Some(Err(e)) => return rejected(&ctx, e),
            };
            let fut = f(Message { json, bufs });
            let slice = slice.clone();
            let rctx = ctx.clone();
            Promise::wrap_future(&ctx, async move {
                let res = fut.await;
                // Resolving the promise hands control back to JS: a new slice starts. Past a
                // trip, the awaiting JS gets the uncatchable interrupt instead of the result.
                if slice.start() {
                    return Err(interrupted(&rctx));
                }
                let reply = res.map_err(|msg| Exception::throw_message(&rctx, &msg))?;
                reply_value(&rctx, reply)
            })
        },
    )
}

/// A promise rejected with the exception `e` threw (or `e`'s message, for any other error).
fn rejected<'js>(ctx: &Ctx<'js>, e: rquickjs::Error) -> rquickjs::Result<Promise<'js>> {
    let reason = if e.is_exception() {
        ctx.catch()
    } else {
        Exception::from_message(ctx.clone(), &e.to_string())?.into_value()
    };
    let (promise, _resolve, reject) = ctx.promise()?;
    reject.call::<_, ()>((reason,))?;
    Ok(promise)
}

fn limit_exceeded(ctx: &Ctx<'_>, bytes: usize) -> rquickjs::Error {
    Exception::throw_message(
        ctx,
        &format!(
            "LimitExceeded: {bytes} bytes of buffers; one message carries at most {MAX_CALL_BYTES}"
        ),
    )
}

/// Copies the bytes of each `Uint8Array` in `list` (any other element is a `TypeError`). More
/// than [`MAX_CALL_BUFS`] buffers, or over [`MAX_CALL_BYTES`] in total, throws `LimitExceeded`
/// before copying (the rest).
fn copy_bufs<'js>(ctx: &Ctx<'js>, list: &Array<'js>) -> rquickjs::Result<Vec<Vec<u8>>> {
    // Not `Array::len`: JS sets `length` (up to 2^32 - 1), and that asserts an int. Nothing is
    // allocated from it.
    let count: f64 = list.as_object().get("length")?;
    if !(0.0..=MAX_CALL_BUFS as f64).contains(&count) {
        return Err(Exception::throw_message(
            ctx,
            &format!(
                "LimitExceeded: {count} buffers; one host call carries at most {MAX_CALL_BUFS}"
            ),
        ));
    }
    let mut out = Vec::new();
    let mut total = 0usize;
    for i in 0..count as usize {
        let v: Value = list.get(i)?;
        let arr = v
            .as_object()
            .and_then(|o| TypedArray::<u8>::from_object(o.clone()).ok())
            .ok_or_else(|| Exception::throw_type(ctx, "host call buffers must be Uint8Arrays"))?;
        // SAFETY: the slice is copied before any JS runs again.
        let bytes = unsafe { arr.as_bytes() }
            .ok_or_else(|| Exception::throw_type(ctx, "host call buffer is detached"))?;
        total = total.saturating_add(bytes.len());
        if total > MAX_CALL_BYTES {
            return Err(limit_exceeded(ctx, total));
        }
        out.push(bytes.to_vec());
    }
    Ok(out)
}

/// `[json, Uint8Array[]]` for a host reply. Each buffer is copied once into memory QuickJS
/// allocates, so it counts against the heap cap (`TypedArray::new` would adopt the `Vec`
/// outside it). Over [`MAX_CALL_BYTES`], throws `LimitExceeded`.
fn reply_value<'js>(ctx: &Ctx<'js>, reply: Message) -> rquickjs::Result<Value<'js>> {
    let total = reply.buf_bytes();
    if total > MAX_CALL_BYTES {
        return Err(limit_exceeded(ctx, total));
    }
    let bufs = Array::new(ctx.clone())?;
    for (i, b) in reply.bufs.into_iter().enumerate() {
        bufs.set(i, TypedArray::<u8>::new_copy(ctx.clone(), b)?)?;
    }
    let out = Array::new(ctx.clone())?;
    out.set(0, reply.json)?;
    out.set(1, bufs)?;
    Ok(out.into_value())
}

/// `JSON.parse` with a reviver that turns `$buf` / `$bigint` tags into `Uint8Array` (a copy of
/// `bufs[i]`, each index taken at most once) / `bigint`.
fn decode_json<'js>(
    ctx: &Ctx<'js>,
    text: &str,
    bufs: Vec<Vec<u8>>,
) -> rquickjs::Result<Value<'js>> {
    let slots = Mutex::new(bufs.into_iter().map(Some).collect::<Vec<_>>());
    let reviver = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, _key: Value<'js>, v: Value<'js>| revive(&ctx, v, &slots),
    )?;
    let parse: Function = ctx.globals().get::<_, Object>("JSON")?.get("parse")?;
    parse.call((text, reviver))
}

fn revive<'js>(
    ctx: &Ctx<'js>,
    v: Value<'js>,
    slots: &Mutex<Vec<Option<Vec<u8>>>>,
) -> rquickjs::Result<Value<'js>> {
    let Some(obj) = v.as_object().filter(|_| !v.is_array()) else {
        return Ok(v);
    };
    let keys: Vec<String> = obj.keys().collect::<rquickjs::Result<_>>()?;
    let [key] = keys.as_slice() else {
        return Ok(v);
    };
    let inner: Value = obj.get(key.as_str())?;
    match key.as_str() {
        BUF_TAG => {
            let index = inner
                .as_number()
                .filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n < usize::MAX as f64)
                .map(|n| n as usize);
            let bytes = index.and_then(|i| {
                let mut slots = slots.lock().unwrap_or_else(|e| e.into_inner());
                slots.get_mut(i)?.take()
            });
            match bytes {
                Some(b) => Ok(TypedArray::<u8>::new_copy(ctx.clone(), b)?.into_value()),
                None => Ok(v),
            }
        }
        BIGINT_TAG if inner.is_string() => {
            ctx.globals().get::<_, Function>("BigInt")?.call((inner,))
        }
        _ => Ok(v),
    }
}

/// `JSON.stringify` with a replacer that turns `bigint` into a tag and each `Uint8Array` /
/// `ArrayBuffer` into a `$buf` tag whose bytes it attaches. A top-level `undefined` encodes as
/// `null`.
fn encode_json<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> rquickjs::Result<Message> {
    let bufs = Arc::new(Mutex::new(Attached::default()));
    let attached = bufs.clone();
    let replacer = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>,
              holder: This<Value<'js>>,
              key: String,
              v: Value<'js>|
              -> rquickjs::Result<Value<'js>> {
            // Like boundary.ts: inspect the raw value, before any toJSON conversion.
            let raw: Value = match holder.0.as_object() {
                Some(h) => h.get(key.as_str())?,
                None => v.clone(),
            };
            replace(&ctx, raw, v, &attached)
        },
    )?;
    let json = match ctx.json_stringify_replacer(value, replacer)? {
        Some(s) => s.to_string()?,
        None => "null".to_string(),
    };
    let bufs = std::mem::take(&mut bufs.lock().unwrap_or_else(|e| e.into_inner()).bufs);
    Ok(Message { json, bufs })
}

/// The buffers [`encode_json`] has attached, and their total size.
#[derive(Default)]
struct Attached {
    bufs: Vec<Vec<u8>>,
    bytes: usize,
}

/// Each reference to a buffer is attached (copied) on its own, so the running total of
/// `attached` is checked before every copy: over [`MAX_CALL_BYTES`] throws `LimitExceeded`.
fn replace<'js>(
    ctx: &Ctx<'js>,
    raw: Value<'js>,
    v: Value<'js>,
    attached: &Mutex<Attached>,
) -> rquickjs::Result<Value<'js>> {
    if raw.type_of() == rquickjs::Type::BigInt {
        let text = Coerced::<String>::from_js(ctx, raw)?.0;
        let o = Object::new(ctx.clone())?;
        o.set(BIGINT_TAG, text)?;
        return Ok(o.into_value());
    }
    let Some(obj) = raw.as_object() else {
        return Ok(v);
    };
    let mut attached = attached.lock().unwrap_or_else(|e| e.into_inner());
    let mut attach = |bytes: &[u8]| -> rquickjs::Result<usize> {
        let total = attached.bytes.saturating_add(bytes.len());
        if total > MAX_CALL_BYTES {
            return Err(limit_exceeded(ctx, total));
        }
        attached.bytes = total;
        attached.bufs.push(bytes.to_vec());
        Ok(attached.bufs.len() - 1)
    };
    // SAFETY (both arms): the slice is copied before any JS runs again.
    let index = if let Ok(arr) = TypedArray::<u8>::from_object(obj.clone()) {
        attach(unsafe { arr.as_bytes() }.unwrap_or_default())?
    // `ArrayBuffer::from_object` on anything else leaves QuickJS's "ArrayBuffer object expected"
    // TypeError pending (it calls `JS_GetArrayBuffer`), which the next caught error would then
    // report instead of its own: check the class first.
    // SAFETY: `obj` is a live value of this context; this only reads its class.
    } else if let Some(buf) = unsafe { qjs::JS_IsArrayBuffer(obj.as_raw()) }
        .then(|| rquickjs::ArrayBuffer::from_object(obj.clone()))
        .flatten()
    {
        attach(unsafe { buf.as_bytes() }.unwrap_or_default())?
    } else {
        return Ok(v);
    };
    drop(attached);
    let o = Object::new(ctx.clone())?;
    o.set(BUF_TAG, index)?;
    Ok(o.into_value())
}

/// Throws QuickJS's `InternalError: interrupted`, marked uncatchable as the interrupt handler's
/// own is: `try`/`catch` and `finally` in the JS it unwinds through do not run, and the
/// command reports it as [`RuntimeError::CpuBudgetExceeded`].
fn interrupted(ctx: &Ctx<'_>) -> rquickjs::Error {
    let _ = Exception::throw_internal(ctx, "interrupted");
    let exc = ctx.catch();
    // SAFETY: `exc` is a live value of this context; this only sets a flag on the object.
    unsafe { qjs::JS_SetUncatchableError(ctx.as_raw().as_ptr(), exc.as_raw()) };
    ctx.throw(exc)
}

/// The message of QuickJS's `InternalError` for an allocation over the memory limit (the
/// regular-expression engine's own refusal continues it: `out of memory in regexp execution`).
const OUT_OF_MEMORY: &str = "out of memory";

/// Runs one queued job; `false` when the queue is empty. A job that threw is handled as
/// [`job_failed`] says.
fn run_job(ctx: &Ctx<'_>, trip: &Tripwire) -> Result<bool, RuntimeError> {
    let mut job_ctx = std::mem::MaybeUninit::<*mut qjs::JSContext>::uninit();
    // SAFETY: `ctx` is live and its runtime locked; `job_ctx` is only an out-parameter.
    let ran = unsafe {
        let rt = qjs::JS_GetRuntime(ctx.as_raw().as_ptr());
        qjs::JS_ExecutePendingJob(rt, job_ctx.as_mut_ptr())
    };
    match ran {
        0 => Ok(false),
        1 => Ok(true),
        // The engine has one context, so the job's exception is pending on `ctx`.
        _ => job_failed(ctx, trip).map(|()| true),
    }
}

/// Decides what the exception pending on `ctx`, thrown out of a job, means for the engine.
///
/// A promise reaction turns a catchable error into a rejection, so a job throws one only from a
/// callback with no promise (a `FinalizationRegistry` cleanup): it is logged, and nothing else
/// is affected. Anything [`js_error`] does not class as `Js` ends the engine.
fn job_failed(ctx: &Ctx<'_>, trip: &Tripwire) -> Result<(), RuntimeError> {
    match js_error(ctx, rquickjs::Error::Exception, trip) {
        e @ (RuntimeError::CpuBudgetExceeded | RuntimeError::Poisoned) => Err(e),
        RuntimeError::HeapExhausted => {
            trip.trip_heap_in_job();
            Err(RuntimeError::HeapExhausted)
        }
        e => {
            log::error!(target: "pidroid::js", "uncaught in job: {e}");
            Ok(())
        }
    }
}

/// Converts an rquickjs error into a [`RuntimeError`], taking the pending exception if any.
///
/// A CPU limit is classified by state: a CPU trip of `trip` is `CpuBudgetExceeded`. Only an
/// interrupt raised for a set `trip` is uncatchable and reads `interrupted`, so an uncatchable
/// exception of a runtime poisoned otherwise (shut down) is `Poisoned`. An out-of-memory
/// `InternalError` object is `HeapExhausted`; JS could construct a lookalike, but that only
/// poisons its own runtime, as exhausting the heap itself would. So is a `null` exception once
/// the heap cap has refused an allocation: QuickJS throws `null` when it cannot allocate its
/// "out of memory" error (`throw null` after a refusal poisons only its own runtime too).
/// Any other uncatchable exception (an engine `InternalError`, such as a string too long)
/// poisons the runtime too: it skipped the `catch` and `finally` blocks of the JS it left, so
/// that JS's state cannot be trusted. Everything else is `Js`, with the exception's text.
fn js_error(ctx: &Ctx<'_>, e: rquickjs::Error, trip: &Tripwire) -> RuntimeError {
    if matches!(e, rquickjs::Error::Allocation) {
        return RuntimeError::HeapExhausted;
    }
    if !e.is_exception() {
        return RuntimeError::Js(e.to_string());
    }
    let exc = ctx.catch();
    let uncatchable = exc.is_uncatchable_error();
    // Poisoned by something else than the watchdog (`RuntimeHandle::shutdown`, a heap trip):
    // the interrupt that stopped this JS is no CPU limit.
    if uncatchable && trip.is_set() && !trip.cpu_cause() {
        return RuntimeError::Poisoned;
    }
    if trip.cpu_cause() {
        return RuntimeError::CpuBudgetExceeded;
    }
    let oom = exc
        .as_object()
        .and_then(|o| Exception::from_object(o.clone()))
        .is_some_and(|x| {
            x.get::<_, String>("name")
                .is_ok_and(|n| n == "InternalError")
                && x.message().is_some_and(|m| m.starts_with(OUT_OF_MEMORY))
        });
    if oom || (exc.is_null() && trip.heap_refusals() > 0) {
        return RuntimeError::HeapExhausted;
    }
    let text = match Coerced::<String>::from_js(ctx, exc) {
        Ok(s) => s.0,
        Err(_) => "<unprintable exception>".to_string(),
    };
    if uncatchable {
        log::error!(target: "pidroid::js", "uncatchable error: {text}");
        trip.set();
        return RuntimeError::Poisoned;
    }
    RuntimeError::Js(text)
}

#[cfg(test)]
mod walk_tests {
    use super::*;

    /// A walk re-entered on its thread (an allocation refused while the first one copies a
    /// name) returns `None` at once, touching no context; the guard clears on the way out.
    #[test]
    fn ext_on_stack_is_not_reentered() {
        let trip = Tripwire::default();
        // Never dereferenced: the re-entered walk returns before reading it.
        trip.ctx
            .store(std::ptr::NonNull::dangling().as_ptr(), Ordering::Relaxed);
        {
            let _outer = Walking::enter().unwrap();
            assert!(Walking::enter().is_none());
            assert_eq!(trip.ext_on_stack(), None);
        }
        trip.ctx.store(std::ptr::null_mut(), Ordering::Relaxed);
        assert!(Walking::enter().is_some(), "cleared after the walk");
        assert_eq!(trip.ext_on_stack(), None);
    }
}
