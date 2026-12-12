//! The VM's capped allocator: a copy of pidroid-core's `runtime::quickjs::CappedAllocator` (its
//! twin; change both together), without the `Tripwire` that notes which extension was running
//! at a refusal, which a codemode VM has no use for. This crate never depends on pidroid-core.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use rquickjs::allocator::{Allocator, RustAllocator};

/// The runtime's allocator: Rust's ([`RustAllocator`]) with the heap cap enforced here instead
/// of by `JS_SetMemoryLimit`. QuickJS checks its own limit before calling the allocator, so its
/// limit is left unset.
pub(crate) struct CappedAllocator {
    cap: usize,
    used: Arc<AtomicUsize>,
}

impl CappedAllocator {
    /// An allocator that refuses allocations past `cap` bytes.
    pub(crate) fn new(cap: usize) -> Self {
        Self {
            cap,
            used: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Whether `more` bytes fit under the cap (after `freed` are released).
    fn admit(&self, more: usize, freed: usize) -> bool {
        let used = self.used.load(Ordering::Relaxed).saturating_sub(freed);
        used.saturating_add(more) <= self.cap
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
