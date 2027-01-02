//! Measure live allocations in a test process. Only the test selects this allocator.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

pub struct CountingAllocator {
    minimum: usize,
    live: AtomicUsize,
    peak: AtomicUsize,
}

impl CountingAllocator {
    /// Ignore allocations below the size being tested.
    pub const fn new(minimum: usize) -> Self {
        Self {
            minimum,
            live: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
        }
    }
    pub fn live(&self) -> usize {
        self.live.load(Relaxed)
    }
    pub fn peak(&self) -> usize {
        self.peak.load(Relaxed)
    }
    /// Call between measurements in a single test. Return the starting count.
    pub fn reset_peak(&self) -> usize {
        let start = self.live();
        self.peak.store(start, Relaxed);
        start
    }
    fn change(&self, old: usize, new: usize) {
        if old >= self.minimum {
            self.live.fetch_sub(old, Relaxed);
        }
        if new >= self.minimum {
            let now = self.live.fetch_add(new, Relaxed) + new;
            self.peak.fetch_max(now, Relaxed);
        }
    }
}

// SAFETY: System owns all blocks. Only atomic counters are updated, without
// allocating, reading the blocks, changing their layout or retaining pointers.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller supplies a valid nonzero layout, passed unchanged.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            self.change(0, layout.size());
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        self.change(layout.size(), 0);
        // SAFETY: the caller returns the original System block and its layout.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the live System block, layout and valid new size are unchanged.
        let next = unsafe { System.realloc(ptr, layout, size) };
        if !next.is_null() {
            self.change(layout.size(), size);
        }
        next
    }
}

#[test]
fn live_and_peak_follow_resizes() {
    let count = CountingAllocator::new(16);
    let small = Layout::from_size_align(8, 8).unwrap();
    let large = Layout::from_size_align(32, 8).unwrap();
    // SAFETY: every operation uses a nonzero size and the last successful
    // allocation's exact pointer and layout. No block is used after release.
    unsafe {
        let p = count.alloc(small);
        assert!(!p.is_null());
        assert_eq!(count.live(), 0);
        let q = count.realloc(p, small, 32);
        assert!(!q.is_null());
        let r = count.alloc(large);
        assert!(!r.is_null());
        assert_eq!(count.live(), 64);
        count.dealloc(r, large);
        assert_eq!(count.peak(), 64);
        assert_eq!(count.reset_peak(), 32);
        let p = count.realloc(q, large, 8);
        assert!(!p.is_null());
        count.dealloc(p, small);
        assert_eq!(count.live(), 0);
        assert_eq!(count.peak(), 32);
    }
}
