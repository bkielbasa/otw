//! RPCRT4 takes a 64-bit program's pointers whole (#2028): UuidCreate and
//! UuidCreateSequential wrote the UUID at its out's low half, UuidToString
//! read the UUID there and wrote 4 bytes of the string's pointer (its out
//! is pointer-sized), the QueryInterface stubs cleared their out there,
//! and NdrOleFree of a pointer above 4 GiB freed the heap's block at its
//! low half. Every pointer is at 0x8_0000_0000 or above; nothing lands in
//! the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

/// `name` called as a 64-bit program calls it: the narrow arguments, the
/// whole ones in flight.
fn call(ctx: &ApiContext, m: &mut High, name: &str, whole: &[u64]) -> u32 {
    let narrow: Vec<u32> = whole.iter().map(|&value| value as u32).collect();
    crate::win32::x64::as_call(ctx, whole, || dispatch(ctx, m, name, &narrow)).unwrap_or_else(|| panic!("{name} not handled")).value
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn uuids_are_made_and_named_whole() {
    let (ctx, mut m) = x64();
    let uuid = HEAP;
    assert_eq!(call(&ctx, &mut m, "UuidCreate", &[uuid]), S_OK);
    let bytes = m.read_bytes_at(uuid, 16).unwrap();
    assert_eq!((bytes[7] & 0xF0, bytes[8] & 0xC0), (0x40, 0x80), "version 4, the variant: {bytes:x?}");
    let sequential = HEAP + 0x100;
    assert_eq!(call(&ctx, &mut m, "UuidCreateSequential", &[sequential]), RPC_S_UUID_LOCAL_ONLY);
    assert_eq!(m.read_bytes_at(sequential + 7, 1).unwrap()[0] & 0xF0, 0x10, "version 1");
    // A known UUID's text, its pointer 8 bytes.
    let known = HEAP + 0x200;
    m.write_bytes_at(known, &[0x78, 0x56, 0x34, 0x12, 0x34, 0x12, 0x78, 0x56, 0x90, 0xAB, 0xCD, 0xEF, 0x01, 0x23, 0x45, 0x67]).unwrap();
    let out = HEAP + 0x300;
    m.write_u64_at(out, u64::MAX).unwrap();
    assert_eq!(call(&ctx, &mut m, "UuidToStringA", &[known, out]), S_OK);
    let text = m.read_u64_at(out).unwrap();
    assert!(text != 0 && text < 1 << 32, "the string's pointer, whole: {text:#x}");
    let bytes = m.read_bytes_at(text, 36).unwrap();
    assert_eq!(String::from_utf8(bytes).unwrap(), "12345678-1234-5678-90ab-cdef01234567");
    low_half_untouched(&m);
}

#[test]
fn query_interface_stubs_clear_their_out_whole_and_ole_free_leaves_low_blocks() {
    let (ctx, mut m) = x64();
    let out = HEAP + 0x10;
    m.write_u64_at(out, u64::MAX).unwrap();
    assert_eq!(call(&ctx, &mut m, "IUnknown_QueryInterface_Proxy", &[HEAP + 0x100, HEAP + 0x200, out]), 0x8000_4002);
    assert_eq!(m.read_u64_at(out), Some(0));
    m.write_u64_at(out, u64::MAX).unwrap();
    assert_eq!(call(&ctx, &mut m, "CStdStubBuffer_DebugServerQueryInterface", &[HEAP + 0x100, out]), 0x8000_4005);
    assert_eq!(m.read_u64_at(out), Some(0));
    // A block of OTW's heap, and a pointer above 4 GiB with its low half.
    let block = call(&ctx, &mut m, "NdrOleAllocate", &[32]);
    assert_ne!(block, 0);
    call(&ctx, &mut m, "NdrOleFree", &[(1 << 33) | u64::from(block)]);
    assert!(ctx.shared.borrow().heap.size_of(block).is_some(), "the low block is still there");
    call(&ctx, &mut m, "NdrOleFree", &[u64::from(block)]);
    assert!(ctx.shared.borrow().heap.size_of(block).is_none());
    low_half_untouched(&m);
}

/// A 64-bit proxy DLL's ProxyFileInfo list above 4 GiB (Round 18 of
/// #2028): the list, the stubs, their IIDs and names were read at the low
/// halves. Read whole, it names the same interfaces as one below.
#[test]
fn a_proxy_file_list_above_4_gib_is_read_whole() {
    fn list_at(m: &mut High, base: u64) -> u64 {
        m.write_bytes_at(base + 0x100, &[0x78, 0x56, 0x34, 0x12, 0x34, 0x12, 0x78, 0x56, 0x90, 0xAB, 0xCD, 0xEF, 0x01, 0x23, 0x45, 0x67]).unwrap();
        m.write_bytes_at(base + 0x200, b"IAccessibleA\0").unwrap();
        // The stub vtable (&IID, server info, dispatch count), its list,
        // the names' list, the ProxyFileInfo and the list of files.
        m.write_u64_at(base + 0x300, base + 0x100).unwrap();
        m.write_u32_at(base + 0x310, 7).unwrap();
        m.write_u64_at(base + 0x400, base + 0x300).unwrap();
        m.write_u64_at(base + 0x440, base + 0x200).unwrap();
        m.write_u64_at(base + 0x508, base + 0x400).unwrap();
        m.write_u64_at(base + 0x510, base + 0x440).unwrap();
        m.write_bytes_at(base + 0x528, &1u16.to_le_bytes()).unwrap();
        m.write_u64_at(base + 0x600, base + 0x500).unwrap();
        base + 0x600
    }
    let (_, mut m) = x64();
    let low_list = list_at(&mut m, 0x0010_0000);
    let low = read_proxy_files(&mut m, low_list, 0);
    let (_, mut m) = x64();
    let high_list = list_at(&mut m, HEAP);
    let high = read_proxy_files(&mut m, high_list, 0);
    assert_eq!(high.interfaces, low.interfaces);
    assert_eq!(low.interfaces, [("{12345678-1234-5678-90AB-CDEF01234567}".to_string(), "IAccessibleA".to_string(), 7)]);
    assert_eq!(high.clsid, low.clsid);
    low_half_untouched(&m);
}
