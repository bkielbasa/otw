//! A 64-bit program's RECTs and POINTs above 4 GiB are read and written
//! whole (#2019): Qt 6 and Chromium keep them on stacks and in heaps
//! whose low halves are another place's (the 64-bit MSYS2 runtime's heap
//! at 0x8_0000_0000 has a low half of 0). Nothing is written in the low
//! 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn user32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn rect(m: &mut High, at: u64) -> [i32; 4] {
    let bytes = m.read_bytes_at(at, 16).unwrap();
    [0, 4, 8, 12].map(|i| i32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()))
}

fn set(m: &mut High, at: u64, r: [i32; 4]) -> u64 {
    let bytes: Vec<u8> = r.iter().flat_map(|v| v.to_le_bytes()).collect();
    m.write_bytes_at(at, &bytes).unwrap();
    at
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn rectangle_calls_read_and_write_rects_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    let (a, b, c) = (HEAP, HEAP + 0x20, HEAP + 0x40);
    assert_eq!(user32(&ctx, &mut m, "SetRect", &[a, 10, 20, 110, 220]), 1);
    assert_eq!(rect(&mut m, a), [10, 20, 110, 220]);
    assert_eq!(user32(&ctx, &mut m, "CopyRect", &[b, a]), 1);
    assert_eq!(rect(&mut m, b), [10, 20, 110, 220]);
    assert_eq!(user32(&ctx, &mut m, "EqualRect", &[a, b]), 1);
    assert_eq!(user32(&ctx, &mut m, "OffsetRect", &[b, 5, (-5i64) as u64]), 1);
    assert_eq!(rect(&mut m, b), [15, 15, 115, 215]);
    assert_eq!(user32(&ctx, &mut m, "InflateRect", &[b, 1, 2]), 1);
    assert_eq!(rect(&mut m, b), [14, 13, 116, 217]);
    assert_eq!(user32(&ctx, &mut m, "IntersectRect", &[c, a, b]), 1);
    assert_eq!(rect(&mut m, c), [14, 20, 110, 217]);
    assert_eq!(user32(&ctx, &mut m, "UnionRect", &[c, a, b]), 1);
    assert_eq!(rect(&mut m, c), [10, 13, 116, 220]);
    assert_eq!(user32(&ctx, &mut m, "IsRectEmpty", &[a]), 0);
    assert_eq!(user32(&ctx, &mut m, "SetRectEmpty", &[c]), 1);
    assert_eq!(rect(&mut m, c), [0; 4]);
    low_half_untouched(&m);
}

#[test]
fn adjust_window_rect_and_points_reach_structures_above_4_gib_whole() {
    // AdjustWindowRectExForDpi took the RECT as a u32 address (#2019).
    let (ctx, mut m) = x64();
    const WS_OVERLAPPEDWINDOW: u64 = 0x00CF_0000;
    let client = [0, 0, 640, 480];
    let at = set(&mut m, HEAP, client);
    assert_eq!(user32(&ctx, &mut m, "AdjustWindowRectEx", &[at, WS_OVERLAPPEDWINDOW, 0, 0]), 1);
    let own = rect(&mut m, at);
    assert!(own[0] < 0 && own[1] < 0 && own[2] > 640 && own[3] > 480, "{own:?}");
    // At the process's DPI: the same answer; at 144 a wider frame.
    let at = set(&mut m, HEAP + 0x20, client);
    let dpi = u64::from(crate::win32::dpi::process(&ctx.shared.borrow().gui).dpi());
    assert_eq!(user32(&ctx, &mut m, "AdjustWindowRectExForDpi", &[at, WS_OVERLAPPEDWINDOW, 0, 0, dpi]), 1);
    assert_eq!(rect(&mut m, at), own);
    let at = set(&mut m, HEAP + 0x40, client);
    assert_eq!(user32(&ctx, &mut m, "AdjustWindowRectExForDpi", &[at, WS_OVERLAPPEDWINDOW, 0, 0, 2 * dpi]), 1);
    let scaled = rect(&mut m, at);
    assert!(scaled[0] < own[0] && scaled[1] < own[1], "{scaled:?} against {own:?}");
    // GetCursorPos, ClientToScreen and MapWindowPoints of the desktop
    // (whose client area is the screen's): POINTs at the whole address.
    let point = HEAP + 0x80;
    m.write_bytes_at(point, &[0xAA; 8]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "GetCursorPos", &[point]), 1);
    let (x, y) = ctx.shared.borrow().gui.cursor;
    assert_eq!((m.read_u32_at(point), m.read_u32_at(point + 4)), (Some(x as u32), Some(y as u32)));
    m.write_u32_at(point, 7).unwrap();
    m.write_u32_at(point + 4, 9).unwrap();
    let desktop = u64::from(crate::win32::user::DESKTOP_HWND);
    assert_eq!(user32(&ctx, &mut m, "ClientToScreen", &[desktop, point]), 1);
    assert_eq!((m.read_u32_at(point), m.read_u32_at(point + 4)), (Some(7), Some(9)));
    let points = set(&mut m, HEAP + 0xA0, [1, 2, 3, 4]);
    let _ = user32(&ctx, &mut m, "MapWindowPoints", &[desktop, desktop, points, 2]);
    assert_eq!(rect(&mut m, points), [1, 2, 3, 4]);
    low_half_untouched(&m);
}
