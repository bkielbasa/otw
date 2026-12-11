//! Windows 95 Paint, headless, asks OTW for no memory the bare-metal
//! kernel's heap could not give (#336).
//!
//! Paint's picture is a 24-bit DIB section whose header has a biClrUsed
//! Paint never set. OTW made room for that many colours: 8 GiB. On Linux
//! the allocation succeeded (the pages are only promised until they are
//! touched), so the headless runner went on as if nothing had happened,
//! while on bare metal it stopped the whole machine. This test's
//! allocator notes the largest block OTW asks for while Paint starts, so
//! the runner shows what only the bare-metal kernel showed.

mod common;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    fs,
    sync::atomic::{AtomicUsize, Ordering},
};

use otw_vm::{kernel::pe::PeImage, vm::Vm};

/// The system's allocator, noting the largest block asked of it.
struct Largest;

static LARGEST: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Largest {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LARGEST.fetch_max(layout.size(), Ordering::Relaxed);
        System.alloc(layout)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        LARGEST.fetch_max(layout.size(), Ordering::Relaxed);
        System.alloc_zeroed(layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        LARGEST.fetch_max(new_size, Ordering::Relaxed);
        System.realloc(ptr, layout, new_size)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Largest = Largest;

fn module(name: &str) -> (String, PeImage) {
    let bytes = fs::read(format!("{}/binaries/win95/{name}", env!("CARGO_MANIFEST_DIR"))).expect("Paint artifact must be present");
    (name.to_string(), PeImage::parse(bytes).expect("PE must parse"))
}

#[test]
#[ignore = "runs the genuine Windows 95 Paint (make test-real)"]
fn paint_asks_for_no_block_the_bare_metal_heap_cannot_give() {
    if !common::have(common::PAINT) {
        return;
    }
    let drive = std::env::temp_dir().join(format!("otw-paint-alloc-{}", std::process::id()));
    std::env::set_var("OTW_DRIVE_C", &drive);
    // Start, draw a stroke (the picture's section is drawn on), end.
    std::env::set_var("OTW_INPUT", "w 2; m 120 100; d; m 160 140; u; w 2");
    std::env::set_var("OTW_IDLE_EXIT", "3");
    let vm = Vm::with_modules(vec![module("MSPAINT.EXE"), module("MFC30.DLL"), module("MFCO30.DLL"), module("MFCANS32.dll")]).expect("Paint VM must map");
    let result = vm.run().expect("Paint must run to a clean exit");
    let _ = fs::remove_dir_all(&drive);
    assert_eq!(result.exit_code, 0);
    assert!(result.api_calls > 5000, "Paint should run its full MFC startup");
    // The screen's surface (1920x1080, 4 bytes a pixel) is about 8 MiB;
    // the 8 GiB block was #336.
    let largest = LARGEST.load(Ordering::Relaxed);
    assert!(largest < 256 << 20, "the largest block OTW asked for was {largest} bytes");
}
