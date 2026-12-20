//! Streams and lock bytes on a program's HGLOBAL (#672), for 32- and 64-bit programs, as ole32's hglobalstream and memlockbytes keep them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::GuestMemory;
use super::test_helpers::*;

#[test]
fn a_stream_lives_in_the_programs_hglobal_and_gives_the_same_handle_back() {
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        // A moveable block of the program's with "abcd".
        let handle = k32(ctx, m, x64, "GlobalAlloc", &[0x2, 4]);
        let data = k32(ctx, m, x64, "GlobalLock", &[handle]);
        m.write_bytes(data as u32, b"abcd").unwrap();
        k32(ctx, m, x64, "GlobalUnlock", &[handle]);
        assert_eq!(ole(ctx, m, x64, "CreateStreamOnHGlobal", &[handle, 1, OUT]), S_OK);
        let stream = out(m);

        // The same handle each time, not a new copy (which leaked).
        assert_eq!(hglobal(ctx, m, x64, "GetHGlobalFromStream", stream), handle, "x64 {x64}");
        assert_eq!(hglobal(ctx, m, x64, "GetHGlobalFromStream", stream), handle);

        // What the stream writes is in the block ...
        assert_eq!(write(ctx, m, x64, stream, b"XY"), S_OK);
        assert_eq!(block(ctx, m, x64, handle), b"XYcd");
        // ... and what the program writes in the block, the stream reads.
        let data = k32(ctx, m, x64, "GlobalLock", &[handle]);
        m.write_bytes(data as u32 + 3, b"Q").unwrap();
        k32(ctx, m, x64, "GlobalUnlock", &[handle]);
        seek(ctx, m, x64, stream, 0, 0);
        assert_eq!(read(ctx, m, x64, stream, 4), (S_OK, b"XYcQ".to_vec()));

        // Writing past its end grows the block (GlobalReAlloc): the
        // same handle, the bytes kept.
        seek(ctx, m, x64, stream, 0, 2);
        assert_eq!(write(ctx, m, x64, stream, b"123456"), S_OK);
        assert_eq!(m.read_u32(COUNT as u32), Some(6));
        assert_eq!(hglobal(ctx, m, x64, "GetHGlobalFromStream", stream), handle);
        assert_eq!(block(ctx, m, x64, handle), b"XYcQ123456");
        // A read past its end: what there is, S_OK (as ole32's).
        seek(ctx, m, x64, stream, 8, 0);
        assert_eq!(read(ctx, m, x64, stream, 10), (S_OK, b"56".to_vec()));

        // SetSize resizes the block.
        assert_eq!(ole(ctx, m, x64, "Stm_SetSize", &[stream, 2]), S_OK);
        assert_eq!(k32(ctx, m, x64, "GlobalSize", &[handle]), 2);
        assert_eq!(ole(ctx, m, x64, "Stm_SetSize", &[stream, 1 << 32]), 0x8003_0001, "past 4 GiB");

        // A clone shares the block; the last Release frees it
        // (fDeleteOnRelease), not the first.
        assert_eq!(ole(ctx, m, x64, "Stm_Clone", &[stream, OUT]), S_OK);
        let clone = out(m);
        assert_eq!(hglobal(ctx, m, x64, "GetHGlobalFromStream", clone), handle);
        seek(ctx, m, x64, clone, 0, 2);
        assert_eq!(write(ctx, m, x64, clone, b"!"), S_OK);
        assert_eq!(block(ctx, m, x64, handle), b"XY!");
        assert_eq!(ole(ctx, m, x64, "Stm_AddRef", &[stream]), 2);
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 1);
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 0);
        assert_eq!(k32(ctx, m, x64, "GlobalSize", &[handle]), 3, "still the clone's");
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[clone]), 0);
        assert_eq!(k32(ctx, m, x64, "GlobalSize", &[handle]), 0, "freed");
        assert!(ctx.shared.borrow().heap.moveable(handle as u32).is_none(), "the handle freed too");
    }
}

#[test]
fn a_stream_on_no_hglobal_makes_a_moveable_block_the_program_keeps() {
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        // CreateStreamOnHGlobal(NULL, FALSE, &stream): a moveable block
        // of 0 bytes, the stream's.
        assert_eq!(ole(ctx, m, x64, "CreateStreamOnHGlobal", &[0, 0, OUT]), S_OK);
        let stream = out(m);
        let handle = hglobal(ctx, m, x64, "GetHGlobalFromStream", stream);
        assert!(ctx.shared.borrow().heap.moveable(handle as u32).is_some(), "x64 {x64}: a moveable block");
        assert_eq!(k32(ctx, m, x64, "GlobalSize", &[handle]), 0);
        assert_eq!(write(ctx, m, x64, stream, b"hello"), S_OK);
        assert_eq!(hglobal(ctx, m, x64, "GetHGlobalFromStream", stream), handle, "the same handle as it grows");
        assert_ne!(k32(ctx, m, x64, "GlobalLock", &[handle]), handle, "its data is not at its handle");
        k32(ctx, m, x64, "GlobalUnlock", &[handle]);
        assert_eq!(block(ctx, m, x64, handle), b"hello");
        // Not fDeleteOnRelease: the block outlives the stream, the
        // program frees it.
        assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 0);
        assert_eq!(block(ctx, m, x64, handle), b"hello");
        assert_eq!(k32(ctx, m, x64, "GlobalFree", &[handle]), 0);

        // A fixed block (the documentation asks for a moveable one;
        // programs give fixed ones too) grows by moving: the stream
        // keeps the new block, with the bytes.
        let fixed = k32(ctx, m, x64, "GlobalAlloc", &[0, 2]);
        m.write_bytes(fixed as u32, b"ok").unwrap();
        assert_eq!(ole(ctx, m, x64, "CreateStreamOnHGlobal", &[fixed, 0, OUT]), S_OK);
        let stream = out(m);
        seek(ctx, m, x64, stream, 0, 2);
        assert_eq!(write(ctx, m, x64, stream, &[b'.'; 100]), S_OK);
        let grown = hglobal(ctx, m, x64, "GetHGlobalFromStream", stream);
        assert_eq!(&block(ctx, m, x64, grown)[..4], b"ok..");
        assert_eq!(k32(ctx, m, x64, "GlobalSize", &[grown]), 102);
    }
}

#[test]
fn get_hglobal_from_stream_refuses_what_is_on_no_hglobal() {
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        // A storage's stream is in no HGLOBAL.
        assert_eq!(ole(ctx, m, x64, "StgCreateDocfile", &[0, 0x1012, 0, OUT]), S_OK);
        let storage = out(m);
        m.write_bytes(BUFFER as u32, &crate::win32::nt6::testing::wide("S")).unwrap();
        assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[storage, BUFFER, 0x1012, 0, 0, OUT]), S_OK);
        let stream = out(m);
        m.write_ptr(OUT as u32, 0x77).unwrap();
        assert_eq!(ole(ctx, m, x64, "GetHGlobalFromStream", &[stream, OUT]), E_INVALIDARG, "x64 {x64}");
        assert_eq!(out(m), 0);
        assert_eq!(ole(ctx, m, x64, "GetHGlobalFromStream", &[0x5000, OUT]), E_INVALIDARG, "no stream");
        assert_eq!(ole(ctx, m, x64, "CreateStreamOnHGlobal", &[0, 1, 0]), E_INVALIDARG, "nowhere to put it");
        assert_eq!(ole(ctx, m, x64, "CreateStreamOnHGlobal", &[0, 1, OUT]), S_OK);
        let stream = out(m);
        assert_eq!(ole(ctx, m, x64, "GetHGlobalFromStream", &[stream, 0]), E_INVALIDARG, "nowhere to put the handle");
    }
}

#[test]
fn lock_bytes_live_in_the_hglobal_too() {
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let m = &mut m;
        assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[0, 1, OUT]), S_OK);
        let lockbytes = out(m);
        let handle = hglobal(ctx, m, x64, "GetHGlobalFromILockBytes", lockbytes);
        assert!(ctx.shared.borrow().heap.moveable(handle as u32).is_some(), "x64 {x64}: a moveable block");
        // WriteAt past its end grows the block; ReadAt reads it.
        m.write_bytes(BUFFER as u32, b"zz").unwrap();
        assert_eq!(ole(ctx, m, x64, "Lkb_WriteAt", &[lockbytes, 4, BUFFER, 2, COUNT]), S_OK);
        assert_eq!(m.read_u32(COUNT as u32), Some(2));
        assert_eq!(hglobal(ctx, m, x64, "GetHGlobalFromILockBytes", lockbytes), handle);
        assert_eq!(k32(ctx, m, x64, "GlobalSize", &[handle]), 6);
        assert_eq!(&block(ctx, m, x64, handle)[4..], b"zz");
        let data = k32(ctx, m, x64, "GlobalLock", &[handle]);
        m.write_bytes(data as u32, b"ab").unwrap();
        k32(ctx, m, x64, "GlobalUnlock", &[handle]);
        assert_eq!(ole(ctx, m, x64, "Lkb_ReadAt", &[lockbytes, 0, BUFFER, 10, COUNT]), S_OK);
        assert_eq!(m.read_u32(COUNT as u32), Some(6));
        assert_eq!(&m.read_bytes(BUFFER as u32, 2).unwrap(), b"ab");
        assert_eq!(ole(ctx, m, x64, "Lkb_SetSize", &[lockbytes, 3]), S_OK);
        assert_eq!(k32(ctx, m, x64, "GlobalSize", &[handle]), 3);
        // A QueryInterface counts; the last Release frees the block.
        assert_eq!(ole(ctx, m, x64, "Lkb_QueryInterface", &[lockbytes, BUFFER, OUT]), S_OK);
        assert_eq!(out(m), lockbytes);
        assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 1);
        assert_eq!(k32(ctx, m, x64, "GlobalSize", &[handle]), 3);
        assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 0);
        assert!(ctx.shared.borrow().heap.moveable(handle as u32).is_none(), "freed");

        // Over the program's block: its bytes, its handle back.
        let given = k32(ctx, m, x64, "GlobalAlloc", &[0x2, 3]);
        let data = k32(ctx, m, x64, "GlobalLock", &[given]);
        m.write_bytes(data as u32, b"xyz").unwrap();
        k32(ctx, m, x64, "GlobalUnlock", &[given]);
        assert_eq!(ole(ctx, m, x64, "CreateILockBytesOnHGlobal", &[given, 0, OUT]), S_OK);
        let lockbytes = out(m);
        assert_eq!(hglobal(ctx, m, x64, "GetHGlobalFromILockBytes", lockbytes), given);
        assert_eq!(ole(ctx, m, x64, "Lkb_ReadAt", &[lockbytes, 1, BUFFER, 10, COUNT]), S_OK);
        let count = m.read_u32(COUNT as u32).unwrap();
        assert_eq!(m.read_bytes(BUFFER as u32, count as usize).unwrap(), b"yz");
        assert_eq!(ole(ctx, m, x64, "Lkb_Release", &[lockbytes]), 0);
        assert_eq!(block(ctx, m, x64, given), b"xyz", "not fDeleteOnRelease: the program's still");
    }
}
