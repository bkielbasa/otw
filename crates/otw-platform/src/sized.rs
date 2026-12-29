//! Memory of OTW's own sized by a program (#348).
//!
//! The Win32 subsystem sometimes makes a buffer of its own from a number a
//! program gave it: a length, a count, a width and height, a field of a
//! header. On bare metal that buffer comes from the kernel's heap, which
//! has real memory behind every byte. When a program passes a number it
//! never set (Paint's `biClrUsed` in #336 asked for 8 GiB), an ordinary
//! `Vec` that cannot be made stops the whole kernel. On Linux the same
//! request succeeds (the pages are only promised), so the headless runner
//! never shows it.
//!
//! A block sized by a program is made here instead: never larger than
//! [`LARGEST`], and only if the heap can give it. When it cannot, the
//! caller gets `None` and fails the call, as Windows fails it (usually
//! with `ERROR_NOT_ENOUGH_MEMORY`), and the program goes on.

#[allow(unused_imports)]
use crate as std;
#[allow(unused_imports)]
use crate::prelude::*;

#[cfg(feature = "std")]
use ::std::alloc::{alloc_zeroed, Layout};
#[cfg(not(feature = "std"))]
use alloc::alloc::{alloc_zeroed, Layout};

/// Blocks asked for until the guard goes may be refused: the caller
/// copes (it fails the call), so the headless runner's containment
/// (`kernel::contain::host`, #366) leaves such a refusal alone. On bare
/// metal a refusal only ever reaches the caller: nothing to count.
#[cfg(feature = "std")]
pub fn fallible() -> Fallible {
    FALLIBLE.with(|f| f.set(f.get() + 1));
    Fallible(())
}

/// (Bare metal: nothing to do.)
#[cfg(not(feature = "std"))]
pub fn fallible() {}

/// Whether the running thread asks for blocks a caller is ready to see
/// refused ([`fallible`]).
#[cfg(feature = "std")]
pub fn is_fallible() -> bool {
    FALLIBLE.with(core::cell::Cell::get) > 0
}

#[cfg(feature = "std")]
::std::thread_local! {
    /// Blocks asked for now may be refused: the caller copes ([`fallible`]).
    static FALLIBLE: core::cell::Cell<u32> = const { core::cell::Cell::new(0) };
}

/// The guard of [`fallible`].
#[cfg(feature = "std")]
pub struct Fallible(());

#[cfg(feature = "std")]
impl Drop for Fallible {
    fn drop(&mut self) {
        FALLIBLE.with(|f| f.set(f.get() - 1));
    }
}

/// What [`TestHeap`] does with a block it refuses, before it returns
/// null: set by the kernel's containment (`kernel::contain::host`, which
/// may end a nested process there, #366), so this crate names nothing
/// above it. Null: nothing.
#[cfg(feature = "std")]
static REFUSED: core::sync::atomic::AtomicPtr<()> = core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

/// Say what a refused block of the tests' heap does ([`REFUSED`]).
#[cfg(feature = "std")]
pub fn on_refused(refused: fn(usize)) {
    REFUSED.store(refused as *mut (), core::sync::atomic::Ordering::Release);
}

#[cfg(feature = "std")]
fn refused(bytes: usize) {
    let hook = REFUSED.load(core::sync::atomic::Ordering::Acquire);
    if !hook.is_null() {
        // SAFETY: only `on_refused` stores here, a `fn(usize)`.
        let hook: fn(usize) = unsafe { core::mem::transmute::<*mut (), fn(usize)>(hook) };
        hook(bytes);
    }
}

/// The largest block a program's numbers may ask of OTW: 1 GiB. No
/// buffer a 32-bit program needs from the subsystem comes near it, and a
/// block that big would leave the bare-metal kernel's heap (all the
/// memory of a 3 GiB machine) little for anything else. The same limit
/// on Linux and on bare metal, so the headless runner fails such a call
/// where bare metal would.
pub const LARGEST: usize = 1 << 30;

/// The heap could not give a block (#2853): for who tells that from the
/// other reasons something is not there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoMemory;

/// The bytes `count` things of `each` bytes take, if that is a block a
/// program may ask for (not past [`LARGEST`], not overflowing).
pub fn bytes(count: usize, each: usize) -> Option<usize> {
    count.checked_mul(each).filter(|&total| total <= LARGEST)
}

/// The bytes of a `width` by `height` picture of `bytes_per_pixel` bytes
/// a pixel, if a program may ask for it (both sides at most `i32::MAX`,
/// as GDI's are; the whole at most [`LARGEST`]).
pub fn pixels(width: usize, height: usize, bytes_per_pixel: usize) -> Option<usize> {
    bytes(width.checked_mul(height)?, bytes_per_pixel)
}

/// An empty vector with room for `count` things, or `None` if that is
/// more than a program may ask for or the heap cannot give it.
pub fn with_capacity<T>(count: usize) -> Option<Vec<T>> {
    bytes(count, core::mem::size_of::<T>().max(1))?;
    let mut vector = Vec::new();
    let _may_be_refused = fallible();
    vector.try_reserve_exact(count).ok()?;
    Some(vector)
}

/// `len` zero bytes, or `None` (as [`with_capacity`]). The memory comes
/// zeroed from the allocator (on Linux, pages not touched until used).
pub fn zeroed(len: usize) -> Option<Vec<u8>> {
    if len > LARGEST {
        return None;
    }
    whole_file(len)
}

/// `len` zero bytes for a file read whole, as large as the file is (a
/// copy of a 3 GiB one is read so, where there is the memory), or None
/// when the heap cannot give them (#2853).
pub fn whole_file(len: usize) -> Option<Vec<u8>> {
    if len == 0 {
        return Some(Vec::new());
    }
    let layout = Layout::array::<u8>(len).ok()?;
    // SAFETY: a layout of `len` (> 0) bytes, alignment 1: what a
    // `Vec<u8>` of capacity `len` frees.
    let block = {
        let _may_be_refused = fallible();
        unsafe { alloc_zeroed(layout) }
    };
    if block.is_null() {
        return None;
    }
    // SAFETY: `block` holds `len` initialised (zero) bytes from the
    // global allocator with the layout a `Vec<u8>` of capacity `len` has.
    Some(unsafe { Vec::from_raw_parts(block, len, len) })
}

/// Whether the heap could give a block of `len` bytes now (it is given
/// back at once): why a file could not be read whole, and whether a
/// program about to start would find room for its image (#2853).
pub fn has_room(len: usize) -> bool {
    let _may_be_refused = fallible();
    Vec::<u8>::new().try_reserve_exact(len).is_ok()
}

/// `len` copies of `value`, or `None` (as [`with_capacity`]).
pub fn filled<T: Clone>(value: T, len: usize) -> Option<Vec<T>> {
    let mut vector = with_capacity(len)?;
    vector.resize(len, value);
    Some(vector)
}

/// Make room in `vector` for `more` things, or `None` (as
/// [`with_capacity`], counting what it holds already).
pub fn reserve<T>(vector: &mut Vec<T>, more: usize) -> Option<()> {
    bytes(vector.len().checked_add(more)?, core::mem::size_of::<T>().max(1))?;
    let _may_be_refused = fallible();
    vector.try_reserve_exact(more).ok()
}

/// Make `vector` `len` long (zeros or cut), or `None` and leave it be:
/// for an in-memory file a program grows (#352). `len` is a u64, a file
/// size, which may be past what a usize holds.
pub fn resize(vector: &mut Vec<u8>, len: u64) -> Option<()> {
    let len = usize::try_from(len).ok()?;
    reserve(vector, len.saturating_sub(vector.len()))?;
    vector.resize(len, 0);
    Some(())
}

/// The most a module's TLS template may be: 16 MiB. Every thread gets a
/// copy, and a real module's is a few kilobytes; its SizeOfZeroFill is a
/// field of the file, and a garbage one would otherwise ask for up to
/// 4 GiB a thread (#348).
pub const TLS_LARGEST: usize = 16 << 20;

/// A module's TLS template: its initialised data, then `zero_fill` zeros;
/// empty (no TLS of its own) if that is more than [`TLS_LARGEST`].
pub fn tls_template(data: &[u8], zero_fill: u32) -> Vec<u8> {
    match data.len().checked_add(zero_fill as usize).filter(|&size| size <= TLS_LARGEST) {
        Some(size) => {
            let mut template = Vec::with_capacity(size);
            template.extend_from_slice(data);
            template.resize(size, 0);
            template
        }
        None => Vec::new(),
    }
}

/// A stand-in for the bare-metal kernel's heap in tests on Linux: the
/// system allocator, refusing any block larger than [`LARGEST`] (as the
/// kernel's heap refuses what it does not have), and noting the largest
/// block it was asked for. Overcommit lets Linux promise gigabytes it
/// never provides; with this allocator a test sees the request. A block
/// made through this module then fails the call; any other block that
/// big ends the test run with "memory allocation of N bytes failed".
///
/// The library's unit tests run with it; a test crate takes it with
/// `#[global_allocator] static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;`
/// (`kernel::sized` is this module, re-exported).
#[cfg(feature = "std")]
pub struct TestHeap;

#[cfg(feature = "std")]
static TEST_HEAP_LARGEST: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

#[cfg(feature = "std")]
::std::thread_local! {
    // `const`: no lazy set-up and nothing to drop, so the allocator can
    // touch it at any time, while a thread starts or ends too.
    static TEST_HEAP_ALLOCATIONS: core::cell::Cell<u64> = const { core::cell::Cell::new(0) };
    /// Bytes made less bytes freed on this thread (`TestHeap::net`).
    static TEST_HEAP_BYTES: core::cell::Cell<i64> = const { core::cell::Cell::new(0) };
    /// The block refused on this thread (`TestHeap::refusing`): from this
    /// size up, once this many were given (None: refused already, or none).
    static TEST_HEAP_REFUSES: core::cell::Cell<Option<(usize, u32)>> = const { core::cell::Cell::new(None) };
}

/// Count an allocation on this thread (`TestHeap::counted`).
#[cfg(feature = "std")]
fn count_allocation() {
    let _ = TEST_HEAP_ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
}

/// Count `bytes` made (less: freed) on this thread (`TestHeap::net`).
#[cfg(feature = "std")]
fn count_bytes(bytes: i64) {
    let _ = TEST_HEAP_BYTES.try_with(|n| n.set(n.get() + bytes));
}


#[cfg(feature = "std")]
impl TestHeap {
    /// How many heap allocations (reallocations too) `f` makes on this
    /// thread, run on `TestHeap` (#390): a test pins that work done
    /// millions of times a second (a draw's instances, its triangles in
    /// every band) does not allocate each time. On the bare-metal kernel
    /// every allocation takes the heap's one lock.
    pub fn counted<T>(f: impl FnOnce() -> T) -> (T, u64) {
        let now = || TEST_HEAP_ALLOCATIONS.with(core::cell::Cell::get);
        let before = now();
        let out = f();
        (out, now() - before)
    }

    /// The bytes `f` made less those it freed, on this thread, run on
    /// `TestHeap` (#370): negative when it frees more than it makes, as
    /// freeing a process's state does.
    pub fn net<T>(f: impl FnOnce() -> T) -> (T, i64) {
        let now = || TEST_HEAP_BYTES.with(core::cell::Cell::get);
        let before = now();
        let out = f();
        (out, now() - before)
    }

    /// The largest block asked for so far (refused ones too).
    pub fn largest() -> usize {
        TEST_HEAP_LARGEST.load(core::sync::atomic::Ordering::Relaxed)
    }

    fn allowed(size: usize) -> bool {
        TEST_HEAP_LARGEST.fetch_max(size, core::sync::atomic::Ordering::Relaxed);
        size <= LARGEST && !Self::runs_out(size)
    }

    /// `f` on a heap that runs out once: of the blocks of `from` bytes and
    /// more this thread asks for in it, the one after the first `given` is
    /// refused (#2853). With it, whether one was refused: a test calls it
    /// with `given` from 0 up until none is, and so has seen each of
    /// them fail. A block nobody copes without ends the test run.
    pub fn refusing<T>(from: usize, given: u32, f: impl FnOnce() -> T) -> (T, bool) {
        TEST_HEAP_REFUSES.with(|r| r.set(Some((from, given))));
        let out = f();
        (out, TEST_HEAP_REFUSES.with(core::cell::Cell::take).is_none())
    }

    /// Whether the block of `size` bytes is the one [`Self::refusing`] says.
    fn runs_out(size: usize) -> bool {
        TEST_HEAP_REFUSES
            .try_with(|refuses| match refuses.get() {
                Some((from, 0)) if size >= from => {
                    refuses.set(None);
                    true
                }
                Some((from, given)) if size >= from => {
                    refuses.set(Some((from, given - 1)));
                    false
                }
                _ => false,
            })
            .unwrap_or(false)
    }
}

#[cfg(feature = "std")]
unsafe impl core::alloc::GlobalAlloc for TestHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_allocation();
        if !Self::allowed(layout.size()) {
            // A nested process's call may end that process (#366).
            refused(layout.size());
            return core::ptr::null_mut();
        }
        let block = unsafe { ::std::alloc::System.alloc(layout) };
        if !block.is_null() {
            count_bytes(layout.size() as i64);
        }
        block
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count_allocation();
        if !Self::allowed(layout.size()) {
            refused(layout.size());
            return core::ptr::null_mut();
        }
        let block = unsafe { ::std::alloc::System.alloc_zeroed(layout) };
        if !block.is_null() {
            count_bytes(layout.size() as i64);
        }
        block
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_allocation();
        if !Self::allowed(new_size) {
            refused(new_size);
            return core::ptr::null_mut();
        }
        let moved = unsafe { ::std::alloc::System.realloc(block, layout, new_size) };
        if !moved.is_null() {
            count_bytes(new_size as i64 - layout.size() as i64);
        }
        moved
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        count_bytes(-(layout.size() as i64));
        unsafe { ::std::alloc::System.dealloc(block, layout) }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn paints_8_gib_of_colours_are_refused_and_not_asked_of_the_heap() {
        // #336: room for 0x7FB77A72 four-byte colours.
        assert_eq!(bytes(0x7FB7_7A72, 4), None);
        assert!(with_capacity::<u32>(0x7FB7_7A72).is_none());
        assert!(filled(0u32, 0x7FB7_7A72).is_none());
        assert!(zeroed(8_570_923_464).is_none());
        // Overflow is refused too, not wrapped into a small block.
        assert_eq!(bytes(usize::MAX, 2), None);
        assert_eq!(pixels(1 << 40, 1 << 40, 4), None);
    }

    #[test]
    fn a_block_a_program_may_have_is_made_as_asked() {
        let block = zeroed(4096).unwrap();
        assert_eq!(block.len(), 4096);
        assert!(block.iter().all(|&b| b == 0));
        assert_eq!(zeroed(0).unwrap().len(), 0);
        let colours = with_capacity::<u32>(256).unwrap();
        assert!(colours.capacity() >= 256 && colours.is_empty());
        assert_eq!(filled(7u16, 3).unwrap(), [7, 7, 7]);
        assert_eq!(pixels(1920, 1080, 4), Some(1920 * 1080 * 4));
        // Up to the limit exactly.
        assert_eq!(bytes(LARGEST, 1), Some(LARGEST));
        assert_eq!(bytes(LARGEST + 1, 1), None);
        let mut v = vec![1u8; 10];
        assert!(reserve(&mut v, 100).is_some());
        assert!(v.capacity() >= 110);
        assert!(reserve(&mut v, LARGEST).is_none(), "what it holds counts");
        // A file grown, cut, and grown past what may be made.
        let mut file = vec![1u8; 4];
        assert!(resize(&mut file, 6).is_some());
        assert_eq!(file, [1, 1, 1, 1, 0, 0]);
        assert!(resize(&mut file, 2).is_some());
        assert_eq!(file, [1, 1]);
        assert!(resize(&mut file, 1 << 40).is_none());
        assert!(resize(&mut file, u64::MAX).is_none());
        assert_eq!(file, [1, 1], "left as it was");
    }

    #[test]
    fn a_tls_template_is_its_data_then_zeros_and_never_gigabytes() {
        assert_eq!(tls_template(&[1, 2], 3), [1, 2, 0, 0, 0]);
        assert_eq!(tls_template(&[], 0), [0u8; 0]);
        // A garbage SizeOfZeroFill: no TLS block, not 4 GiB a thread.
        assert!(tls_template(&[1, 2], u32::MAX).is_empty());
        assert_eq!(tls_template(&[], TLS_LARGEST as u32).len(), TLS_LARGEST);
    }

    #[test]
    fn the_test_heap_refuses_a_block_the_bare_metal_heap_would_not_give() {
        // The library's tests run on `TestHeap`: a fallible request past
        // the limit fails here as on bare metal, instead of Linux promising
        // it. (`Vec::try_reserve` asks the global allocator directly.)
        let mut v: Vec<u8> = Vec::new();
        assert!(v.try_reserve_exact(LARGEST + 1).is_err());
        assert!(TestHeap::largest() > LARGEST);
        let mut v: Vec<u8> = Vec::new();
        assert!(v.try_reserve_exact(1 << 20).is_ok());
    }

    #[test]
    fn the_test_heap_runs_out_at_the_block_a_test_names() {
        let ask = || (0..3).map(|_| zeroed(1 << 16).is_some()).collect::<Vec<bool>>();
        assert_eq!(TestHeap::refusing(1 << 16, 0, ask), (vec![false, true, true], true));
        assert_eq!(TestHeap::refusing(1 << 16, 2, ask), (vec![true, true, false], true));
        assert_eq!(TestHeap::refusing(1 << 16, 3, ask), (vec![true; 3], false));
        assert_eq!(TestHeap::refusing(1 << 17, 0, ask), (vec![true; 3], false), "smaller ones are given");
        assert_eq!(ask(), [true; 3], "and all of them after it");
    }

    #[test]
    fn the_test_heap_counts_a_threads_allocations() {
        let (v, n) = TestHeap::counted(|| {
            let mut v: Vec<u32> = Vec::with_capacity(4);
            v.push(1);
            core::hint::black_box(Box::new(5u64));
            v
        });
        assert_eq!(v, [1]);
        assert_eq!(n, 2);
        assert_eq!(TestHeap::counted(|| core::hint::black_box(1 + 1)).1, 0);
        // Bytes: made, then given back (#370).
        let (block, made) = TestHeap::net(|| vec![0u8; 1000]);
        assert_eq!(made, 1000);
        assert_eq!(TestHeap::net(|| drop(block)).1, -1000);
        // Another thread's allocations are its own.
        let (_, here) = TestHeap::counted(|| ::std::thread::spawn(|| (0..100).map(Box::new).count()).join().unwrap());
        assert!(here < 100, "{here}");
    }
}
