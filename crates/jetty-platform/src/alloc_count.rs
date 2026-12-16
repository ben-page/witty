//! Counting a test's heap allocations: [`CountingAllocator`], the system allocator that also counts, and
//! [`allocations`], which counts what one closure allocates on its own thread.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;

thread_local! {
    /// What this thread has allocated since [`allocations`] started counting; `None` while it is not. `const` and
    /// without a destructor, so reading it never allocates.
    static COUNT: Cell<Option<u64>> = const { Cell::new(None) };
}

/// The system allocator, counting for [`allocations`]. A test binary installs it with `#[global_allocator]`.
pub struct CountingAllocator;

/// Counts one allocation if this thread is counting. Never allocates or panics: the allocator calls it.
fn count_one() {
    // An `Err` (the thread is ending) is not counted.
    let _ = COUNT.try_with(|c| c.set(c.get().map(|n| n.saturating_add(1))));
}

// SAFETY: every call goes to `System` with its arguments unchanged, and `System` keeps the `GlobalAlloc` contract;
// `count_one` neither allocates nor panics.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_one();
        // SAFETY: the caller keeps `alloc`'s contract, which is `System`'s.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count_one();
        // SAFETY: the caller keeps `alloc_zeroed`'s contract, which is `System`'s.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_one();
        // SAFETY: the caller keeps `realloc`'s contract, and `ptr` came from `System` through this allocator.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller keeps `dealloc`'s contract, and `ptr` came from `System` through this allocator.
        unsafe { System.dealloc(ptr, layout) }
    }
}

/// What this thread has counted so far.
fn counted() -> u64 {
    COUNT.get().unwrap_or(0)
}

/// Counting on this thread until it is dropped, a panic's unwinding included.
struct Counting {
    /// The count of the [`allocations`] call this one runs in, if any.
    outer: Option<u64>,
}

impl Counting {
    fn start() -> Self {
        Self {
            outer: COUNT.replace(Some(0)),
        }
    }
}

impl Drop for Counting {
    fn drop(&mut self) {
        COUNT.set(self.outer.map(|n| n.saturating_add(counted())));
    }
}

/// Whether this binary's allocator is [`CountingAllocator`]: one box counts as one.
fn installed() -> bool {
    let outer = COUNT.replace(Some(0));
    drop(black_box(Box::new(0_u8)));
    COUNT.replace(outer) == Some(1)
}

/// Runs `f`: its result, and how many heap allocations (`alloc`, `alloc_zeroed` and `realloc` calls) it made on the
/// calling thread. Another thread's are not counted, and a panic in `f` ends the count.
///
/// # Panics
///
/// When the binary does not install [`CountingAllocator`]: every count would read 0.
pub fn allocations<T>(f: impl FnOnce() -> T) -> (T, u64) {
    assert!(
        installed(),
        "this binary does not install CountingAllocator as its #[global_allocator]"
    );
    let _counting = Counting::start();
    let out = f();
    let n = counted();
    (out, n)
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::mpsc;

    use super::*;

    #[global_allocator]
    static ALLOCATOR: CountingAllocator = CountingAllocator;

    #[test]
    fn counts_what_this_thread_allocates() {
        let (boxed, n) = allocations(|| black_box(Box::new(7_u32)));
        assert_eq!((*boxed, n), (7, 1), "a box");
        let ((), n) = allocations(|| drop(boxed));
        assert_eq!(n, 0, "a drop");

        let mut v: Vec<u32> = Vec::with_capacity(4);
        let ((), n) = allocations(|| v.extend([1, 2, 3, 4]));
        assert_eq!(n, 0, "within the capacity");
        let ((), n) = allocations(|| v.push(black_box(5)));
        assert_eq!(n, 1, "grown past the capacity");

        let (zeroed, n) = allocations(|| black_box(vec![0_u64; 64]));
        assert_eq!((zeroed.len(), n), (64, 1), "zeroed memory");
    }

    #[test]
    fn a_count_inside_a_count_is_in_both() {
        let (inner, outer) = allocations(|| {
            drop(black_box(Box::new(1_u8)));
            let ((), inner) = allocations(|| drop(black_box(Box::new(2_u8))));
            inner
        });
        assert_eq!((inner, outer), (1, 2));
    }

    #[test]
    fn another_threads_allocations_are_not_counted() {
        let (start, started) = mpsc::channel::<()>();
        let (done, finished) = mpsc::channel::<u64>();
        let other = std::thread::spawn(move || {
            started.recv().expect("told to start");
            let ((), n) = allocations(|| {
                for i in 0..100_u32 {
                    drop(black_box(Box::new(i)));
                }
            });
            done.send(n).expect("the test waits");
        });
        // A channel's own first message may allocate, so the count is compared with the thread's, not with 0.
        let (theirs, mine) = allocations(|| {
            start.send(()).expect("the thread waits");
            finished.recv().expect("the thread answers")
        });
        other.join().expect("the thread ends");
        assert_eq!(theirs, 100);
        assert!(mine < 100, "{mine} counted here");
    }

    #[test]
    fn a_panic_stops_the_count() {
        let result = catch_unwind(AssertUnwindSafe(|| {
            allocations(|| -> () { std::panic::resume_unwind(Box::new("stop")) })
        }));
        assert!(result.is_err(), "the panic goes on");
        assert_eq!(COUNT.get(), None, "nothing counts any more");
        let ((), n) = allocations(|| ());
        assert_eq!(n, 0, "the next count starts at 0");
    }
}
