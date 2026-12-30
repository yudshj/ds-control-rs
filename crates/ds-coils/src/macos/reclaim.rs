//! Deferred deallocation for the real-time audio callback.
//!
//! `HapticMixer::render_into` owns clips as `Vec<f32>` and drops finished clips from inside the
//! render call. Dropping a `Vec` calls the global allocator's `dealloc`, which may take libc
//! locks and must not happen on the CoreAudio render thread. We therefore install a thin
//! `GlobalAlloc` wrapper around `System`: while the render callback is active on the audio
//! thread, freed blocks are pushed into a fixed-capacity, preallocated SPSC retire queue instead
//! of being returned to the system allocator. The main (non-real-time) loop drains the queue and
//! calls `System::dealloc` there.
//!
//! Properties of the audio-thread path:
//!   * no allocation, no locking, no syscalls — only atomics and writes into preallocated slots;
//!   * if the retire queue were full, the wrapper falls back to freeing immediately rather than
//!     blocking (with at most `max_clips` clips = a few dozen freed buffers between drains, the
//!     512-slot queue has a very large margin);
//!   * only the one CoreAudio render thread pushes (single producer); only the main loop pops
//!     (single consumer). The main loop drains after every protocol request and on shutdown.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::UnsafeCell;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const RETIRE_CAPACITY: usize = 512;

#[derive(Clone, Copy)]
struct Retired {
    ptr: *mut u8,
    size: usize,
    align: usize,
}

struct RetireQueue {
    slots: UnsafeCell<[Retired; RETIRE_CAPACITY]>,
    /// Consumer index (main thread).
    head: AtomicUsize,
    /// Producer index (audio render thread).
    tail: AtomicUsize,
}

// The queue is a bounded SPSC ring: the audio thread alone writes `slots[tail]`/`tail`, the main
// thread alone reads `slots[head]`/`head`, and the acquire/release ordering on head/tail keeps
// them from touching the same slot concurrently.
unsafe impl Sync for RetireQueue {}

impl RetireQueue {
    const fn new() -> Self {
        Self {
            slots: UnsafeCell::new(
                [Retired {
                    ptr: ptr::null_mut(),
                    size: 0,
                    align: 1,
                }; RETIRE_CAPACITY],
            ),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    /// Push one retired allocation. Single producer: only the audio render thread calls this
    /// while it is inside the callback. Returns false when the queue is full.
    #[inline]
    fn push(&self, ptr: *mut u8, layout: Layout) -> bool {
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if tail.wrapping_sub(head) >= RETIRE_CAPACITY {
            return false;
        }
        unsafe {
            let slot = (self.slots.get() as *mut Retired).add(tail % RETIRE_CAPACITY);
            slot.write(Retired {
                ptr,
                size: layout.size(),
                align: layout.align(),
            });
        }
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        true
    }

    /// Pop one retired allocation. Single consumer: only the main thread calls this.
    #[inline]
    fn pop(&self) -> Option<Retired> {
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        if head == tail {
            return None;
        }
        let item = unsafe {
            let slot = (self.slots.get() as *mut Retired).add(head % RETIRE_CAPACITY);
            slot.read()
        };
        self.head.store(head.wrapping_add(1), Ordering::Release);
        Some(item)
    }
}

static QUEUE: RetireQueue = RetireQueue::new();
/// True only while the audio render callback is actively rendering (and possibly dropping clips).
static IN_RENDER_CALLBACK: AtomicBool = AtomicBool::new(false);
/// `pthread_self()` of the thread currently inside the render callback.
static AUDIO_THREAD: AtomicUsize = AtomicUsize::new(0);

/// Marks the calling thread as the active render thread for the duration of a callback.
///
/// `pthread_self()` is allocation-free and lock-free on Darwin, so it is safe to compare from
/// inside the allocator. An RAII guard clears the flag even if the audio thread unwinds; the
/// outer `catch_unwind` in the callback then stops the panic at the FFI boundary.
pub struct AudioCallbackScope;

impl AudioCallbackScope {
    #[inline]
    pub fn enter() -> Self {
        let thread = unsafe { libc::pthread_self() } as usize;
        AUDIO_THREAD.store(thread, Ordering::Relaxed);
        IN_RENDER_CALLBACK.store(true, Ordering::Release);
        Self
    }
}

impl Drop for AudioCallbackScope {
    #[inline]
    fn drop(&mut self) {
        IN_RENDER_CALLBACK.store(false, Ordering::Release);
    }
}

#[inline]
fn on_audio_thread_in_callback() -> bool {
    if !IN_RENDER_CALLBACK.load(Ordering::Acquire) {
        return false;
    }
    let thread = unsafe { libc::pthread_self() } as usize;
    AUDIO_THREAD.load(Ordering::Relaxed) == thread
}

/// Called from the global allocator. Never allocates, locks or panics.
#[inline]
fn defer_if_audio_thread(ptr: *mut u8, layout: Layout) -> bool {
    if ptr.is_null() || !on_audio_thread_in_callback() {
        return false;
    }
    QUEUE.push(ptr, layout)
}

/// Reduce the backlog of deferred frees on the main (non-real-time) thread.
pub fn drain_deferred() {
    while let Some(item) = QUEUE.pop() {
        if !item.ptr.is_null() {
            // The layout was captured from the matching `dealloc` call, so it is valid here.
            let layout = unsafe { Layout::from_size_align_unchecked(item.size, item.align) };
            unsafe { System.dealloc(item.ptr, layout) };
        }
    }
}

#[cfg(test)]
fn pending_len() -> usize {
    QUEUE
        .tail
        .load(Ordering::Relaxed)
        .wrapping_sub(QUEUE.head.load(Ordering::Relaxed))
}

/// Global allocator wrapper: identical to `System` except that frees made by the audio render
/// callback thread are handed to [`drain_deferred`] instead of running on the real-time thread.
pub struct DeferredAllocator;

unsafe impl GlobalAlloc for DeferredAllocator {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        System.alloc(layout)
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        System.alloc_zeroed(layout)
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if !defer_if_audio_thread(ptr, layout) {
            System.dealloc(ptr, layout);
        }
    }

    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size == 0 {
            // A zero-sized realloc is not a valid GlobalAlloc request. Fail without touching the
            // original block (the contract when realloc returns null) instead of passing a
            // zero-sized Layout to System.alloc.
            return ptr::null_mut();
        }
        if !on_audio_thread_in_callback() {
            return System.realloc(ptr, layout, new_size);
        }
        // The render path performs no reallocations; handle one defensively without freeing the
        // old block on the audio thread.
        let Ok(new_layout) = Layout::from_size_align(new_size, layout.align()) else {
            return ptr::null_mut();
        };
        let new_ptr = System.alloc(new_layout);
        if new_ptr.is_null() {
            return ptr::null_mut();
        }
        ptr::copy_nonoverlapping(ptr, new_ptr, layout.size().min(new_size));
        if !defer_if_audio_thread(ptr, layout) {
            System.dealloc(ptr, layout);
        }
        new_ptr
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_thread_frees_are_deferred_until_drained() {
        let layout = Layout::from_size_align(64, 8).unwrap();
        let ptr = unsafe { System.alloc(layout) };
        assert!(!ptr.is_null());
        unsafe { ptr::write_bytes(ptr, 0xA5, 64) };

        let before = QUEUE
            .tail
            .load(Ordering::Relaxed)
            .wrapping_sub(QUEUE.head.load(Ordering::Relaxed));
        {
            let _scope = AudioCallbackScope::enter();
            // This goes through our global allocator while the calling thread is marked as the
            // active render thread; the block must be queued, not returned to malloc/free.
            unsafe { std::alloc::dealloc(ptr, layout) };
        }
        let queued = QUEUE
            .tail
            .load(Ordering::Relaxed)
            .wrapping_sub(QUEUE.head.load(Ordering::Relaxed));
        assert_eq!(
            queued,
            before + 1,
            "audio-thread deallocation must be deferred"
        );

        drain_deferred();
        let remaining = QUEUE
            .tail
            .load(Ordering::Relaxed)
            .wrapping_sub(QUEUE.head.load(Ordering::Relaxed));
        assert_eq!(remaining, 0);

        // End-to-end: HapticMixer drops finished clip Vec<f32> buffers from inside render_into.
        // Those frees must also be deferred while the callback scope is active, never passed
        // straight to the system allocator on the real-time thread.
        let mut mixer = ds_core::haptic::HapticMixer::new(48_000);
        assert!(mixer.play_owned(vec![0.1f32; 64], vec![0.1f32; 64]));
        let mut out_left = [0.0f32; 64];
        let mut out_right = [0.0f32; 64];
        let before_render = pending_len();
        {
            let _scope = AudioCallbackScope::enter();
            mixer.render_into(&mut out_left, &mut out_right);
        }
        let after_render = pending_len();
        assert!(
            after_render >= before_render + 2,
            "finished clip buffers must be retired to the deferred queue (before {before_render}, after {after_render})"
        );
        drain_deferred();
        assert_eq!(pending_len(), 0);
    }
}
