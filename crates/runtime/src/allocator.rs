//! What an executable's program allocates through: mimalloc, with big blocks started at different
//! places in a page.

use std::alloc::{GlobalAlloc, Layout};
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use mimalloc::MiMalloc;

/// mimalloc, but for where a zeroed block of [`BIG`] bytes or more starts, which is what a list,
/// dict or set past that size is.
///
/// mimalloc starts every big block at the start of a page, so the lengths of a program's long lists
/// all lay at the same place in a page. An x86-64 processor tells a read from a write still on its
/// way by where in a page each is, and only then by the whole address. Adding to two long lists in
/// turn therefore had each length read wait for the other list's to be written. On an AMD EPYC 7763
/// `id_maps` took a quarter longer for it, and on Intel's a little.
pub(crate) struct Spread;

/// How big a block is before where it starts matters. From 16 KB on, `id_maps` was no faster, and
/// `json` up to 1% slower.
const BIG: usize = 64 << 10;

/// The size of the pages a processor tells addresses apart by, whatever size the system's are.
const PAGE: usize = 4 << 10;

/// How far into its page each big block starts past the one before: 17 cache lines, so 64 in a row
/// each start at another line, and none shares its first line with what a block beside it holds.
const STEP: usize = 17 * 64;

/// Where the next big block starts, counted on without end and taken within a page.
static NEXT: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" {
    /// mimalloc's: `size` zeroed bytes, `offset` bytes past whose start is a multiple of
    /// `alignment`, or null. Its `mi_free` and `mi_realloc_aligned` take them as any other block.
    /// Declared by hand from mimalloc.h: read it again whenever the `mimalloc` pin moves.
    fn mi_zalloc_aligned_at(size: usize, alignment: usize, offset: usize) -> *mut c_void;
}

// SAFETY: every block is one mimalloc gave, of the size and alignment asked for, and goes back to it.
unsafe impl GlobalAlloc for Spread {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's promises are the ones mimalloc's needs, here and below.
        unsafe { MiMalloc.alloc(layout) }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if layout.size() >= BIG && layout.align() <= 64 {
            let into = NEXT.fetch_add(STEP, Relaxed) % PAGE;
            // SAFETY: a page is a power of two, as mimalloc needs. Starting a multiple of 64 bytes
            // into one, the block is aligned as asked for.
            return unsafe { mi_zalloc_aligned_at(layout.size(), PAGE, PAGE - into) }.cast();
        }
        // SAFETY: as above.
        unsafe { MiMalloc.alloc_zeroed(layout) }
    }

    #[inline]
    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: as above.
        unsafe { MiMalloc.dealloc(block, layout) }
    }

    #[inline]
    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: as above.
        unsafe { MiMalloc.realloc(block, layout, size) }
    }
}
