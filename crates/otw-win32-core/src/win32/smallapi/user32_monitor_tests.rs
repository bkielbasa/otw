//! MonitorFromRect and MonitorFromPoint against Windows' answers to
//! `gui2261.c`'s monitors section
//! (testdata/gui2261-monitors-windows.txt), as a 32-bit and a 64-bit
//! program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, error_after, Sparse};
use super::on_screen;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/gui2261-monitors-windows.txt");
const U32: &str = "USER32.dll";
const RECT: u32 = 0x2000;
const FLAGS: [u32; 5] = [0, 1, 2, 3, 0x100];

fn windows(case: &str) -> &'static str {
    let prefix = format!("monitor {case}:");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("{case}"))
}

/// MonitorFromPoint as the process's program calls it: a 64-bit one
/// passes the POINT in one register.
fn point(ctx: &ApiContext, m: &mut Sparse, x: i32, y: i32, flags: u32) -> u32 {
    if m.1 != 8 {
        return api(ctx, m, U32, "MonitorFromPoint", &[x as u32, y as u32, flags]);
    }
    let packed = u64::from(x as u32) | u64::from(y as u32) << 32;
    let args = crate::kernel::syscall::Args::new(vec![packed, u64::from(flags)], true);
    crate::win32::x64::call(ctx, m, U32, &crate::kernel::pe::ImportName::ByName("MonitorFromPoint".into()), &args, 0).unwrap().value
}

/// The answers for each of the probe's flags, as it shows them.
fn shown(ctx: &ApiContext, m: &mut Sparse, mut ask: impl FnMut(&mut Sparse, u32) -> u32) -> String {
    let primary = point(ctx, m, 0, 0, 1);
    assert_ne!(primary, 0);
    FLAGS
        .iter()
        .map(|&flags| {
            let (monitor, error) = error_after(ctx, || ask(m, flags));
            let which = if monitor == 0 { "null" } else if monitor == primary { "primary" } else { "other" };
            let flags = if flags == 0 { "0".to_string() } else { format!("{flags:#x}") };
            format!(" flags-{flags}={which}(e{error})")
        })
        .collect()
}

#[test]
fn a_rectangle_or_point_off_the_screen_is_on_no_monitor() {
    for (ctx, mut m) in both() {
        let (w, h) = (api(&ctx, &mut m, U32, "GetSystemMetrics", &[0]) as i32, api(&ctx, &mut m, U32, "GetSystemMetrics", &[1]) as i32);
        assert!(w > 100 && h > 100);
        for (case, rect) in [
            ("inside", [10, 10, 20, 20]),
            ("whole", [0, 0, w, h]),
            ("partly-left", [-5, 5, 5, 10]),
            ("above", [-1, -2, 2, 0]),
            ("left-touching", [-5, 0, 0, 5]),
            ("right-touching", [w, 0, w + 5, 5]),
            ("below-touching", [0, h, 5, h + 5]),
            ("far", [-500, -500, -400, -400]),
            ("empty-inside", [5, 5, 5, 5]),
            ("empty-at-origin", [0, 0, 0, 0]),
            ("no-width-inside", [5, 5, 5, 9]),
            ("no-height-inside", [5, 5, 9, 5]),
            ("turned-inside", [10, 10, 5, 5]),
            ("turned-height-from-left", [-1, 0, 2, -1]),
            ("turned-height-inside", [1, 3, 4, 2]),
            ("empty-outside", [-5, -5, -5, -5]),
            ("empty-on-right-edge", [w, 5, w, 5]),
            ("empty-on-last-pixel", [w - 1, h - 1, w - 1, h - 1]),
            ("no-width-crossing-top", [5, -5, 5, 5]),
            ("no-height-crossing-left", [-5, 5, 5, 5]),
        ] {
            let _ = m.write_bytes(RECT, &rect.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
            let line = shown(&ctx, &mut m, |m, flags| api(&ctx, m, U32, "MonitorFromRect", &[RECT, flags]));
            assert_eq!(line, windows(&format!("rect {case}")), "{case}");
            assert_eq!(on_screen(rect, w, h), line.starts_with(" flags-0=primary"), "{case}");
        }
        for (case, x, y) in [("origin", 0, 0), ("inside", 5, 5), ("left", -1, 0), ("above", 0, -1), ("right-edge", w, 0), ("bottom-edge", 0, h), ("last-pixel", w - 1, h - 1), ("far", -500, -500)] {
            let line = shown(&ctx, &mut m, |m, flags| point(&ctx, m, x, y, flags));
            assert_eq!(line, windows(&format!("point {case}")), "{case}");
        }
    }
}
