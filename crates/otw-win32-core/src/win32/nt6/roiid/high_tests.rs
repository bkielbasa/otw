//! RoGetParameterizedTypeInstanceIID of a 64-bit program whose names,
//! IID and extra's out are above 4 GiB (Round 18 of #2028): the names'
//! array and the strings were read, the IID and the extra written, at the
//! low halves. The same call below 4 GiB and above it gives the same IID
//! and signature, and the run above writes nothing in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const LOW: u64 = 0x0010_0000;
const HEAP: u64 = 0x8_0000_0000;

fn iid(base: u64) -> (u64, Vec<u8>, Vec<u8>, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    // ("Object": no locator is asked about it.)
    let name = base + 0x100;
    unicode::write_wide_at(&mut m, name, &"Object".encode_utf16().collect::<Vec<_>>(), true);
    m.write_u64_at(base, name).unwrap();
    let (locator, out, extra) = (base + 0x200, base + 0x300, base + 0x320);
    let status = super::call(&ctx, &mut m, "RoGetParameterizedTypeInstanceIID", &[1, base, locator, out, extra]).unwrap();
    let iid = m.read_bytes_at(out, 16).unwrap();
    let extra = m.read_u64_at(extra).unwrap();
    let signature = super::call(&ctx, &mut m, "RoParameterizedTypeExtraGetTypeSignature", &[extra]).unwrap();
    let text = crate::win32::read_cstr_at(&mut m, signature);
    // (One above 4 GiB is none of OTW's extras: its own is still there.)
    super::call(&ctx, &mut m, "RoFreeParameterizedTypeExtra", &[(1 << 32) | extra]);
    assert!(ctx.shared.borrow().heap.size_of(extra as u32).is_some(), "the extra is still there");
    super::call(&ctx, &mut m, "RoFreeParameterizedTypeExtra", &[extra]);
    (status, iid, text, m)
}

#[test]
fn an_instances_iid_is_made_from_whole_addresses() {
    let (low, low_iid, low_text, _) = iid(LOW);
    let (high, high_iid, high_text, m) = iid(HEAP);
    assert_eq!((high, &high_iid, &high_text), (low, &low_iid, &low_text));
    assert_eq!(low, 0, "S_OK");
    assert_eq!(low_text, b"cinterface(IInspectable)");
    assert_ne!(low_iid, vec![0; 16]);
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
