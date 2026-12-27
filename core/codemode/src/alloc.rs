//! The VM's capped allocator: a copy of pidroid-runtime's `runtime::quickjs::CappedAllocator`
//! (its twin; change both together), without the `Tripwire` that notes which extension was
//! running at a refusal, which a codemode VM has no use for. This crate does not depend on
//! pidroid-runtime.

use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
use std::sync::Arc;

use rquickjs::allocator::{Allocator, RustAllocator};
use rquickjs::qjs;

/// The runtime's allocator: Rust's ([`RustAllocator`]) with the heap cap enforced here instead
/// of by `JS_SetMemoryLimit`. QuickJS checks its own limit before calling the allocator, so its
/// limit is left unset.
pub(crate) struct CappedAllocator {
    cap: usize,
    used: Arc<AtomicUsize>,
    /// The runtime allocating here, null until it exists.
    runtime: Arc<AtomicPtr<qjs::JSRuntime>>,
    /// The heap size at which [`CappedAllocator::collect_before_cap`] next asks for a collection.
    next_collection: usize,
}

impl CappedAllocator {
    /// An allocator that refuses allocations past `cap` bytes. It can have the engine collect
    /// garbage only once `runtime` holds the runtime it allocates for.
    pub(crate) fn new(cap: usize, runtime: Arc<AtomicPtr<qjs::JSRuntime>>) -> Self {
        Self {
            cap,
            used: Arc::new(AtomicUsize::new(0)),
            runtime,
            next_collection: cap / 4 * 3,
        }
    }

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
        let runtime = self.runtime.load(Ordering::Relaxed);
        if used < self.next_collection || runtime.is_null() {
            return;
        }
        self.next_collection = used + step;
        // SAFETY: `runtime` is the runtime calling this allocator, so it is alive and on this
        // thread; the call only writes one of its fields.
        unsafe { qjs::JS_SetGCThreshold(runtime, 0) };
    }

    /// Whether `more` bytes fit under the cap (after `freed` are released).
    fn admit(&mut self, more: usize, freed: usize) -> bool {
        let used = self.used.load(Ordering::Relaxed).saturating_sub(freed);
        if used.saturating_add(more) > self.cap {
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
