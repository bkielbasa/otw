//! BCryptEnumContextFunctions and BCryptFreeBuffer (#1884) against what
//! Windows printed (`api1884.c` rounds `bcef-*`, Server 2025, x64 and x86
//! alike: the sizes are the 64-bit layout's in both).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::cryptapi::dispatch_for;
use crate::win32::nt6::testing::Sparse;

const SIZE: u32 = 0x2000;
const OUT: u32 = 0x2010;
const NAME: u32 = 0x2100;
const OWN: u32 = 0x4000;

fn enumerate(ctx: &ApiContext, m: &mut Sparse, table: u32, context: Option<&str>, iface: u32) -> (u32, u32) {
    if let Some(text) = context {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        m.write_bytes(NAME, &units).unwrap();
    }
    m.write_u32(SIZE, 0xcccc_cccc).unwrap();
    m.write_ptr(OUT, 0).unwrap();
    let args = [table, if context.is_some() { NAME } else { 0 }, iface, SIZE, OUT];
    let status = dispatch_for(ctx, m, "bcrypt.dll", "BCryptEnumContextFunctions", &args).unwrap().value;
    (status, m.read_u32(SIZE).unwrap())
}

/// The names of the list at `at` (pointers `ptr` bytes).
fn names(m: &mut Sparse, at: u32, ptr: u32) -> Vec<String> {
    let count = m.read_u32(at).unwrap();
    let pointers = m.read_ptr(at + ptr).unwrap() as u32;
    (0..count)
        .map(|i| {
            let text = m.read_ptr(pointers + i * ptr).unwrap() as u32;
            String::from_utf16_lossy(&crate::win32::unicode::read_wstr(m, text))
        })
        .collect()
}

fn each_width(test: impl Fn(&ApiContext, &mut Sparse, u32)) {
    for ptr in [4, 8] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let mut m = Sparse::new(ptr);
        test(&ctx, &mut m, ptr);
    }
}

#[test]
fn the_ssl_context_lists_the_schannel_suites_in_a_buffer_it_allocates() {
    each_width(|ctx, m, ptr| {
        for context in ["SSL", "ssl", "Default"] {
            assert_eq!(enumerate(ctx, m, 1, Some(context), 0x0001_0002), (0, 812), "{context}");
            let list = m.read_ptr(OUT).unwrap() as u32;
            assert_ne!(list, 0);
            let got = names(m, list, ptr);
            assert_eq!(got.len(), 10);
            assert_eq!(got[0], "TLS_AES_256_GCM_SHA384");
            assert_eq!(got[9], "TLS_ECDHE_RSA_WITH_AES_128_CBC_SHA256");
            assert_eq!(dispatch_for(ctx, m, "bcrypt.dll", "BCryptFreeBuffer", &[list]).unwrap().value, 0);
        }
        // A NULL context is Default.
        assert_eq!(enumerate(ctx, m, 1, None, 0x0001_0002), (0, 812));
    });
}

#[test]
fn default_has_every_interfaces_functions_with_windows_sizes() {
    each_width(|ctx, m, ptr| {
        for (iface, size, first, count) in [
            (1, 210, "AES", 9),
            (2, 434, "SHA256", 18),
            (3, 32, "RSA", 1),
            (4, 132, "DH", 5),
            (5, 232, "RSA_SIGN", 8),
            (6, 96, "RNG", 3),
            (7, 230, "SP800_108_CTR_HMAC", 7),
            (0x0001_0001, 48, "KEY_STORAGE", 1),
        ] {
            assert_eq!(enumerate(ctx, m, 1, Some("Default"), iface), (0, size), "{iface:#x}");
            let list = m.read_ptr(OUT).unwrap() as u32;
            let got = names(m, list, ptr);
            assert_eq!((got[0].as_str(), got.len()), (first, count), "{iface:#x}");
        }
    });
}

#[test]
fn contexts_and_interfaces_there_are_none_of_fail_as_on_windows() {
    each_width(|ctx, m, _| {
        // Not found: a size of 384 said.
        assert_eq!(enumerate(ctx, m, 1, Some("SSL"), 1), (0xC000_0225, 384));
        assert_eq!(enumerate(ctx, m, 1, Some("Otw1884Nope"), 0x0001_0002), (0xC000_0225, 384));
        assert_eq!(enumerate(ctx, m, 2, Some("SSL"), 0x0001_0002), (0xC000_0225, 384));
        assert_eq!(enumerate(ctx, m, 1, Some("Default"), 0x0001_0003), (0xC000_0225, 384));
        assert_eq!(enumerate(ctx, m, 1, Some("SSL"), 0x0001_0001), (0xC000_0225, 384));
        // A table or an interface that is none: the size untouched.
        assert_eq!(enumerate(ctx, m, 7, Some("SSL"), 0x0001_0002), (0xC000_000D, 0xcccc_cccc));
        assert_eq!(enumerate(ctx, m, 1, Some("SSL"), 0x777), (0xC000_000D, 0xcccc_cccc));
    });
}

#[test]
fn a_buffer_of_the_callers_is_filled_in_place_or_too_small_and_null_pointers_are_answered() {
    each_width(|ctx, m, ptr| {
        let units: Vec<u8> = "SSL".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        m.write_bytes(NAME, &units).unwrap();
        let call = |m: &mut Sparse, size: u32, out: u32| dispatch_for(ctx, m, "bcrypt.dll", "BCryptEnumContextFunctions", &[1, NAME, 0x0001_0002, size, out]).unwrap().value;
        m.write_ptr(OUT, u64::from(OWN)).unwrap();
        m.write_u32(SIZE, 8).unwrap();
        assert_eq!(call(m, SIZE, OUT), 0xC000_0023);
        assert_eq!((m.read_u32(SIZE).unwrap(), m.read_ptr(OUT).unwrap()), (812, u64::from(OWN)));
        m.write_u32(SIZE, 4096).unwrap();
        assert_eq!(call(m, SIZE, OUT), 0);
        assert_eq!((m.read_u32(SIZE).unwrap(), m.read_ptr(OUT).unwrap()), (812, u64::from(OWN)));
        let pointers = m.read_ptr(OWN + ptr).unwrap() as u32;
        assert!((OWN..OWN + 812).contains(&pointers));
        assert_eq!(names(m, OWN, ptr).len(), 10);
        // No ppBuffer: the size only; no size: invalid.
        assert_eq!(call(m, SIZE, 0), 0);
        assert_eq!(call(m, 0, OUT), 0xC000_000D);
    });
}

#[test]
fn the_list_size_is_the_64_bit_layouts() {
    assert_eq!(list_size(&["RSA"]), 32);
    assert_eq!(list_size(SCHANNEL), 812);
}
