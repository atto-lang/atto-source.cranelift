// Standalone fault-injection executable. Never use this allocator in production.
// Arm one fallible allocation/reallocation on this single-threaded test path.
#![allow(dead_code)]
#[path = "../src/actor_slab_heap.rs"]
mod actor_slab_heap;
use actor_slab_heap::{ActorSlabHeap, Config, Handle32, SlabError, PAGE_BYTES};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
struct FaultAllocator;
static FAIL_AFTER: AtomicIsize = AtomicIsize::new(-1);
static HITS: AtomicUsize = AtomicUsize::new(0);
fn denied() -> bool {
    let n = FAIL_AFTER.load(Ordering::SeqCst);
    if n < 0 { return false; }
    if n == 0 {
        FAIL_AFTER.store(-1, Ordering::SeqCst);
        HITS.fetch_add(1, Ordering::SeqCst);
        return true;
    }
    FAIL_AFTER.store(n - 1, Ordering::SeqCst);
    false
}
unsafe impl GlobalAlloc for FaultAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if denied() { std::ptr::null_mut() } else { unsafe { System.alloc(layout) } }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if denied() { std::ptr::null_mut() } else { unsafe { System.alloc_zeroed(layout) } }
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if denied() { std::ptr::null_mut() } else { unsafe { System.realloc(p, layout, size) } }
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) { unsafe { System.dealloc(p, layout) } }
}
#[global_allocator]
static ALLOC: FaultAllocator = FaultAllocator;
fn setup(strict: bool) -> (ActorSlabHeap, Handle32) {
    let mut config = Config::new(1 << 20, 1 << 20);
    config.handle_capacity = 4;
    config.commit_granule = PAGE_BYTES;
    let mut heap = if strict { ActorSlabHeap::new_with_aggregate_peak_budget(config, 1 << 20).unwrap() } else { ActorSlabHeap::new(config).unwrap() };
    let root = heap.allocate_handle(16, 8).unwrap();
    let raw = heap.resolve_handle(root).unwrap();
    heap.bytes_mut(raw, 16).unwrap().fill(0x5a);
    (heap, root)
}
fn run(strict: bool) {
    let (mut clean, _) = setup(strict);
    let expected = clean.allocate_handle(65536, 8).unwrap();
    let expected_stats = clean.stats();
    let expected_ref = clean.resolve_handle(expected).unwrap();
    clean.retire();
    let mut cases=0;
    for _ in 0..32 {
        // New ownership bitmap, page metadata and committed payload:
        // independently fail each fallible allocation in the growth path.
        for ordinal in 0..3 {
            let (mut heap, root) = setup(strict);
            let before = heap.stats();
            let bitmap = heap.ownership_metadata_bytes();
            let aggregate = heap.aggregate_backing_capacity_bytes();
            let original_ref = heap.resolve_handle(root).unwrap();
            let hits = HITS.load(Ordering::SeqCst);
            FAIL_AFTER.store(ordinal, Ordering::SeqCst);
            let failed = heap.allocate_handle(65536, 8);
            FAIL_AFTER.store(-1, Ordering::SeqCst);
            assert_eq!(HITS.load(Ordering::SeqCst), hits + 1, "unreached failure point {ordinal}");
            assert_eq!(failed, Err(SlabError::OutOfMemory), "allocation failure {ordinal}");
            assert_eq!(heap.stats(), before, "logical state changed on failure {ordinal}");
            assert_eq!(heap.ownership_metadata_bytes(), bitmap);
            if strict { assert_eq!(heap.aggregate_backing_capacity_bytes(), aggregate); }
            assert_eq!(heap.resolve_handle(root).unwrap(), original_ref);
            assert_eq!(heap.bytes(original_ref, 16).unwrap(), &[0x5a; 16]);
            let retry = heap.allocate_handle(65536, 8).unwrap();
            assert_eq!(retry, expected, "failed growth consumed FIFO handle identity");
            assert_eq!(heap.resolve_handle(retry).unwrap(), expected_ref);
            assert_eq!(heap.stats(), expected_stats);
            assert!(heap.bytes(expected_ref, 65536).unwrap().iter().all(|&b| b == 0));
            assert_eq!(heap.bytes(original_ref, 16).unwrap(), &[0x5a; 16]);
            heap.free_handle(retry).unwrap();
            heap.free_handle(root).unwrap();
            assert_eq!(heap.resolve_handle(root), Err(SlabError::StaleHandle));
            heap.retire();
            assert_eq!(heap.stats().committed_bytes, 0);
            assert_eq!(heap.ownership_metadata_bytes(), 0);
            cases += 1;
        }
    }
    assert_eq!(cases, 96);
    println!("ACTUAL_SLAB_ALLOCATION_ROLLBACK_PASS cases={cases} stages=3 aggregate={strict}");
}

fn main() { run(false); run(true); }
