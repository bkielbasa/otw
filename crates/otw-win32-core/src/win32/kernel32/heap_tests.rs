//! Tests of heap, global and local blocks and moveable handles.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

#[test]
fn heap_and_global_blocks_are_the_size_the_program_asked_for() {
    // #656: GlobalSize of a 42-byte block was 48 (the heap's 16-byte
    // units), so CreateStreamOnHGlobal over it made a 48-byte stream.
    // What Windows answers, as Wine's kernel32 heap tests find.
    use crate::win32::nt6::testing::{call32, last_error, x86};
    let (ctx, mut m) = x86();
    let k = |m: &mut _, name: &str, args: &[u32]| call32(&ctx, m, "KERNEL32.dll", name, args) as u32;
    let heap = 0x1234;
    let global = k(&mut m, "GlobalAlloc", &[0, 42]);
    assert_eq!(k(&mut m, "GlobalSize", &[global]), 42);
    let local = k(&mut m, "LocalAlloc", &[0x40, 10]);
    assert_eq!(k(&mut m, "LocalSize", &[local]), 10);
    let block = k(&mut m, "HeapAlloc", &[heap, 0, 1]);
    assert_eq!(k(&mut m, "HeapSize", &[heap, 0, block]), 1);
    // A block of 0 bytes is a block of its own, of size 0.
    let empty = k(&mut m, "HeapAlloc", &[heap, 0, 0]);
    assert_ne!(empty, 0);
    assert_ne!(empty, block);
    assert_eq!(k(&mut m, "HeapSize", &[heap, 0, empty]), 0);
    let moveable = k(&mut m, "GlobalAlloc", &[0x2, 0]);
    assert_eq!(k(&mut m, "GlobalSize", &[moveable]), 0, "GMEM_MOVEABLE, 0 bytes");

    // HeapReAlloc: shrunk where it is, to the new size; grown where
    // it is while it fits in what it takes (the bytes it gains zeroed
    // with HEAP_ZERO_MEMORY), else moved with its bytes.
    let block = k(&mut m, "HeapAlloc", &[heap, 0, 20]);
    m.write_bytes(block, &[0xAA; 32]).unwrap();
    assert_eq!(k(&mut m, "HeapReAlloc", &[heap, 0, block, 5]), block);
    assert_eq!(k(&mut m, "HeapSize", &[heap, 0, block]), 5);
    assert_eq!(k(&mut m, "HeapReAlloc", &[heap, 0x8, block, 30]), block);
    assert_eq!(k(&mut m, "HeapSize", &[heap, 0, block]), 30);
    let bytes = m.read_bytes(block, 32).unwrap();
    assert_eq!(&bytes[..5], &[0xAA; 5], "kept");
    assert_eq!(&bytes[5..30], &[0; 25], "zeroed");
    assert_eq!(&bytes[30..], &[0xAA; 2], "past the block: left alone");
    // HEAP_REALLOC_IN_PLACE_ONLY that does not fit: no block, nothing
    // moved, ERROR_NOT_ENOUGH_MEMORY.
    assert_eq!(k(&mut m, "HeapReAlloc", &[heap, 0x10, block, 100]), 0);
    assert_eq!(last_error(&ctx), 8);
    assert_eq!(k(&mut m, "HeapSize", &[heap, 0, block]), 30);
    let moved = k(&mut m, "HeapReAlloc", &[heap, 0x8, block, 100]);
    assert_ne!(moved, block);
    assert_eq!(k(&mut m, "HeapSize", &[heap, 0, moved]), 100);
    assert_eq!(k(&mut m, "HeapSize", &[heap, 0, block]), u32::MAX, "the old block freed: (SIZE_T)-1, #661");
    let bytes = m.read_bytes(moved, 100).unwrap();
    assert_eq!(&bytes[..5], &[0xAA; 5]);
    assert!(bytes[5..].iter().all(|&b| b == 0), "the rest zeroed");
    // To 0 bytes: still a block, of size 0.
    let none = k(&mut m, "HeapReAlloc", &[heap, 0, moved, 0]);
    assert_ne!(none, 0);
    assert_eq!(k(&mut m, "HeapSize", &[heap, 0, none]), 0);

    // GlobalReAlloc and LocalReAlloc the same; GMEM_MODIFY changes
    // the flags only, not the size.
    assert_eq!(k(&mut m, "GlobalReAlloc", &[global, 40, 0x2]), global);
    assert_eq!(k(&mut m, "GlobalSize", &[global]), 40);
    assert_eq!(k(&mut m, "GlobalReAlloc", &[global, 1000, 0x80]), global);
    assert_eq!(k(&mut m, "GlobalSize", &[global]), 40);
    let grown = k(&mut m, "LocalReAlloc", &[local, 300, 0x42]);
    assert_eq!(k(&mut m, "LocalSize", &[grown]), 300);
    // A freed block, or none, has no size.
    assert_eq!(k(&mut m, "GlobalFree", &[global]), 0);
    assert_eq!(k(&mut m, "GlobalSize", &[global]), 0);
    assert_eq!(k(&mut m, "GlobalSize", &[0x1234_5670]), 0);
}

#[test]
fn moveable_blocks_have_handles_of_their_own_as_on_windows() {
    // #661: what Wine's kernel32 heap tests find Windows does.
    use crate::win32::nt6::testing::{call32, last_error, x86};
    let (ctx, mut m) = x86();
    let k = |m: &mut _, name: &str, args: &[u32]| call32(&ctx, m, "KERNEL32.dll", name, args) as u32;
    let set_error = |ctx: &ApiContext, e| ctx.shared.borrow_mut().last_error = e;

    // GMEM_MOVEABLE: a handle, not the pointer; GlobalLock gives the
    // pointer and counts, GlobalHandle maps it back.
    let mem = k(&mut m, "GlobalAlloc", &[0x42, 10]); // GHND
    assert_ne!(mem, 0);
    assert_eq!(mem & 7, 4, "8-aligned plus 4, as NT's handles");
    assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 0);
    assert_eq!(k(&mut m, "GlobalSize", &[mem]), 10);
    let ptr = k(&mut m, "GlobalLock", &[mem]);
    assert_ne!(ptr, 0);
    assert_ne!(ptr, mem);
    assert_eq!(m.read_u32(mem), Some(ptr), "*(void **)hMem is the data");
    assert_eq!(m.read_bytes(ptr, 10).unwrap(), vec![0; 10], "GMEM_ZEROINIT");
    assert_eq!(k(&mut m, "GlobalLock", &[mem]), ptr);
    assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 2, "locked twice");
    assert_eq!(k(&mut m, "GlobalHandle", &[ptr]), mem);
    assert_eq!(k(&mut m, "GlobalHandle", &[mem]), mem);
    assert_eq!(k(&mut m, "GlobalSize", &[ptr]), 10, "its data answers too");
    // GlobalUnlock: TRUE while still locked, FALSE and NO_ERROR once
    // not, FALSE and ERROR_NOT_LOCKED when it was not.
    assert_eq!(k(&mut m, "GlobalUnlock", &[mem]), 1);
    set_error(&ctx, 0xdead);
    assert_eq!(k(&mut m, "GlobalUnlock", &[mem]), 0);
    assert_eq!(last_error(&ctx), 0);
    assert_eq!(k(&mut m, "GlobalUnlock", &[mem]), 0);
    assert_eq!(last_error(&ctx), 158);
    assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 0);
    // An unlocked moveable block moves when it grows, keeping its handle.
    m.write_bytes(ptr, b"0123456789").unwrap();
    assert_eq!(k(&mut m, "GlobalReAlloc", &[mem, 100, 0]), mem);
    let moved = k(&mut m, "GlobalLock", &[mem]);
    assert_ne!(moved, ptr);
    assert_eq!(m.read_bytes(moved, 10).unwrap(), b"0123456789");
    assert_eq!(k(&mut m, "GlobalSize", &[mem]), 100);
    // Locked, it may grow only where it is without GMEM_MOVEABLE.
    assert_eq!(k(&mut m, "GlobalReAlloc", &[mem, 1000, 0]), 0);
    assert_eq!(last_error(&ctx), 8);
    assert_eq!(k(&mut m, "GlobalReAlloc", &[mem, 1000, 0x2]), mem);
    assert_eq!(k(&mut m, "GlobalSize", &[mem]), 1000);
    // GlobalFree of its pointer is refused; of its handle, frees it.
    let data = k(&mut m, "GlobalLock", &[mem]);
    assert_eq!(k(&mut m, "GlobalFree", &[data]), data);
    assert_eq!(last_error(&ctx), 6);
    assert_eq!(k(&mut m, "GlobalFree", &[mem]), 0, "locked too");
    assert_eq!(k(&mut m, "GlobalFree", &[mem]), mem, "twice: no block");
    assert_eq!(last_error(&ctx), 6);
    assert_eq!(k(&mut m, "GlobalSize", &[mem]), 0);

    // 0 bytes moveable: discarded. GlobalLock NULL with ERROR_DISCARDED;
    // GlobalReAlloc gives it data again.
    let mem = k(&mut m, "GlobalAlloc", &[0x2, 0]);
    assert_ne!(mem, 0);
    assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 0x4000, "GMEM_DISCARDED");
    assert_eq!(k(&mut m, "GlobalSize", &[mem]), 0);
    assert_eq!(k(&mut m, "GlobalLock", &[mem]), 0);
    assert_eq!(last_error(&ctx), 157);
    assert_eq!(m.read_u32(mem), Some(0));
    assert_eq!(k(&mut m, "GlobalReAlloc", &[mem, 20, 0x2]), mem);
    assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 0);
    assert_eq!(k(&mut m, "GlobalSize", &[mem]), 20);
    assert_ne!(k(&mut m, "GlobalLock", &[mem]), 0);
    // Locked, it cannot be discarded; unlocked, with GMEM_MOVEABLE, it can.
    assert_eq!(k(&mut m, "GlobalReAlloc", &[mem, 0, 0x2]), 0);
    k(&mut m, "GlobalUnlock", &[mem]);
    assert_eq!(k(&mut m, "GlobalReAlloc", &[mem, 0, 0]), 0, "not without GMEM_MOVEABLE");
    assert_eq!(last_error(&ctx), 87);
    assert_eq!(k(&mut m, "GlobalReAlloc", &[mem, 0, 0x2]), mem);
    assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 0x4000);
    assert_eq!(k(&mut m, "GlobalFree", &[mem]), 0);
    // GMEM_DISCARDABLE shows in the flags (LMEM_DISCARDABLE for Local).
    let mem = k(&mut m, "GlobalAlloc", &[0x102, 0]);
    assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 0x4100);
    let local = k(&mut m, "LocalAlloc", &[0xF02, 4]);
    assert_eq!(k(&mut m, "LocalFlags", &[local]), 0xF00);
    assert_eq!(k(&mut m, "LocalSize", &[local]), 4);
    // GMEM_MODIFY | GMEM_DISCARDABLE makes a moveable block discardable.
    let mem = k(&mut m, "GlobalAlloc", &[0x2, 8]);
    assert_eq!(k(&mut m, "GlobalReAlloc", &[mem, 0, 0x180]), mem);
    assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 0x100);

    // A fixed block: its own pointer and handle, never locked.
    let fixed = k(&mut m, "GlobalAlloc", &[0, 20]);
    assert_eq!(k(&mut m, "GlobalLock", &[fixed]), fixed);
    assert_eq!(k(&mut m, "GlobalHandle", &[fixed]), fixed);
    assert_eq!(k(&mut m, "GlobalFlags", &[fixed]), 0);
    assert_eq!(k(&mut m, "GlobalUnlock", &[fixed]), 1, "GlobalUnlock of a fixed block: TRUE");
    assert_eq!(k(&mut m, "LocalUnlock", &[fixed]), 0, "LocalUnlock: FALSE");
    assert_eq!(last_error(&ctx), 158);
    // GlobalAlloc's fixed block of 0 bytes is 1 (LocalAlloc's 0).
    let one = k(&mut m, "GlobalAlloc", &[0, 0]);
    assert_eq!(k(&mut m, "GlobalSize", &[one]), 1);
    let none = k(&mut m, "LocalAlloc", &[0, 0]);
    assert_eq!(k(&mut m, "LocalSize", &[none]), 0);
    // It grows where it is, but moves only with GMEM_MOVEABLE.
    assert_eq!(k(&mut m, "GlobalReAlloc", &[fixed, 32, 0]), fixed, "fits in its 32 bytes");
    assert_eq!(k(&mut m, "GlobalReAlloc", &[fixed, 33, 0]), 0, "GMEM_FIXED block doesn't allow resize");
    assert_eq!(last_error(&ctx), 8);
    assert_eq!(k(&mut m, "GlobalSize", &[fixed]), 32, "unchanged");
    let grown = k(&mut m, "GlobalReAlloc", &[fixed, 300, 0x2]);
    assert_ne!(grown, 0);
    assert_ne!(grown, fixed);
    assert_eq!(k(&mut m, "GlobalSize", &[grown]), 300);
    assert_eq!(k(&mut m, "GlobalReAlloc", &[grown, 10, 0x100]), 0, "GMEM_DISCARDABLE of a fixed block");
    assert_eq!(last_error(&ctx), 87);
    // GMEM_MODIFY | GMEM_MOVEABLE makes it moveable: a handle for it.
    let handle = k(&mut m, "GlobalReAlloc", &[grown, 0, 0x82]);
    assert_ne!(handle, grown);
    assert_eq!(k(&mut m, "GlobalLock", &[handle]), grown);
    assert_eq!(k(&mut m, "GlobalHandle", &[grown]), handle);
    assert_eq!(k(&mut m, "GlobalSize", &[handle]), 300);

    // What is no block: GlobalReAlloc and GlobalHandle fail with
    // ERROR_INVALID_HANDLE; HeapSize is (SIZE_T)-1.
    assert_eq!(k(&mut m, "GlobalReAlloc", &[0x1234_5670, 10, 0x2]), 0);
    assert_eq!(last_error(&ctx), 6);
    assert_eq!(k(&mut m, "GlobalHandle", &[0x1234_5670]), 0);
    assert_eq!(last_error(&ctx), 6);
    assert_eq!(k(&mut m, "HeapSize", &[0x1234, 0, 0x1234_5670]), u32::MAX);
    // A moveable block's data is no block of the heap's: HeapFree
    // leaves it.
    let mem = k(&mut m, "LocalAlloc", &[0x2, 16]);
    let data = k(&mut m, "LocalLock", &[mem]);
    k(&mut m, "HeapFree", &[0x1234, 0, data]);
    assert_eq!(k(&mut m, "LocalSize", &[mem]), 16);
    assert_eq!(k(&mut m, "LocalFree", &[mem]), 0);
}

#[test]
fn the_subsystem_reads_a_moveable_hglobal_where_its_handle_says() {
    // #661: the clipboard, a stream on an HGLOBAL and an edit
    // control's EM_SETHANDLE take GMEM_MOVEABLE handles programs give
    // them; GlobalFree of either kind frees it.
    use crate::win32::nt6::testing::{call32, x86};
    let (ctx, mut m) = x86();
    let k = |m: &mut _, name: &str, args: &[u32]| call32(&ctx, m, "KERNEL32.dll", name, args) as u32;
    let mem = k(&mut m, "GlobalAlloc", &[0x2002, 6]); // GMEM_MOVEABLE | GMEM_DDESHARE
    assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 0x2000, "GMEM_DDESHARE");
    let ptr = k(&mut m, "GlobalLock", &[mem]);
    m.write_bytes(ptr, b"hello\0").unwrap();
    k(&mut m, "GlobalUnlock", &[mem]);
    let heap = ctx.shared.borrow().heap.same();
    assert_eq!(heap.global_data(mem), Some((ptr, 6)));
    let fixed = k(&mut m, "GlobalAlloc", &[0, 3]);
    assert_eq!(heap.global_data(fixed), Some((fixed, 3)));
    assert_eq!(heap.global_data(ptr), None, "a moveable block's data is not an HGLOBAL");
    assert!(!heap.global_free(ptr));
    assert!(heap.global_free(mem));
    assert_eq!(heap.size_of(ptr), None, "its data freed");
    assert_eq!(heap.global_data(mem), None);
    assert!(heap.global_free(fixed));
    assert!(!heap.global_free(fixed));
}
