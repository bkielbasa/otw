//! FindMimeFromData of a 64-bit .NET program (#2047): WPF asks for a
//! resource's type by its pack URI, a string in the GC heap above 4 GiB
//! whose low half may be 0. The URL, the data, the proposed type and the
//! out are read and written at their whole addresses, with the answer a
//! call through low addresses gets, and nothing lands in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::GuestMemoryAt;

const H: u64 = 0x8_0000_0000;
const URL: u64 = H;
const DATA: u64 = H + 0x1000;
const PROPOSED: u64 = H + 0x2000;
const OUT: u64 = H + 0x3000;

fn x64() -> ApiContext {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx
}

fn put_wide(m: &mut dyn GuestMemory, at: u64, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    crate::win32::unicode::write_wide_at(m, at, &units, true);
}

/// The type written through the out at `out`.
fn answer(m: &mut dyn GuestMemory, out: u64) -> String {
    let string = m.read_ptr_at(out).unwrap_or(0);
    assert!(string >= 0x1_0000, "no type string: {string:#x}");
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(m, string))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

const PACK: &str = "pack://application:,,,/ILSpy;component/Images/Assembly.PNG";

#[test]
fn a_pack_uri_data_and_out_above_4_gib_are_taken_whole() {
    // The same calls through low addresses: what the high ones must give.
    let low_ctx = x64();
    let mut low = Sparse::new(8);
    put_wide(&mut low, 0x1_0000, PACK);
    assert_eq!(call(&low_ctx, &mut low, "FindMimeFromData", &[0, 0x1_0000, 0, 0, 0, 0, 0x1_1000, 0]), Some(S_OK));
    let low_by_url = answer(&mut low, 0x1_1000);
    assert_eq!(low_by_url, "image/png");

    let ctx = x64();
    let mut m = High::new();
    put_wide(&mut m, URL, PACK);
    let _ = m.write_u64_at(OUT, 0xAAAA_AAAA_AAAA_AAAA);
    // (bind context, URL, buffer, size, proposed, flags, &type, reserved)
    assert_eq!(call(&ctx, &mut m, "FindMimeFromData", &[0, URL, 0, 0, 0, 0, OUT, 0]), Some(S_OK));
    assert_eq!(answer(&mut m, OUT), low_by_url, "the URL read whole, the out written 8 bytes whole");

    // The data wins over the URL's extension: read at its whole address.
    m.write_bytes_at(DATA, b"GIF89a\x01\x00").unwrap();
    assert_eq!(call(&ctx, &mut m, "FindMimeFromData", &[0, URL, DATA, 8, 0, 0, OUT, 0]), Some(S_OK));
    assert_eq!(answer(&mut m, OUT), "image/gif");

    // No URL and no data: the proposed type, read whole.
    put_wide(&mut m, PROPOSED, "text/plain");
    assert_eq!(call(&ctx, &mut m, "FindMimeFromData", &[0, 0, 0, 0, PROPOSED, 0, OUT, 0]), Some(S_OK));
    assert_eq!(answer(&mut m, OUT), "text/plain");

    // Nothing to go on: E_FAIL, NULL written through the whole out.
    put_wide(&mut m, URL, "pack://application:,,,/x.unknownext");
    assert_eq!(call(&ctx, &mut m, "FindMimeFromData", &[0, URL, 0, 0, 0, 0, OUT, 0]), Some(E_FAIL));
    assert_eq!(m.read_u64_at(OUT), Some(0));
    low_half_untouched(&m);
}

/// An out at 0x8_0000_0000 (low half 0) is no NULL out.
#[test]
fn an_out_whose_low_half_is_0_is_no_null() {
    let ctx = x64();
    let mut m = High::new();
    put_wide(&mut m, URL + 0x100, PACK);
    assert_eq!(call(&ctx, &mut m, "FindMimeFromData", &[0, URL + 0x100, 0, 0, 0, 0, H, 0]), Some(S_OK));
    assert_eq!(answer(&mut m, H), "image/png");
    assert_eq!(call(&ctx, &mut m, "FindMimeFromData", &[0, URL + 0x100, 0, 0, 0, 0, 0, 0]), Some(E_INVALIDARG));
    low_half_untouched(&m);
}
