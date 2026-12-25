//! OLE32's GUID text and task memory of a 64-bit program whose GUIDs and
//! buffers are above 4 GiB (Round 18 of #2028): StringFromGUID2 read its
//! GUID and wrote its text at the low halves; CoTaskMemFree and
//! CoTaskMemRealloc given a pointer above 4 GiB freed or moved the heap's
//! block at its low half.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory};

const LOW: u64 = 0x0010_0000;
const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "OLE32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn guid_text(base: u64) -> (u64, Vec<u8>, High) {
    let (ctx, mut m) = x64();
    let (guid, text) = (base + 0x100, base + 0x200);
    m.write_bytes_at(guid, &[0x78, 0x56, 0x34, 0x12, 0xBC, 0x9A, 0xF0, 0xDE, 1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
    let length = call(&ctx, &mut m, "StringFromGUID2", &[guid, text, 64]);
    let bytes = m.read_bytes_at(text, 78).unwrap();
    (length, bytes, m)
}

#[test]
fn string_from_guid2_reads_and_writes_whole() {
    let (low, low_text, _) = guid_text(LOW);
    let (high, high_text, m) = guid_text(HEAP);
    assert_eq!((high, &high_text), (low, &low_text));
    assert_eq!(low, 39);
    let text: String = low_text.chunks(2).map(|c| c[0] as char).take(38).collect();
    assert_eq!(text, "{12345678-9ABC-DEF0-0102-030405060708}");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn task_memory_above_4_gib_is_none_of_the_heaps_blocks() {
    let (ctx, mut m) = x64();
    let block = call(&ctx, &mut m, "CoTaskMemAlloc", &[32]);
    assert!(block != 0 && block < 1 << 32);
    m.write_bytes_at(block, b"kept").unwrap();
    let alias = (1 << 32) | block;
    assert_eq!(call(&ctx, &mut m, "CoTaskMemRealloc", &[alias, 64]), 0, "no block of the heap's");
    call(&ctx, &mut m, "CoTaskMemFree", &[alias]);
    // IMalloc's methods (this, pointer, ...): the same.
    let this = 0x7000_0000;
    assert_eq!(call(&ctx, &mut m, "IMalloc_GetSize", &[this, alias]), u64::MAX, "(SIZE_T)-1");
    assert_eq!(call(&ctx, &mut m, "IMalloc_GetSize", &[this, block]), 32);
    assert_eq!(call(&ctx, &mut m, "IMalloc_DidAlloc", &[this, alias]), 0);
    assert_eq!(call(&ctx, &mut m, "IMalloc_Realloc", &[this, alias, 64]), 0);
    call(&ctx, &mut m, "IMalloc_Free", &[this, alias]);
    assert!(ctx.shared.borrow().heap.size_of(block as u32).is_some(), "the heap's block is still there");
    assert_eq!(m.read_bytes_at(block, 4).unwrap(), b"kept");
    call(&ctx, &mut m, "CoTaskMemFree", &[block]);
    assert!(ctx.shared.borrow().heap.size_of(block as u32).is_none());
}
