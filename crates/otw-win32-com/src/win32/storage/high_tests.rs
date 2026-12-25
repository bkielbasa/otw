//! A 64-bit program's buffers, names, structures, out pointers and objects above 4 GiB reach the storage objects whole (#1689).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::Args;
use crate::win32::nt6::testing::{wide, High};
use crate::win32::nt6::typeinfo::{read_ptr, wide_at};
use crate::win32::{ApiContext, GuestMemory};

/// The program's heap above 4 GiB; the low half of its addresses is
/// nothing of OTW's (and must stay untouched).
const H: u64 = 0x2_F000_0000;
const OUT: u64 = H + 0x100;
const DONE: u64 = H + 0x200;
const BUF: u64 = H + 0x1000;
const READ: u64 = H + 0x2000;
const NAME: u64 = H + 0x3000;
const STAT: u64 = H + 0x4000;
const CLSID: u64 = H + 0x5000;
/// The program's own objects (an IStream, an IStorage, an ILockBytes),
/// their vtables after them, their methods' code at METHODS + 0x10 * slot.
const THEIRS: u64 = H + 0x6000;
const METHODS: u64 = 0x7100_0000;

fn program() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

/// `name` called as a 64-bit program makes the call.
fn ole(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = crate::win32::x64::call(ctx, m, "ole32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    u64::from(outcome.unwrap_or_else(|| panic!("{name}: not handled")).value)
}

fn u32_at(m: &mut High, at: u64) -> u32 {
    u32::from_le_bytes(m.read_bytes_at(at, 4).unwrap().try_into().unwrap())
}

/// The program's object at `object` with `slots` methods.
fn theirs(m: &mut High, object: u64, slots: u64) {
    let methods: Vec<u64> = (0..slots).map(|slot| METHODS + 0x10 * slot).collect();
    m.object(object, object + 0x100, &methods);
}

/// The calls into `object`'s method `slot`.
fn called(calls: &[(u64, Vec<u64>)], object: u64, slot: u64) -> Vec<Vec<u64>> {
    calls.iter().filter(|(at, args)| *at == METHODS + 0x10 * slot && args.first() == Some(&object)).map(|(_, args)| args.clone()).collect()
}

#[test]
fn a_64_bit_programs_stream_buffers_and_outs_above_4_gib_are_used_whole() {
    let (ctx, mut m) = program();
    let _ = m.write_bytes_at(OUT, &[0xAA; 8]);
    assert_eq!(ole(&ctx, &mut m, "CreateStreamOnHGlobal", &[0, 1, OUT]), 0);
    let stream = read_ptr(&mut m, OUT);
    assert!(stream != 0 && stream < 1 << 32, "the stream, 8 bytes: {stream:#x}");
    let _ = m.write_bytes_at(BUF, b"high bytes");
    assert_eq!(ole(&ctx, &mut m, "Stm_Write", &[stream, BUF, 10, DONE]), 0);
    assert_eq!(u32_at(&mut m, DONE), 10);
    // Seek: its offset one 64-bit argument, the new position 8 bytes at
    // the whole address.
    let _ = m.write_bytes_at(OUT + 8, &[0xAA; 8]);
    assert_eq!(ole(&ctx, &mut m, "Stm_Seek", &[stream, 2, 0, OUT + 8]), 0);
    assert_eq!(read_ptr(&mut m, OUT + 8), 2);
    assert_eq!(ole(&ctx, &mut m, "Stm_Read", &[stream, READ, 0x100, DONE]), 0);
    assert_eq!(m.read_bytes_at(READ, 8), Some(b"gh bytes".to_vec()));
    assert_eq!(u32_at(&mut m, DONE), 8);
    // Stat (STATFLAG_NONAME): cbSize after the name pointer and the type.
    assert_eq!(ole(&ctx, &mut m, "Stm_Stat", &[stream, STAT, 1]), 0);
    assert_eq!(read_ptr(&mut m, STAT + 16), 10);
    // Clone: the pointer out whole.
    assert_eq!(ole(&ctx, &mut m, "Stm_Clone", &[stream, OUT + 16]), 0);
    let clone = read_ptr(&mut m, OUT + 16);
    assert!(clone != 0 && clone < 1 << 32, "{clone:#x}");
    // CopyTo the program's stream above 4 GiB: its Write called through
    // its whole vtable, the counts read and written whole.
    theirs(&mut m, THEIRS, 5);
    assert_eq!(ole(&ctx, &mut m, "Stm_Seek", &[stream, 0, 0, 0]), 0);
    let _ = m.take_calls();
    assert_eq!(ole(&ctx, &mut m, "Stm_CopyTo", &[stream, THEIRS, 4, OUT + 24, OUT + 32]), 0);
    let writes = called(&m.take_calls(), THEIRS, 4);
    assert_eq!(writes.len(), 1, "IStream::Write of the program's");
    assert_eq!(writes[0][2], 4);
    assert_eq!((read_ptr(&mut m, OUT + 24), read_ptr(&mut m, OUT + 32)), (4, 4));
    assert_eq!(m.read_bytes(H as u32, 0x6000), Some(vec![0; 0x6000]), "nothing at the low halves");
}

#[test]
fn a_64_bit_programs_names_clsids_and_statstgs_above_4_gib_reach_a_storage_whole() {
    let (ctx, mut m) = program();
    assert_eq!(ole(&ctx, &mut m, "StgCreateDocfile", &[0, 0x1012, 0, OUT]), 0);
    let storage = read_ptr(&mut m, OUT);
    assert!(storage != 0 && storage < 1 << 32, "{storage:#x}");
    let _ = m.write_bytes_at(NAME, &wide("Data"));
    let _ = m.write_bytes_at(OUT + 8, &[0xAA; 8]);
    assert_eq!(ole(&ctx, &mut m, "Stg_CreateStream", &[storage, NAME, 0x1012, 0, 0, OUT + 8]), 0);
    let inner = read_ptr(&mut m, OUT + 8);
    assert!(inner != 0 && inner < 1 << 32, "{inner:#x}");
    assert_eq!(ole(&ctx, &mut m, "Stm_Release", &[inner]), 0);
    let _ = m.write_bytes_at(CLSID, &[7; 16]);
    assert_eq!(ole(&ctx, &mut m, "Stg_SetClass", &[storage, CLSID]), 0);
    assert_eq!(ole(&ctx, &mut m, "ReadClassStg", &[storage, CLSID + 16]), 0);
    assert_eq!(m.read_bytes_at(CLSID + 16, 16), Some(vec![7; 16]));
    // Its STATSTG (80 bytes in a 64-bit process) at the whole address.
    assert_eq!(ole(&ctx, &mut m, "Stg_Stat", &[storage, STAT, 1]), 0);
    assert_eq!(m.read_bytes_at(STAT + 56, 16), Some(vec![7; 16]), "the CLSID");
    // An enumerator, and its STATSTGs and count at whole addresses.
    assert_eq!(ole(&ctx, &mut m, "Stg_EnumElements", &[storage, 0, 0, 0, OUT + 16]), 0);
    let enumerator = read_ptr(&mut m, OUT + 16);
    assert_eq!(ole(&ctx, &mut m, "Sen_Next", &[enumerator, 1, STAT + 0x100, DONE]), 0);
    assert_eq!(u32_at(&mut m, DONE), 1);
    let name = read_ptr(&mut m, STAT + 0x100);
    assert_eq!(wide_at(&mut m, name), "Data");
    // Renamed and destroyed by names above 4 GiB.
    let _ = m.write_bytes_at(NAME + 0x100, &wide("Moved"));
    assert_eq!(ole(&ctx, &mut m, "Stg_RenameElement", &[storage, NAME, NAME + 0x100]), 0);
    assert_eq!(ole(&ctx, &mut m, "Stg_OpenStream", &[storage, NAME + 0x100, 0, 0x10, 0, OUT + 24]), 0);
    let opened = read_ptr(&mut m, OUT + 24);
    assert_eq!(ole(&ctx, &mut m, "Stm_Release", &[opened]), 0);
    assert_eq!(ole(&ctx, &mut m, "Stg_DestroyElement", &[storage, NAME + 0x100]), 0);
    // CopyTo the program's IStorage above 4 GiB: called through its whole
    // vtable (SetClass, slot 15), not taken for one of OTW's.
    theirs(&mut m, THEIRS, 18);
    let _ = m.take_calls();
    assert_eq!(ole(&ctx, &mut m, "Stg_CopyTo", &[storage, 0, 0, 0, THEIRS]), 0);
    assert_eq!(called(&m.take_calls(), THEIRS, 15).len(), 1, "IStorage::SetClass of the program's");
    assert_eq!(m.read_bytes(H as u32, 0x6000), Some(vec![0; 0x6000]), "nothing at the low halves");
}

#[test]
fn a_64_bit_programs_lock_bytes_above_4_gib_are_kept_and_called_whole() {
    let (ctx, mut m) = program();
    // OTW's lock bytes: ReadAt and WriteAt (a 64-bit offset by value)
    // with the program's buffers and counts above 4 GiB.
    assert_eq!(ole(&ctx, &mut m, "CreateILockBytesOnHGlobal", &[0, 1, OUT]), 0);
    let lockbytes = read_ptr(&mut m, OUT);
    let _ = m.write_bytes_at(BUF, b"lock bytes");
    assert_eq!(ole(&ctx, &mut m, "Lkb_WriteAt", &[lockbytes, 0, BUF, 10, DONE]), 0);
    assert_eq!(u32_at(&mut m, DONE), 10);
    assert_eq!(ole(&ctx, &mut m, "Lkb_ReadAt", &[lockbytes, 5, READ, 0x100, DONE]), 0);
    assert_eq!(m.read_bytes_at(READ, 5), Some(b"bytes".to_vec()));
    assert_eq!(u32_at(&mut m, DONE), 5);
    assert_eq!(ole(&ctx, &mut m, "Lkb_Stat", &[lockbytes, STAT, 1]), 0);
    assert_eq!(read_ptr(&mut m, STAT + 16), 10);
    // The program's ILockBytes above 4 GiB: kept whole by the storage
    // made on it, its AddRef, WriteAt, SetSize and Release called there.
    theirs(&mut m, THEIRS, 10);
    let _ = m.take_calls();
    let _ = m.write_bytes_at(OUT + 8, &[0xAA; 8]);
    assert_eq!(ole(&ctx, &mut m, "StgCreateDocfileOnILockBytes", &[THEIRS, 0x1012, 0, OUT + 8]), 0);
    let storage = read_ptr(&mut m, OUT + 8);
    assert!(storage != 0 && storage < 1 << 32, "the storage, 8 bytes: {storage:#x}");
    let calls = m.take_calls();
    assert_eq!(called(&calls, THEIRS, 1).len(), 1, "AddRef");
    let writes = called(&calls, THEIRS, 4);
    assert_eq!(writes.len(), 1, "WriteAt");
    // (WriteAt(this, offset, buffer, count, &done): the offset one
    // argument, the compound file's 512-byte header and more.)
    assert_eq!(writes[0][1], 0);
    assert!(writes[0][3] >= 512, "{:#x}", writes[0][3]);
    assert_eq!(called(&calls, THEIRS, 6).len(), 1, "SetSize");
    assert_eq!(ole(&ctx, &mut m, "Stg_Release", &[storage]), 0);
    assert_eq!(called(&m.take_calls(), THEIRS, 2).len(), 1, "Release");
    assert_eq!(m.read_bytes(H as u32, 0x6000), Some(vec![0; 0x6000]), "nothing at the low halves");
}

/// GetHGlobalFromStream of a program's own stream above 4 GiB whose low
/// half is one of OTW's streams (Round 18 of #2028): none of OTW's, so
/// E_INVALIDARG, not that stream's HGLOBAL.
#[test]
fn a_stream_above_4_gib_has_no_hglobal_of_otws() {
    let (ctx, mut m) = program();
    assert_eq!(ole(&ctx, &mut m, "CreateStreamOnHGlobal", &[0, 1, OUT]), 0);
    let stream = read_ptr(&mut m, OUT);
    assert!(stream != 0 && stream < 1 << 32);
    assert_eq!(ole(&ctx, &mut m, "GetHGlobalFromStream", &[stream, OUT + 8]), 0);
    assert_ne!(read_ptr(&mut m, OUT + 8), 0, "its own HGLOBAL");
    let _ = m.write_bytes_at(OUT + 16, &[0xAA; 8]);
    assert_eq!(ole(&ctx, &mut m, "GetHGlobalFromStream", &[(1 << 32) | stream, OUT + 16]), 0x8007_0057);
    assert_eq!(read_ptr(&mut m, OUT + 16), 0, "no HGLOBAL");
}
