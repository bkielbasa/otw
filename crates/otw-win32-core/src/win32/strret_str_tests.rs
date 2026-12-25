//! StrRetToStrW (#2083): each kind of STRRET's text in a new string the
//! caller frees with CoTaskMemFree, both pointer widths.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

const STRRET: u32 = 0x1000;
const PIDL: u32 = 0x2000;
const OUT: u32 = 0x3000;

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn process(size: u32) -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = size == 8;
    (ctx, Sparse::new(size))
}

/// StrRetToStrW of the STRRET at STRRET: its HRESULT and the text it gave
/// (None: a NULL pointer).
fn to_str(ctx: &ApiContext, m: &mut Sparse) -> (u32, Option<String>) {
    m.write_bytes(OUT, &[0xCC; 8]).unwrap();
    let hr = to_str_w(ctx, m, u64::from(STRRET), u64::from(PIDL), u64::from(OUT));
    let text = m.read_ptr(OUT).unwrap();
    (hr, (text != 0).then(|| crate::win32::nt6::typeinfo::wide_at(m, text)))
}

#[test]
fn each_kind_of_strret_becomes_a_new_string() {
    for size in [4, 8] {
        let (ctx, mut m) = process(size);
        let union = STRRET + size;
        let text = ctx.shared.borrow_mut().heap.alloc(32).unwrap();
        m.write_bytes(text, &wide("Local Disk (C:)")).unwrap();
        m.write_u32(STRRET, 0).unwrap();
        m.write_ptr(union, u64::from(text)).unwrap();
        assert_eq!(to_str(&ctx, &mut m), (0, Some("Local Disk (C:)".into())), "wstr, {size}-byte pointers");
        m.write_u32(STRRET, 2).unwrap();
        m.write_bytes(union, b"ansi text\0").unwrap();
        assert_eq!(to_str(&ctx, &mut m), (0, Some("ansi text".into())), "cstr");
        m.write_bytes(PIDL, &[12, 0, b'x', b'y', b'o', b'f', b'f', b's', b'e', b't', 0, 0]).unwrap();
        m.write_u32(STRRET, 1).unwrap();
        m.write_u32(union, 4).unwrap();
        assert_eq!(to_str(&ctx, &mut m), (0, Some("offset".into())), "offset");
    }
}

#[test]
fn an_unknown_kind_or_no_pointers_give_no_string() {
    let (ctx, mut m) = process(8);
    m.write_u32(STRRET, 7).unwrap();
    assert_eq!(to_str(&ctx, &mut m), (E_FAIL, None));
    assert_eq!(to_str_w(&ctx, &mut m, 0, 0, u64::from(OUT)), E_INVALIDARG);
    assert_eq!(to_str_w(&ctx, &mut m, u64::from(STRRET), 0, 0), E_INVALIDARG);
}

#[test]
fn shlwapi_has_str_ret_to_str_w() {
    assert_eq!(crate::win32::modern::arg_count("StrRetToStrW"), Some(3));
}
