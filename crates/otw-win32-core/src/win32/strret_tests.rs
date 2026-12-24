//! StrRetToBufW replayed against Windows (`dc1913.c`, run 51602372777,
//! `testdata/dc1913-windows.txt`, the `strret` lines; x86 and x64 alike).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

const MEASURED: &str = include_str!("testdata/dc1913-windows.txt");
const STRRET: u32 = 0x1000;
const PIDL: u32 = 0x2000;
const BUFFER: u32 = 0x3000;

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// The probe's `strrets()` through OTW, printed as it printed them.
fn strrets(ctx: &ApiContext, m: &mut Sparse) -> Vec<String> {
    let union = STRRET + m.ptr_size();
    let mut out = Vec::new();
    let mut case = |m: &mut Sparse, kind_name: &str, kind: u32, size: u32| {
        m.write_u32(STRRET, kind).unwrap();
        let fill: Vec<u8> = "###############".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        m.write_bytes(BUFFER, &fill).unwrap();
        let hr = to_buf_w(ctx, m, u64::from(STRRET), u64::from(PIDL), u64::from(BUFFER), size);
        let units: Vec<u16> = m.read_bytes(BUFFER, 32).unwrap().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        out.push(format!("strret {kind_name} cch={size} -> hr={hr:08x} buf=\"{}\"", String::from_utf16_lossy(&units)));
    };
    m.write_bytes(PIDL, &[12, 0, b'x', b'y', b'o', b'f', b'f', b's', b'e', b't', 0, 0]).unwrap();
    for size in [16, 4, 1] {
        let text = ctx.shared.borrow_mut().heap.alloc(32).unwrap();
        m.write_bytes(text, &wide("wide text")).unwrap();
        m.write_ptr(union, u64::from(text)).unwrap();
        case(m, "wstr", 0, size);
        m.write_bytes(union, b"ansi text\0").unwrap();
        case(m, "cstr", 2, size);
        m.write_u32(union, 4).unwrap();
        case(m, "offset", 1, size);
    }
    case(m, "type7", 7, 16);
    let text = ctx.shared.borrow_mut().heap.alloc(32).unwrap();
    m.write_bytes(text, &wide("zero")).unwrap();
    m.write_ptr(union, u64::from(text)).unwrap();
    case(m, "wstr", 0, 0);
    out
}

#[test]
fn strret_to_buf_gives_what_windows_gives() {
    let windows: Vec<&str> = MEASURED.lines().filter(|l| l.starts_with("strret ") && !l.contains("after")).collect();
    for size in [4, 8] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = size == 8;
        let mut m = Sparse::new(size);
        assert_eq!(strrets(&ctx, &mut m), windows, "{size}-byte pointers");
    }
}
