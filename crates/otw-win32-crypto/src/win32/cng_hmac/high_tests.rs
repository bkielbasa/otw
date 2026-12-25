//! BCRYPT's keyed and reusable hash objects take a 64-bit program's
//! pointers whole (#2102): BCryptCreateHash's &hash and secret,
//! BCryptHash's secret, input and output, BCryptHashData's data,
//! BCryptFinishHash's output and BCryptDuplicateHash's &copy. Each call
//! is made as the program makes it, every pointer at 0x8_0000_0000 and up;
//! a hash object's handle is 8 bytes; what a call gives up there is what
//! it gives buffers below 4 GiB; nothing is written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
/// Below 4 GiB, to compare with.
const LOW: u64 = 0x5000_0000;
/// BCRYPT_ALG_HANDLE_HMAC_FLAG.
const HMAC_FLAG: u64 = 8;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn bcrypt(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u32 {
    let outcome = SystemCalls::call(ctx, m, "bcrypt.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    outcome.unwrap_or_else(|| panic!("{name} not handled")).value
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn an_hmacs_secret_data_value_and_handles_are_read_and_written_whole() {
    let (ctx, mut m) = x64();
    let name: Vec<u8> = "SHA256".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(HEAP, &name).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptOpenAlgorithmProvider", &[HEAP + 0x40, HEAP, 0, HMAC_FLAG]), 0);
    let hmac = m.read_u64_at(HEAP + 0x40).unwrap();
    // The secret at a page's start above 4 GiB, the data after it.
    m.write_bytes_at(HEAP + 0x1000, b"key 2102").unwrap();
    m.write_bytes_at(HEAP + 0x1100, b"what the program hashes").unwrap();
    m.write_u64_at(HEAP + 0x200, u64::MAX).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptCreateHash", &[hmac, HEAP + 0x200, 0, 0, HEAP + 0x1000, 8, 0]), 0);
    let hash = m.read_u64_at(HEAP + 0x200).unwrap();
    assert!(hash != 0 && hash < 1 << 32, "a handle, written whole: {hash:#x}");
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptHashData", &[hash, HEAP + 0x1100, 23, 0]), 0);
    // BCryptDuplicateHash: the copy's handle 8 bytes, the same state.
    m.write_u64_at(HEAP + 0x208, u64::MAX).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptDuplicateHash", &[hash, HEAP + 0x208, 0, 0, 0]), 0);
    let copy = m.read_u64_at(HEAP + 0x208).unwrap();
    assert!(copy != 0 && copy < 1 << 32 && copy != hash);
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptFinishHash", &[hash, HEAP + 0x300, 32, 0]), 0);
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptFinishHash", &[copy, HEAP + 0x320, 32, 0]), 0);
    let value = m.read_bytes_at(HEAP + 0x300, 32).unwrap();
    assert_eq!(m.read_bytes_at(HEAP + 0x320, 32).as_ref(), Some(&value));
    // BCryptHash of the same, from buffers above and below 4 GiB.
    m.write_bytes_at(LOW, b"key 2102").unwrap();
    m.write_bytes_at(LOW + 0x100, b"what the program hashes").unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptHash", &[hmac, LOW, 8, LOW + 0x100, 23, LOW + 0x200, 32]), 0);
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptHash", &[hmac, HEAP + 0x1000, 8, HEAP + 0x1100, 23, HEAP + 0x400, 32]), 0);
    assert_eq!(m.read_bytes_at(LOW + 0x200, 32).as_ref(), Some(&value));
    assert_eq!(m.read_bytes_at(HEAP + 0x400, 32), Some(value));
    // NULL &hash: a bad parameter; a pointer whose low half is 0 is none.
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptCreateHash", &[hmac, 0, 0, 0, HEAP + 0x1000, 8, 0]), 0xC000_000D);
    low_half_untouched(&m);
}
